//! The note on disk beside each start of a stream's encoder
//! ([`butterpollo_media_policy::encoder_start`]), and what this host leaves out because an
//! earlier one crashed there.

use butterpollo_media_policy::encoder_start::{Gpu, PROVEN, Starts, Tried, encoder_at_fault};
use butterpollo_session::session::Warnings;
use butterpollo_win_io::crash::{Fault, fault};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

const FILE: &str = "encoder-starts.json";
/// The host's warnings about what is left out. They stay until it isn't, because "Try again"
/// (`Host::retry_encoder_starts`) is in them.
pub const FOCUS_LEFT_OUT: &str = "encoder_crash_focus";
pub const CODEC_LEFT_OUT: &str = "encoder_crash_codec";
/// The last host crashed while an encoder started, and nothing is left out for it.
const CRASHED: &str = "encoder_start_crash";

#[derive(Default)]
struct State {
    /// Read from disk with the first question.
    starts: Option<Starts>,
    /// The graphics card and driver the startup check last found.
    checked: Gpu,
    /// See [`CRASHED`].
    crashed_elsewhere: bool,
    /// The host stops: what starts now ends with it.
    stopped: bool,
    next: u64,
}

/// The encoder starts of this host.
pub struct EncoderStarts {
    directory: PathBuf,
    state: Mutex<State>,
}

