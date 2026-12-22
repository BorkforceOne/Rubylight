//! One later attempt at Windows Graphics Capture after Windows refused it for a display (#247).

use super::FULLSCREEN_PROBE;
use std::time::{Duration, Instant};

/// How long a stream stays on the Desktop Duplication that opened in place of
/// Windows Graphics Capture before it asks once more. Opening already waits
/// half a second for a display that is still changing; a slower change is over
/// by then.
pub(super) const REFUSED_WGC_RETRY: Duration = Duration::from_secs(3);

/// Whether a capture `kind` opens with Windows Graphics Capture, itself or
/// when the display driver cannot push its frames.
pub(super) fn opens_with_wgc(kind: &str) -> bool {
    matches!(kind, "wgc" | "idd-push")
}

/// The one attempt. A PC where Windows Graphics Capture fails for a reason the
/// host cannot know beforehand pays for a single reopen per stream, up to the
/// WGC helper's start timeout; a display it did open for earns another attempt
/// after a later refusal.
#[derive(Debug, Default)]
pub(super) struct RefusedWgc {
    due: Option<Instant>,
    /// The attempt waits for an exclusive-fullscreen app to leave.
    hidden: bool,
    tried: bool,
}

impl RefusedWgc {
    /// Whether to reopen on Windows Graphics Capture now, asked while capture
    /// runs. Only a Desktop Duplication that nobody `chose_duplication` for
    /// counts: not the setting, the fullscreen fallback or the stall fallback.
    /// `ready` is false while a UAC prompt or the lock screen hides the desktop,
    /// whose end has its own return, while the primary display stands in for
    /// the stream's, and on a Windows that cannot capture a display this way.
    ///
    /// `hidden_from_wgc` is asked only once the attempt is due: whether an
    /// exclusive-fullscreen app covers the display. Windows Graphics Capture
    /// cannot see it (#123) and Desktop Duplication shows it, so the attempt
    /// waits until the app has been gone as long as a refusal has to last.
    pub(super) fn retry_now(
        &mut self,
        now: Instant,
        kind: &str,
        backend: &str,
        chose_duplication: bool,
        ready: bool,
        hidden_from_wgc: impl FnOnce() -> bool,
    ) -> bool {
        if !opens_with_wgc(kind) || backend != "ddx" || chose_duplication {
            *self = Self::default();
            return false;
        }
        if !ready {
            self.due = None;
            self.hidden = false;
            return false;
        }
        let due = *self.due.get_or_insert(now + REFUSED_WGC_RETRY);
        if self.tried || now < due {
            return false;
        }
        if hidden_from_wgc() {
            self.hidden = true;
            self.due = Some(now + FULLSCREEN_PROBE);
            return false;
        }
        if std::mem::take(&mut self.hidden) {
            self.due = Some(now + REFUSED_WGC_RETRY);
            return false;
        }
        self.tried = true;
        true
    }
}
