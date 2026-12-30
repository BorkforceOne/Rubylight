//! Keeps the Mac quiet while its sound goes to a stream: mutes the output programs play on, or
//! moves them to a muted one where it has no mute. What changed is noted on disk first, so that
//! even a host that crashed puts it back.
use crate::core_audio::{Output, Outputs};
use anyhow::{Context, Result};
use butterpollo_session::state::recovery as hooks;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) const JOURNAL: &str = "audio-recovery.json";

/// What this host changed. Devices go by the name that survives a reconnect.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    muted: Vec<String>,
    moved: Option<Moved>,
}
/// The default output was `from`, which has no mute, and is `to` for the stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Moved {
    from: String,
    to: String,
}
impl Journal {
    fn read(directory: &Path) -> Result<Option<Self>> {
        let bytes = match std::fs::read(directory.join(JOURNAL)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("could not read the sound recovery file"),
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .context("invalid sound recovery file; leaving it and the outputs unchanged")
    }
    fn save(&self, directory: &Path) -> Result<()> {
        let path = directory.join(JOURNAL);
        if *self == Self::default() {
            match std::fs::remove_file(path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => return hooks::mark_audio(false),
            }
        }
        butterpollo_session::state::atomic_write(&path, &serde_json::to_vec_pretty(self)?)
            .context("saving the sound devices to put back")?;
        hooks::mark_audio(true)
    }
}

/// What the output programs play on now is to somebody in the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Heard {
    No,
    /// It has no mute, as most screens and TVs, and this Mac has no other output that does.
    Yes,
    /// Another stream wants it to be.
    OnRequest,
}

pub(super) struct Mute {
    directory: PathBuf,
}
impl Mute {
    pub(super) fn new(directory: &Path) -> Self {
        Self {
            directory: directory.into(),
        }
    }
    pub(super) fn directory(&self) -> &Path {
        &self.directory
    }
    /// Silences the default output, and gives back one that was the default before.
    pub(super) fn hold(&self, devices: &dyn Outputs) -> Result<Heard> {
        let outputs = devices.outputs()?;
        let Some(default) = outputs.iter().find(|output| output.default) else {
            return Ok(Heard::No);
        };
        let mut journal = Journal::read(&self.directory)?.unwrap_or_default();
        if journal
            .moved
            .as_ref()
            .is_some_and(|moved| moved.to != default.uid)
        {
            // Somebody chose another output since, which is what comes back after the stream.
            journal.moved = None;
            journal.save(&self.directory)?;
        }
        if journal.muted.iter().any(|uid| *uid != default.uid) {
            unmute(&mut journal, &outputs, devices, Some(&default.uid));
            journal.save(&self.directory)?;
        }
        if default.is_virtual || self.silence(&mut journal, default, devices)? {
            return Ok(Heard::No);
        }
        // The Mac's own speakers first: a headset may be in use for something else.
        let mut others: Vec<_> = outputs.iter().filter(|output| !output.default).collect();
        others.sort_by_key(|output| !output.built_in);
        for other in others {
            if other.is_virtual || !matches!(devices.muted(&other.uid), Ok(Some(_))) {
                continue;
            }
            journal.moved = Some(Moved {
                from: default.uid.clone(),
                to: other.uid.clone(),
            });
            journal.save(&self.directory)?;
            if self.silence(&mut journal, other, devices)? {
                devices.set_default(&other.uid)?;
                return Ok(Heard::No);
            }
        }
        Ok(Heard::Yes)
    }
    /// Whether `output` is muted now.
    fn silence(
        &self,
        journal: &mut Journal,
        output: &Output,
        devices: &dyn Outputs,
    ) -> Result<bool> {
        match devices.muted(&output.uid)? {
            None => Ok(false),
            // By the user, unless the journal has it.
            Some(true) => Ok(true),
            Some(false) => {
                if !journal.muted.contains(&output.uid) {
                    journal.muted.push(output.uid.clone());
                    journal.save(&self.directory)?;
                }
                devices.set_muted(&output.uid, true)?;
                Ok(true)
            }
        }
    }
    /// Puts back what the host changed. A device that is away stays noted until it is back.
    pub(super) fn release(directory: &Path, devices: &dyn Outputs) -> Result<()> {
        Self::release_with(directory, devices, std::thread::sleep)
    }