impl EncoderStarts {
    pub(crate) fn new(directory: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            directory,
            state: Mutex::default(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with<T>(&self, act: impl FnOnce(&mut Starts) -> T) -> T {
        self.act(&mut self.state(), act)
    }

    fn act<T>(&self, state: &mut State, act: impl FnOnce(&mut Starts) -> T) -> T {
        if state.starts.is_none() {
            let (starts, crashed_elsewhere) = self.open();
            state.crashed_elsewhere = crashed_elsewhere;
            state.starts = Some(starts);
        }
        let starts = state.starts.as_mut().expect("opened above");
        let before = starts.clone();
        let result = act(starts);
        if *starts != before {
            self.save(starts);
        }
        result
    }

    /// The note, and whether the last host crashed in other code while an encoder started.
    fn open(&self) -> (Starts, bool) {
        let found = std::fs::read(self.directory.join(FILE)).ok();
        let mut crashed_elsewhere = false;
        let starts = Starts::open(
            found.as_deref(),
            env!("CARGO_PKG_VERSION"),
            std::process::id(),
            |pid, since| {
                let fault = fault(&self.directory, pid, since);
                let in_encoder =
                    matches!(&fault, Fault::Modules(modules) if encoder_at_fault(modules));
                crashed_elsewhere = !in_encoder && fault != Fault::NoReport;
                tracing::warn!(
                    ?fault,
                    in_encoder,
                    "the last host ended while an encoder started"
                );
                in_encoder
            },
        );
        if found.is_some() {
            self.save(&starts);
        }
        (starts, crashed_elsewhere)
    }

    /// Not flushed: a process that dies leaves what it wrote, and a stream's start doesn't wait
    /// for the disk. A blue screen can take the note along.
    fn save(&self, starts: &Starts) {
        let path = self.directory.join(FILE);
        let result = if starts.is_empty() {
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            serde_json::to_vec(starts)
                .map_err(Into::into)
                .and_then(|note| std::fs::write(&path, note))
        };
        if let Err(error) = result {
            tracing::debug!(%error, "the note about the encoder's start could not be kept");
        }
    }

    /// The startup check opens its encoders on `gpu`: says in the console what streams there go
    /// without.
    pub(super) fn checks(&self, gpu: &Gpu, warnings: &Warnings) {
        let mut state = self.state();
        state.checked = gpu.clone();
        self.act(&mut state, |starts| starts.uses(gpu));
        let crashed_elsewhere = std::mem::take(&mut state.crashed_elsewhere);
        drop(state);
        self.warn(gpu, warnings);
        if crashed_elsewhere {
            warnings.set(
                CRASHED,
                "Rubylight crashed while the video encoder started. The crash report doesn't point to the graphics driver's encoder, so nothing was turned off.",
            );
        }
    }

    /// The graphics card and driver the startup check last found.
    pub(super) fn checked(&self) -> Gpu {
        self.state().checked.clone()
    }

    /// Notes that an encoder is about to be made on `gpu`. Keep the result with it.
    pub fn begin(self: &Arc<Self>, gpu: &Gpu, codec: u8, focus: bool) -> Option<Start> {
        let tried = Tried::of(codec, focus)?;
        let mut state = self.state();
        if state.stopped {
            return None;
        }
        state.next += 1;
        let id = state.next;
        let now = crate::session_control::now_ms();
        self.act(&mut state, |starts| starts.begin(id, tried, gpu, now));
        Some(Start {
            starts: self.clone(),
            id,
            focus,
            maps: 0,
            since: None,
            over: false,
        })
    }

    pub fn left_out(&self, gpu: &Gpu, codec: u8, focus: bool) -> bool {
        Tried::of(codec, focus).is_some_and(|tried| self.with(|starts| starts.left_out(gpu, tried)))
    }

    pub(super) fn codec_failed(&self, gpu: &Gpu) -> bool {
        self.with(|starts| starts.codec_failed(gpu))
    }

    /// The person asks for another try of what the warning `code` says is left out. Whether
    /// there was anything to try; `None` for any other warning.
    pub(super) fn try_again(&self, code: &str) -> Option<bool> {
        let focus = match code {
            FOCUS_LEFT_OUT => true,
            CODEC_LEFT_OUT => false,
            _ => return None,
        };
        Some(self.with(|starts| starts.forget_failures(focus)))
    }

    /// The host stops in good order: a start still running is no fault of the driver's, and none
    /// is noted from here on.
    pub fn host_stops(&self) {
        let mut state = self.state();
        state.stopped = true;
        if state.starts.is_some() {
            self.act(&mut state, Starts::stop);
        }
    }

    fn warn(&self, gpu: &Gpu, warnings: &Warnings) {
        if self.left_out(gpu, 0, true) {
            warnings.set(
                FOCUS_LEFT_OUT,
                "The graphics driver crashed with Static area sharpening. It stays off until you update the graphics driver or Rubylight.",
            );
        } else {
            warnings.clear(FOCUS_LEFT_OUT);
        }
        let codecs = [(1, "HEVC"), (2, "AV1")]
            .into_iter()
            .filter(|(codec, _)| self.left_out(gpu, *codec, false))
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(", ");
        if codecs.is_empty() {
            warnings.clear(CODEC_LEFT_OUT);
        } else {
            warnings.set(
                CODEC_LEFT_OUT,
                format!(
                    "The graphics driver crashed with {codecs}. Streams use another codec until you update the graphics driver or Rubylight."
                ),
            );
        }
    }
}

/// One start of an encoder. Dropped, it is over: the encoder is gone and the host is not.
pub struct Start {
    starts: Arc<EncoderStarts>,
    id: u64,
    focus: bool,
    /// The focus maps the driver had taken at the last picture that counted.
    maps: u64,
    since: Option<Instant>,
    over: bool,
}

impl Start {
    /// The encoder took a picture at `now`, and `maps` focus maps so far. With focus only
    /// pictures with a map count: a still or black picture gets none, and proves nothing.
    pub fn encoded(&mut self, now: Instant, maps: impl FnOnce() -> u64) {
        if self.over {
            return;
        }
        if self.focus {
            let maps = maps();
            if maps == std::mem::replace(&mut self.maps, maps) {
                return;
            }
        }
        if now.duration_since(*self.since.get_or_insert(now)) >= PROVEN {
            self.end();
        }
    }
    fn end(&mut self) {
        if !std::mem::replace(&mut self.over, true) {
            self.starts.with(|starts| starts.end(self.id));
        }
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        self.end();
    }
}

/// A profile folder that goes with its test.
#[cfg(test)]
pub(crate) struct TestFolder(pub(crate) PathBuf);
#[cfg(test)]
impl TestFolder {
    pub(crate) fn new() -> Self {
        let folder =
            std::env::temp_dir().join(format!("rubylight-starts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}
#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// The note as it is on disk, if there is one.
#[cfg(test)]
impl TestFolder {
    pub(crate) fn note(&self) -> Option<String> {
        std::fs::read_to_string(self.0.join(FILE)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn gpu(card: &str) -> Gpu {
        Gpu {
            card: card.into(),
            driver: "1.2".into(),
        }
    }
    fn host(folder: &TestFolder) -> Arc<EncoderStarts> {
        EncoderStarts::new(folder.0.clone())
    }
    /// A host that ends while an encoder starts: nothing of it runs any more. With `dump`, the
    /// crash reporter left one that names no module, as after a panic.
    fn ends(folder: &TestFolder, codec: u8, focus: bool, dump: bool) {
        std::mem::forget(host(folder).begin(&gpu("RTX"), codec, focus));
        if dump {
            let crashes = folder.0.join("crashes");
            std::fs::create_dir_all(&crashes).unwrap();
            let name = format!("butterpollo.{}.{}.dmp", std::process::id(), u64::MAX);
            std::fs::write(crashes.join(name), "MDMP").unwrap();
        }
    }
    /// The note of a host that found the encoder at fault for each of `tried`.
    fn failed(folder: &TestFolder, tried: &[Tried]) {
        let next =
            |left: Option<&[u8]>| Starts::open(left, env!("CARGO_PKG_VERSION"), 1, |_, _| true);
        let mut starts = next(None);
        for tried in tried {
            starts.begin(1, *tried, &gpu("RTX"), 0);
            starts = next(Some(&serde_json::to_vec(&starts).unwrap()));
        }
        std::fs::write(folder.0.join(FILE), serde_json::to_vec(&starts).unwrap()).unwrap();
    }
    fn codes(warnings: &Warnings) -> Vec<String> {
        let mut codes: Vec<_> = warnings.snapshot().into_iter().map(|w| w.code).collect();
        codes.sort();
        codes
    }

    #[test]
    fn what_failed_is_left_out_on_its_card_until_asked_again_one_by_one() {
        let folder = TestFolder::new();
        failed(&folder, &[Tried::Focus, Tried::Codec(1), Tried::Codec(2)]);
        let warnings = Warnings::default();
        let next = host(&folder);
        // Another card encodes: nothing is missing there.
        next.checks(&gpu("Radeon"), &warnings);
        assert!(warnings.snapshot().is_empty() && !next.codec_failed(&next.checked()));
        next.checks(&gpu("RTX"), &warnings);
        assert_eq!(codes(&warnings), [CODEC_LEFT_OUT, FOCUS_LEFT_OUT]);
        assert!(
            warnings
                .snapshot()
                .iter()
                .any(|warning| warning.message.contains("crashed with HEVC, AV1."))
        );
        assert_eq!(next.try_again("guest_port"), None);
        assert_eq!(next.try_again(CODEC_LEFT_OUT), Some(true));
        next.checks(&gpu("RTX"), &warnings);
        assert_eq!(codes(&warnings), [FOCUS_LEFT_OUT]);
        assert!(next.left_out(&gpu("RTX"), 1, true) && !next.left_out(&gpu("RTX"), 1, false));
        assert_eq!(next.try_again(FOCUS_LEFT_OUT), Some(true));
        assert_eq!(next.try_again(FOCUS_LEFT_OUT), Some(false));
        assert!(folder.note().is_none());
    }

    #[test]
    fn ends_that_name_no_encoder_leave_nothing_out_and_only_a_crash_is_told() {
        let folder = TestFolder::new();
        for dump in [false, false, true, true] {
            ends(&folder, 1, false, dump);
            let warnings = Warnings::default();
            let next = host(&folder);
            next.checks(&gpu("RTX"), &warnings);
            assert!(!next.left_out(&gpu("RTX"), 1, false));
            let told = if dump { vec![CRASHED] } else { vec![] };
            assert_eq!(codes(&warnings), told);
        }
    }

    #[test]
    fn pictures_for_long_enough_leave_no_note() {
        let folder = TestFolder::new();
        let host = host(&folder);
        let mut start = host.begin(&gpu("RTX"), 1, false).unwrap();
        assert!(folder.note().is_some(), "noted before the driver is asked");
        let first = Instant::now();
        let none = || unreachable!("only focus has maps");
        start.encoded(first, none);
        start.encoded(first + PROVEN - Duration::from_millis(1), none);
        assert!(folder.note().is_some());
        start.encoded(first + PROVEN, none);
        assert!(folder.note().is_none());
        // The stream ends early.
        drop(host.begin(&gpu("RTX"), 1, false));
        assert!(folder.note().is_none());
        assert!(host.begin(&gpu("RTX"), 3, false).is_none());
    }

    #[test]
    fn focus_is_proven_by_maps_and_not_by_a_black_loading_screen() {
        let folder = TestFolder::new();
        let host = host(&folder);
        let mut start = host.begin(&gpu("RTX"), 1, true).unwrap();
        let first = Instant::now();
        for second in 0..60 {
            start.encoded(first + Duration::from_secs(second), || 0);
        }
        assert!(folder.note().is_some());
        // The game's first picture gets a map, and the screen stands still again.
        for second in 60..90 {
            start.encoded(first + Duration::from_secs(second), || 1);
        }
        assert!(folder.note().is_some());
        start.encoded(first + Duration::from_secs(90), || 2);
        assert!(folder.note().is_none());
    }

    #[test]
    fn nothing_is_noted_once_the_host_stops() {
        let folder = TestFolder::new();
        let host = host(&folder);
        let running = host.begin(&gpu("RTX"), 1, false);
        assert!(folder.note().is_some());
        host.host_stops();
        assert!(folder.note().is_none());
        // The startup check goes on in its thread until the process ends.
        assert!(host.begin(&gpu("RTX"), 2, false).is_none());
        assert!(folder.note().is_none());
        drop(running);
    }
}
