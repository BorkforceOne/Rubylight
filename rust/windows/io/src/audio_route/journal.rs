//! Crash-safe `audio-recovery.json` persistence and Windows audio defaults/format restoration.

use super::{
    microphone::{MICROPHONE_ACTIVE, microphone_owns_recording, microphone_owns_recording_with},
    policy::{
        Endpoint, Policy, ROLES, all_endpoints, defaults_for, device_name, device_names, host_owned,
    },
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows::Win32::Media::Audio::*;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct FormatChange {
    pub(super) id: String,
    pub(super) before: Vec<u8>,
    pub(super) applied: Vec<u8>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Journal {
    pub(super) before: [Option<String>; 3],
    pub(super) applied: String,
    pub(super) format: Option<FormatChange>,
    /// The recording defaults at stream start, put back for roles that a host
    /// endpoint (Steam Streaming Microphone) took during the stream.
    #[serde(default)]
    pub(super) capture_before: [Option<String>; 3],
    /// A virtual playback endpoint that was disabled (`DEVICE_STATE_DISABLED`,
    /// e.g. via SoundSwitch or Windows Sound settings) before the stream and
    /// temporarily re-enabled so game audio stays off the host PC speakers (#322).
    #[serde(default)]
    pub(super) reenabled_endpoint: Option<String>,
}

impl Journal {
    pub(super) fn pending(&self) -> bool {
        !self.applied.is_empty()
            || self.format.is_some()
            || self.capture_before.iter().any(Option::is_some)
            || self.reenabled_endpoint.is_some()
    }
}

/// Leaf mutex protecting `audio-recovery.json` read-modify-write against concurrent route setup
/// and microphone acquisition when [`super::ACTIVE`] is temporarily released.
static JOURNAL_FILE: Mutex<()> = Mutex::new(());

pub(super) fn path(directory: &Path) -> PathBuf {
    directory.join("audio-recovery.json")
}

pub(super) fn save(directory: &Path, journal: &Journal) -> Result<()> {
    save_with(&JOURNAL_FILE, &MICROPHONE_ACTIVE, directory, journal)
}

pub(super) fn save_with(
    journal_file: &Mutex<()>,
    mic_active: &std::sync::atomic::AtomicBool,
    directory: &Path,
    journal: &Journal,
) -> Result<()> {
    let _guard = journal_file.lock().unwrap();
    if journal.capture_before.iter().any(Option::is_some)
        && microphone_owns_recording_with(mic_active, directory)
    {
        let mut sanitized = journal.clone();
        sanitized.capture_before = Default::default();
        return butterpollo_session::state::write_json(&path(directory), &sanitized);
    }
    butterpollo_session::state::write_json(&path(directory), journal)
}

pub(super) fn read_journal(directory: &Path) -> Result<Journal> {
    read_journal_with(&JOURNAL_FILE, directory)
}

fn read_journal_with(journal_file: &Mutex<()>, directory: &Path) -> Result<Journal> {
    let bytes = {
        let _guard = journal_file.lock().unwrap();
        std::fs::read(path(directory))?
    };
    Ok(serde_json::from_slice(&bytes)?)
}

pub(super) fn clear_pending_capture_before(directory: &Path) -> Result<()> {
    let _guard = JOURNAL_FILE.lock().unwrap();
    let file = path(directory);
    let Ok(bytes) = std::fs::read(&file) else {
        return Ok(());
    };
    let Ok(mut journal) = serde_json::from_slice::<Journal>(&bytes) else {
        return Ok(());
    };
    if journal.pending() && journal.capture_before.iter().any(Option::is_some) {
        journal.capture_before = Default::default();
        butterpollo_session::state::write_json(&file, &journal)?;
    }
    Ok(())
}

pub(super) trait RestoreBackend {
    fn defaults_for(&self, flow: EDataFlow) -> Result<[Option<String>; 3]>;
    fn set_default(&self, id: &str, role: ERole) -> Result<()>;
    fn format(&self, id: &str) -> Result<Vec<u8>>;
    fn set_format(&self, id: &str, format: &[u8]) -> Result<()>;
    fn set_visibility(&self, _id: &str, _visible: bool) -> Result<()> {
        Ok(())
    }
}

struct HostRestoreBackend(Policy);

impl RestoreBackend for HostRestoreBackend {
    fn defaults_for(&self, flow: EDataFlow) -> Result<[Option<String>; 3]> {
        defaults_for(flow)
    }
    fn set_default(&self, id: &str, role: ERole) -> Result<()> {
        self.0.set_default(id, role)
    }
    fn format(&self, id: &str) -> Result<Vec<u8>> {
        self.0.format(id)
    }
    fn set_format(&self, id: &str, format: &[u8]) -> Result<()> {
        self.0.set_format(id, format)
    }
    fn set_visibility(&self, id: &str, visible: bool) -> Result<()> {
        self.0.set_visibility(id, visible)
    }
}

pub(super) fn restore(directory: &Path) -> Result<()> {
    restore_inner_report(directory, false).0
}

pub(super) fn restore_inner_report(directory: &Path, quiet_retry: bool) -> (Result<()>, bool) {
    let file = path(directory);
    if !file.exists() {
        return (Ok(()), false);
    }
    let _com = match crate::os_helpers::ComGuard::new() {
        Ok(com) => com,
        Err(error) => return (Err(error), false),
    };
    let policy = match Policy::new() {
        Ok(policy) => policy,
        Err(error) => return (Err(error), false),
    };
    let all = all_endpoints();
    restore_with_logging_lock_report(
        &JOURNAL_FILE,
        directory,
        &all,
        microphone_owns_recording(directory),
        &HostRestoreBackend(policy),
        quiet_retry,
    )
}

#[cfg(test)]
pub(super) fn restore_with(
    directory: &Path,
    all: &[Endpoint],
    mic_owns_recording: bool,
    backend: &dyn RestoreBackend,
) -> Result<()> {
    restore_with_logging_lock(
        &JOURNAL_FILE,
        directory,
        all,
        mic_owns_recording,
        backend,
        false,
    )
}

#[cfg(test)]
pub(super) fn restore_with_logging_lock(
    journal_file: &Mutex<()>,
    directory: &Path,
    all: &[Endpoint],
    mic_owns_recording: bool,
    backend: &dyn RestoreBackend,
    quiet_retry: bool,
) -> Result<()> {
    restore_with_logging_lock_report(
        journal_file,
        directory,
        all,
        mic_owns_recording,
        backend,
        quiet_retry,
    )
    .0
}

fn restore_with_logging_lock_report(
    journal_file: &Mutex<()>,
    directory: &Path,
    all: &[Endpoint],
    mic_owns_recording: bool,
    backend: &dyn RestoreBackend,
    quiet_retry: bool,
) -> (Result<()>, bool) {
    let mut journal = match read_journal_with(journal_file, directory) {
        Ok(journal) => journal,
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            return (Ok(()), false);
        }
        Err(error) => return (Err(error), false),
    };
    if !journal.pending() {
        return (Ok(()), false);
    }
    // A role on the endpoint this host set, or on a Steam endpoint, goes back to
    // the user's device. A Steam endpoint is never restored to. (`applied` is
    // the user's own device when the stream plays on the host, so it only
    // marks the roles to switch.)
    let steam = |id: &str| host_owned(all, id);
    let switchable = |id: &str| id.eq_ignore_ascii_case(&journal.applied) || host_owned(all, id);
    // Every role and the format are tried: one device that is unavailable
    // (Bluetooth off, a TV's audio not back yet) must not leave the others.
    // Windows' IPolicyConfig::SetDefaultEndpoint can also return S_OK while
    // silently ignoring an unplugged/powered-off HDMI endpoint, leaving the
    // role on Steam Streaming Speakers (issue #200). Reading back the defaults
    // catches that so the journal stays pending until the endpoint returns or
    // the user selects another non-host device.
    let mut failed = None;
    let mut playback_failed = false;
    let mut restored = 0;
    let mut called_set_default = false;
    let mut playback_after: Option<[Option<String>; 3]> = None;
    for (flow, direction, saved) in [
        (eRender, "playback", &journal.before),
        (eCapture, "recording", &journal.capture_before),
    ] {
        if flow == eCapture && mic_owns_recording {
            continue;
        }
        let current = match backend.defaults_for(flow) {
            Ok(current) => current,
            Err(error) => {
                if flow == eRender {
                    playback_failed = true;
                }
                failed.get_or_insert(error);
                continue;
            }
        };
        let targets = butterpollo_media_policy::audio_defaults::restore_targets(saved, steam);
        let mut attempted = Vec::new();
        for (index, target) in
            butterpollo_media_policy::audio_defaults::switches(&current, &targets, switchable)
        {
            let role = butterpollo_media_policy::audio_defaults::ROLE_NAMES[index];
            // An empty enumeration is a failed one, not proof every device
            // is absent: only skip when endpoints were actually listed.
            if !all.is_empty()
                && !all
                    .iter()
                    .any(|endpoint| endpoint.id.eq_ignore_ascii_case(&target))
            {
                // The saved device is not present (powered off or disabled; `all` holds only
                // active endpoints): don't call SetDefaultEndpoint for it. Windows fires
                // default-change notifications for the attempt even though nothing changes,
                // and the restore watcher would retry every debounce (250 ms) forever,
                // spamming default-device changes while the host runs (#259). The journal
                // stays pending; the endpoint's return (or the safety poll) retries it.
                if flow == eRender {
                    playback_failed = true;
                }
                failed.get_or_insert_with(|| {
                    anyhow::anyhow!(
                        "audio default ({direction} {role}) still waiting for its device to return"
                    )
                });
                continue;
            }
            called_set_default = true;
            match backend.set_default(&target, ROLES[index]) {
                Ok(()) => attempted.push((index, target)),
                Err(error) => {
                    if quiet_retry {
                        tracing::debug!(
                            direction,
                            role,
                            device = %device_name(all, Some(&target)),
                            error = %format!("{error:#}"),
                            "audio default could not be restored yet"
                        );
                    } else {
                        tracing::warn!(
                            direction,
                            role,
                            device = %device_name(all, Some(&target)),
                            error = %format!("{error:#}"),
                            "audio default could not be restored"
                        );
                    }
                    if flow == eRender {
                        playback_failed = true;
                    }
                    failed.get_or_insert(error.context("restoring the previous audio endpoint"));
                }
            }
        }
        if !attempted.is_empty() {
            match backend.defaults_for(flow) {
                Ok(after) => {
                    for (index, target) in attempted {
                        let role = butterpollo_media_policy::audio_defaults::ROLE_NAMES[index];
                        let actual = after[index].as_deref();
                        if actual.is_none() || actual.is_some_and(switchable) {
                            if quiet_retry {
                                tracing::debug!(
                                    direction,
                                    role,
                                    target = %device_name(all, Some(&target)),
                                    actual = %device_name(all, actual),
                                    "Windows kept the host audio endpoint after restore; still waiting for the previous device"
                                );
                            } else {
                                tracing::warn!(
                                    direction,
                                    role,
                                    target = %device_name(all, Some(&target)),
                                    actual = %device_name(all, actual),
                                    "Windows kept the host audio endpoint after restore; will retry when the previous device becomes active"
                                );
                            }
                            if flow == eRender {
                                playback_failed = true;
                            }
                            failed.get_or_insert_with(|| {
                                anyhow::anyhow!(
                                    "Windows kept the host audio endpoint ({direction} {role}) after restore"
                                )
                            });
                        } else {
                            restored += 1;
                            tracing::info!(
                                direction,
                                role,
                                device = %device_name(all, actual),
                                from = %device_name(all, current[index].as_deref()),
                                "audio default restored"
                            );
                        }
                    }
                    if flow == eRender {
                        playback_after = Some(after);
                    }
                }
                Err(error) => {
                    if quiet_retry {
                        tracing::debug!(
                            direction,
                            error = %format!("{error:#}"),
                            "could not verify restored audio defaults"
                        );
                    } else {
                        tracing::warn!(
                            direction,
                            error = %format!("{error:#}"),
                            "could not verify restored audio defaults"
                        );
                    }
                    if flow == eRender {
                        playback_failed = true;
                    }
                    failed.get_or_insert(error.context("verifying restored audio defaults"));
                }
            }
        } else if flow == eRender {
            playback_after = Some(current);
        }
    }
    let mut journal_dirty = false;
    if let Some(format) = &journal.format {
        let is_virtual = all.iter().any(|endpoint| {
            endpoint.id.eq_ignore_ascii_case(&format.id)
                && (endpoint.virtual_sink
                    || butterpollo_media_policy::audio_defaults::host_owned(
                        &endpoint.name,
                        &endpoint.adapter,
                    ))
        });
        if is_virtual {
            // Host-owned virtual sinks (e.g. Steam Streaming Speakers) stay idle once
            // Windows defaults return to the user's real speakers. Keeping their 48 kHz
            // mix format avoids the ~2 s `IPolicyConfig::SetDeviceFormat` stall on
            // teardown and lets the next launch hit the <1 ms format-match fast path.
            tracing::debug!(
                device = %device_name(all, Some(&format.id)),
                "retaining 48 kHz mix format on host-owned virtual sink across teardown"
            );
            journal.format = None;
            journal_dirty = true;
        } else {
            match backend.format(&format.id) {
                Ok(current) if current == format.before => {
                    // Already in the original format (including when before == applied):
                    // skip set_format so Windows does not emit property-change notifications
                    // and clear the format entry even if default-device restore still fails.
                    journal.format = None;
                    journal_dirty = true;
                }
                Ok(current) if current == format.applied => {
                    // Never reformat an endpoint that is still an active default playback
                    // device because restoring the previous speakers failed (e.g. HDMI TV off
                    // while a game is still running on the sink): changing the mix format
                    // invalidates running games' WASAPI clients (#226). When no playback
                    // default restore failed (e.g. a headless PC, a custom virtual sink that
                    // was already default, or a role that had no prior default), restore the
                    // saved format immediately so the journal clears cleanly.
                    let still_default = playback_failed
                        && playback_after.as_ref().is_none_or(|defaults| {
                            defaults
                                .iter()
                                .flatten()
                                .any(|id| id.eq_ignore_ascii_case(&format.id))
                        });
                    if still_default {
                        if quiet_retry {
                            tracing::debug!(
                                device = %device_name(all, Some(&format.id)),
                                "deferring audio format restore while endpoint is still an active default"
                            );
                        } else {
                            tracing::info!(
                                device = %device_name(all, Some(&format.id)),
                                "deferring audio format restore while endpoint is still an active default"
                            );
                        }
                        failed.get_or_insert_with(|| {
                            anyhow::anyhow!(
                                "deferred audio format restore while endpoint is still an active default"
                            )
                        });
                    } else {
                        match backend.set_format(&format.id, &format.before) {
                            Ok(()) => {
                                journal.format = None;
                                journal_dirty = true;
                            }
                            Err(error) => {
                                failed.get_or_insert(error);
                            }
                        }
                    }
                }
                Ok(_) => {
                    // Format was changed externally away from what this host applied; leave it
                    // untouched and stop tracking format restore on retries.
                    journal.format = None;
                    journal_dirty = true;
                }
                Err(error) => {
                    failed.get_or_insert(error);
                }
            }
        }
    }
    if let Some(reenabled) = journal.reenabled_endpoint.clone() {
        let still_default = playback_failed
            || playback_after.as_ref().is_none_or(|defaults| {
                defaults
                    .iter()
                    .flatten()
                    .any(|id| id.eq_ignore_ascii_case(&reenabled))
            });
        if still_default {
            if quiet_retry {
                tracing::debug!(
                    device = %device_name(all, Some(&reenabled)),
                    "deferring virtual audio sink re-disable while endpoint is still an active default"
                );
            } else {
                tracing::info!(
                    device = %device_name(all, Some(&reenabled)),
                    "deferring virtual audio sink re-disable while endpoint is still an active default"
                );
            }
            failed.get_or_insert_with(|| {
                anyhow::anyhow!(
                    "deferred virtual audio sink re-disable while endpoint is still an active default"
                )
            });
        } else {
            match backend.set_visibility(&reenabled, false) {
                Ok(()) => {
                    tracing::info!(
                        device = %device_name(all, Some(&reenabled)),
                        "re-disabled virtual audio sink that was disabled before the stream"
                    );
                    journal.reenabled_endpoint = None;
                    journal_dirty = true;
                }
                Err(error) => {
                    if quiet_retry {
                        tracing::debug!(
                            device = %device_name(all, Some(&reenabled)),
                            error = %format!("{error:#}"),
                            "could not re-disable virtual audio sink yet"
                        );
                    } else {
                        tracing::warn!(
                            device = %device_name(all, Some(&reenabled)),
                            error = %format!("{error:#}"),
                            "could not re-disable virtual audio sink"
                        );
                    }
                    failed.get_or_insert(error.context("re-disabling virtual audio sink"));
                }
            }
        }
    }
    if !quiet_retry || restored > 0 || failed.is_none() {
        let playback = backend
            .defaults_for(eRender)
            .map(|d| device_names(all, &d))
            .unwrap_or_default();
        let recording = backend
            .defaults_for(eCapture)
            .map(|d| device_names(all, &d))
            .unwrap_or_default();
        tracing::info!(
            restored,
            playback = %playback,
            recording = %recording,
            "audio defaults after the stream (console | multimedia | communications)"
        );
    }
    if let Some(error) = failed {
        if journal_dirty && let Err(save_error) = save(directory, &journal) {
            tracing::warn!(
                error = %format!("{save_error:#}"),
                "could not persist updated audio recovery journal"
            );
        }
        return (Err(error), called_set_default);
    }
    (save(directory, &Journal::default()), called_set_default)
}

/// Whether a playback audio restore journal is currently pending on disk.
pub(super) fn has_pending_playback(directory: &Path) -> bool {
    pending(directory).is_some()
}

/// The journal of a restore that has not completed yet, if any.
pub(super) fn pending(directory: &Path) -> Option<Journal> {
    let bytes = {
        let _guard = JOURNAL_FILE.lock().unwrap();
        std::fs::read(path(directory)).ok()?
    };
    let journal: Journal = serde_json::from_slice(&bytes).ok()?;
    journal.pending().then_some(journal)
}

/// The defaults to restore after this stream. When a restore is still
/// pending (the speakers were off when the last stream ended), a role that
/// is still on the endpoint this host set keeps the original from then: the
/// current default would be the virtual sink, and the user's speakers would
/// be lost for good.
pub(super) fn originals(
    current: [Option<String>; 3],
    pending: Option<&Journal>,
    owned: impl Fn(&str) -> bool,
) -> [Option<String>; 3] {
    let Some(pending) = pending.filter(|journal| !journal.applied.is_empty()) else {
        return current;
    };
    butterpollo_media_policy::audio_defaults::with_pending(current, Some(&pending.before), |id| {
        id.eq_ignore_ascii_case(&pending.applied) || owned(id)
    })
}