    fn release_with(
        directory: &Path,
        devices: &dyn Outputs,
        mut wait: impl FnMut(Duration),
    ) -> Result<()> {
        let Some(mut journal) = Journal::read(directory)? else {
            return Ok(());
        };
        let mut outputs = devices.outputs()?;
        if let Some(moved) = &journal.moved {
            // A killed host may have submitted set_default without observing it.
            // Keep the journal and the stand-in's mute until Core Audio has had
            // the same settling time as a live switch. A third output wins at once.
            for _ in 0..10 {
                if !outputs.iter().any(|o| o.default && o.uid == moved.from) {
                    break;
                }
                wait(crate::core_audio::DEFAULT_WAIT / 10);
                outputs = devices.outputs()?;
            }
        }
        let mut failed = None;
        // The default first, so nothing sounds on the stand-in as its mute goes.
        if let Some(moved) = &journal.moved {
            // None while macOS names no default: nobody chose another one then.
            let playing = outputs.iter().find(|o| o.default);
            let ours = playing.is_some_and(|o| o.uid == moved.to);
            let back = outputs.iter().any(|o| o.uid == moved.from);
            if ours && back {
                match devices.set_default(&moved.from) {
                    Ok(()) => journal.moved = None,
                    Err(error) => failed = Some(error),
                }
            } else if playing.is_some() && !ours {
                journal.moved = None;
            }
        }
        // A connected device can reject a write transiently without emitting
        // another device notification. Retry just the remaining writes. Missing
        // devices stay journaled for PendingRestoreWatch without delaying exit.
        let mut unmute_error = unmute(&mut journal, &outputs, devices, None);
        for delay in [10, 50, 250] {
            if unmute_error.is_none() {
                break;
            }
            journal.save(directory)?;
            wait(Duration::from_millis(delay));
            outputs = devices.outputs()?;
            unmute_error = unmute(&mut journal, &outputs, devices, None);
        }
        failed = unmute_error.or(failed);
        journal.save(directory)?;
        failed.map_or(Ok(()), Err)
    }
}

/// Unmutes what the host muted, apart from `keep`; what could not be stays in the journal.
fn unmute(
    journal: &mut Journal,
    outputs: &[Output],
    devices: &dyn Outputs,
    keep: Option<&str>,
) -> Option<anyhow::Error> {
    let mut failed = None;
    journal.muted.retain(|uid| {
        if Some(uid.as_str()) == keep || !outputs.iter().any(|output| output.uid == *uid) {
            return true;
        }
        match devices.set_muted(uid, false) {
            Ok(()) => false,
            Err(error) => {
                failed = Some(error);
                true
            }
        }
    });
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::ensure;
    use std::sync::Mutex;

    /// (name, whether it is virtual, its mute if it has one, whether it is plugged in)
    type Device = (&'static str, bool, Option<bool>, bool);
    struct Fake {
        devices: Mutex<Vec<Device>>,
        default: Mutex<&'static str>,
    }
    impl Fake {
        fn new(default: &'static str, devices: &[Device]) -> Self {
            Self {
                devices: Mutex::new(devices.to_vec()),
                default: Mutex::new(default),
            }
        }
        fn play_on(&self, name: &'static str) {
            *self.default.lock().unwrap() = name;
        }
        fn change(&self, name: &str, change: impl FnOnce(&mut Device)) {
            let mut devices = self.devices.lock().unwrap();
            change(devices.iter_mut().find(|device| device.0 == name).unwrap());
        }
        fn is_muted(&self, name: &str) -> bool {
            let devices = self.devices.lock().unwrap();
            devices.iter().any(|d| d.0 == name && d.2 == Some(true))
        }
    }
    impl Outputs for Fake {
        fn outputs(&self) -> Result<Vec<Output>> {
            let default = *self.default.lock().unwrap();
            let devices = self.devices.lock().unwrap();
            Ok(devices
                .iter()
                .filter(|device| device.3)
                .map(|device| Output {
                    uid: device.0.into(),
                    name: device.0.into(),
                    maker: String::new(),
                    is_virtual: device.1,
                    built_in: device.0 == "speakers",
                    default: device.0 == default,
                })
                .collect())
        }
        fn muted(&self, uid: &str) -> Result<Option<bool>> {
            let devices = self.devices.lock().unwrap();
            let device = devices.iter().find(|device| device.0 == uid && device.3);
            Ok(device.context("gone")?.2)
        }
        fn set_default(&self, uid: &str) -> Result<()> {
            let devices = self.devices.lock().unwrap();
            let device = devices.iter().find(|device| device.0 == uid && device.3);
            *self.default.lock().unwrap() = device.context("gone")?.0;
            Ok(())
        }
        fn set_muted(&self, uid: &str, muted: bool) -> Result<()> {
            ensure!(self.muted(uid)?.is_some(), "no mute control");
            self.change(uid, |device| device.2 = Some(muted));
            Ok(())
        }
    }
    const SPEAKERS: Device = ("speakers", false, Some(false), true);
    const TV: Device = ("tv", false, None, true);
    const HEADSET: Device = ("headset", false, Some(false), true);

    #[test]
    fn a_profile_without_the_lease_cannot_undo_the_owner_or_change_a_new_default() {
        let folder = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let devices = Fake::new("tv", &[SPEAKERS, TV, HEADSET]);
        let owner = Mute::new(folder.path());
        owner.hold(&devices).unwrap();
        std::fs::copy(folder.path().join(JOURNAL), other.path().join(JOURNAL)).unwrap();
        let refused = super::super::Active::new(other.path());
        refused.release(&devices).unwrap();
        assert!(devices.is_muted("speakers"));
        assert!(other.path().join(JOURNAL).exists());
        devices.play_on("headset");
        // Host killed before another maintenance pass.
        Mute::release(folder.path(), &devices).unwrap();
        assert_eq!(*devices.default.lock().unwrap(), "headset");
        assert!(!devices.is_muted("speakers"));
        refused.release(&devices).unwrap();
        assert!(other.path().join(JOURNAL).exists());
    }

    #[test]
    fn a_helper_that_ends_is_started_again_and_the_volume_keys_stay_without_effect() {
        use super::super::{Active, RETRY, guard};
        use std::{process::Command, time::Instant};
        let (folder, login) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let devices = Fake::new("speakers", &[SPEAKERS]);
        let mut active = Active::new(folder.path());
        active.routes.insert(1, false);
        let helper = |script: &'static str| {
            let lock = guard::exclusive(login.path());
            move |_: &Path| {
                let mut command = Command::new("/bin/sh");
                command.args(["-c", script]);
                guard::Guard::run(lock?, command)
            }
        };
        let now = Instant::now();
        // Ready, and gone at once.
        let ends = r"printf '\001' >&0";
        active.settle_with(&devices, now, helper(ends)).unwrap();
        assert!(devices.is_muted("speakers"));
        let gone = Instant::now() + Duration::from_secs(5);
        while active.guard.as_mut().unwrap().check().is_ok() {
            assert!(Instant::now() < gone);
            std::thread::sleep(Duration::from_millis(5));
        }
        devices.change("speakers", |device| device.2 = Some(false));
        let refuse = |_: &Path| anyhow::bail!("no helper");
        assert!(active.settle_with(&devices, now, refuse).is_err());
        assert_eq!(active.heard, Heard::Yes, "the player is told");
        assert!(active.unguarded, "what is muted is still put back");
        // Not a new one every second.
        let early = |_: &Path| unreachable!();
        assert!(active.settle_with(&devices, now, early).is_err());
        let stays = r"printf '\001' >&0; read -r _";
        active
            .settle_with(&devices, now + RETRY, helper(stays))
            .unwrap();
        assert_eq!(active.heard, Heard::No);
        assert!(devices.is_muted("speakers"));
        active.release(&devices).unwrap();
        assert!(!devices.is_muted("speakers"));
    }

    #[test]
    fn unreadable_recovery_blocks_both_changes_and_cleanup() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(JOURNAL);
        let devices = Fake::new("speakers", &[SPEAKERS]);
        for bytes in ["{", "{}", r#"{"muted":[],"future":1}"#] {
            std::fs::write(&file, bytes).unwrap();
            assert!(Mute::new(folder.path()).hold(&devices).is_err());
            assert!(!devices.is_muted("speakers"));
            assert!(Mute::release(folder.path(), &devices).is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), bytes);
        }
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(Mute::new(folder.path()).hold(&devices).is_err());
        assert!(Mute::release(folder.path(), &devices).is_err());
        assert!(file.is_dir());
    }

    #[test]
    fn the_speakers_are_muted_for_the_stream_and_given_back() {
        let folder = tempfile::tempdir().unwrap();
        let (devices, mute) = (
            Fake::new("speakers", &[SPEAKERS, TV]),
            Mute::new(folder.path()),
        );
        for _ in 0..2 {
            assert_eq!(mute.hold(&devices).unwrap(), Heard::No);
            assert!(devices.is_muted("speakers"));
        }
        // Volume keys unmute a Mac; the stream keeps it quiet.
        devices.change("speakers", |device| device.2 = Some(false));
        mute.hold(&devices).unwrap();
        assert!(devices.is_muted("speakers"));
        // As after a crash: only the journal knows.
        Mute::release(folder.path(), &devices).unwrap();
        assert!(!devices.is_muted("speakers"));
        assert!(!folder.path().join(JOURNAL).exists());
    }

    #[test]
    fn what_the_user_muted_stays_muted() {
        let folder = tempfile::tempdir().unwrap();
        let devices = Fake::new("speakers", &[("speakers", false, Some(true), true)]);
        assert_eq!(Mute::new(folder.path()).hold(&devices).unwrap(), Heard::No);
        Mute::release(folder.path(), &devices).unwrap();
        assert!(devices.is_muted("speakers"));
    }

    #[test]
    fn a_tv_without_a_mute_is_heard_and_a_virtual_device_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let mute = Mute::new(folder.path());
        let devices = Fake::new("tv", &[TV, ("loop", true, None, true)]);
        assert_eq!(mute.hold(&devices).unwrap(), Heard::Yes);
        devices.play_on("loop");
        assert_eq!(mute.hold(&devices).unwrap(), Heard::No);
        devices.play_on("nothing");
        assert_eq!(mute.hold(&devices).unwrap(), Heard::No);
        assert!(!folder.path().join(JOURNAL).exists());
    }

    #[test]
    fn a_new_default_is_muted_and_the_old_one_given_back_even_after_it_was_unplugged() {
        let folder = tempfile::tempdir().unwrap();
        let mute = Mute::new(folder.path());
        let devices = Fake::new("headset", &[SPEAKERS, HEADSET]);
        mute.hold(&devices).unwrap();
        devices.play_on("speakers");
        mute.hold(&devices).unwrap();
        assert!(devices.is_muted("speakers") && !devices.is_muted("headset"));

        devices.play_on("headset");
        mute.hold(&devices).unwrap();
        devices.change("headset", |device| device.3 = false);
        devices.play_on("speakers");
        mute.hold(&devices).unwrap();
        Mute::release(folder.path(), &devices).unwrap();
        assert!(!devices.is_muted("speakers") && devices.is_muted("headset"));
        assert!(folder.path().join(JOURNAL).exists());
        devices.change("headset", |device| device.3 = true);
        Mute::release(folder.path(), &devices).unwrap();
        assert!(!devices.is_muted("headset"));
        assert!(!folder.path().join(JOURNAL).exists());
    }

    #[test]
    fn release_waits_for_a_late_switch_but_never_overrides_another_choice() -> Result<()> {
        for target in ["speakers", "headset", "tv"] {
            let folder = tempfile::tempdir()?;
            let devices = Fake::new("tv", &[TV, HEADSET, SPEAKERS]);
            Mute::new(folder.path()).hold(&devices)?;
            devices.play_on("tv");
            let mut polls = 0;
            Mute::release_with(folder.path(), &devices, |_| {
                assert!(devices.is_muted("speakers"));
                assert!(
                    Journal::read(folder.path())
                        .unwrap()
                        .unwrap()
                        .moved
                        .is_some()
                );
                polls += 1;
                if polls == 2 {
                    devices.play_on(target);
                }
            })?;
            assert_eq!(polls, if target == "tv" { 10 } else { 2 });
            assert_eq!(
                *devices.default.lock().unwrap(),
                if target == "headset" { "headset" } else { "tv" }
            );
            assert!(!devices.is_muted("speakers"));
            assert!(!folder.path().join(JOURNAL).exists());
        }
        Ok(())
    }

    #[test]
    fn one_failed_unmute_is_retried_without_a_device_event() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let devices = Fake::new("speakers", &[SPEAKERS]);
        Mute::new(folder.path()).hold(&devices)?;
        devices.change("speakers", |d| d.2 = None);
        let mut attempts = 0;
        Mute::release_with(folder.path(), &devices, |_| {
            assert_eq!(
                Journal::read(folder.path()).unwrap().unwrap().muted,
                ["speakers"]
            );
            attempts += 1;
            devices.change("speakers", |d| d.2 = Some(true));
        })?;
        assert_eq!(attempts, 1);
        assert!(!devices.is_muted("speakers"));
        assert!(!folder.path().join(JOURNAL).exists());
        Ok(())
    }

    #[test]
    fn sound_leaves_a_tv_for_the_muted_speakers_and_returns_to_it() {
        let folder = tempfile::tempdir().unwrap();
        let mute = Mute::new(folder.path());
        let devices = Fake::new("tv", &[TV, HEADSET, SPEAKERS]);
        let playing = || *devices.default.lock().unwrap();
        for _ in 0..2 {
            assert_eq!(mute.hold(&devices).unwrap(), Heard::No);
            assert_eq!(playing(), "speakers");
            assert!(devices.is_muted("speakers") && !devices.is_muted("headset"));
        }
        Mute::release(folder.path(), &devices).unwrap();
        assert_eq!(playing(), "tv");
        assert!(!devices.is_muted("speakers"));
        assert!(!folder.path().join(JOURNAL).exists());

        // Switched off meanwhile: the speakers sound again, and the TV is chosen once it is back.
        mute.hold(&devices).unwrap();
        devices.change("tv", |device| device.3 = false);
        Mute::release(folder.path(), &devices).unwrap();
        assert_eq!(playing(), "speakers");
        assert!(!devices.is_muted("speakers"));
        devices.change("tv", |device| device.3 = true);
        Mute::release(folder.path(), &devices).unwrap();
        assert_eq!(playing(), "tv");

        // macOS names no default for a moment: the TV is not forgotten.
        mute.hold(&devices).unwrap();
        devices.play_on("nothing");
        Mute::release(folder.path(), &devices).unwrap();
        assert!(folder.path().join(JOURNAL).exists());
        devices.play_on("speakers");
        Mute::release(folder.path(), &devices).unwrap();
        assert_eq!(playing(), "tv");

        // What the user picks during the stream stays picked.
        mute.hold(&devices).unwrap();
        devices.play_on("headset");
        mute.hold(&devices).unwrap();
        assert!(devices.is_muted("headset") && !devices.is_muted("speakers"));
        Mute::release(folder.path(), &devices).unwrap();
        assert_eq!(playing(), "headset");
        assert!(!devices.is_muted("headset"));
        assert!(!folder.path().join(JOURNAL).exists());
    }
}
