//! What the setup window asks. An installed Rubylight already has its answers: running setup over
//! it asks one question, not the optional pages of a first installation again.
use crate::install::Activity;
use std::path::Path;

/// The button that brings the optional pages back.
pub const CHANGE_OPTIONS: &str = "Change options…";

/// The optional pages that follow the first one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    pub usbip: bool,
    pub wake: bool,
}
impl Pages {
    /// Every page the command line did not answer.
    pub fn all(usbip: Option<bool>, wake: Option<bool>) -> Self {
        Self {
            usbip: usbip.is_none(),
            wake: wake.is_none(),
        }
    }
    /// Those still without an answer from an earlier run, for an update in place.
    pub fn unanswered(self, profile: &Path) -> Self {
        Self {
            usbip: self.usbip && crate::usbip::remembered(profile).is_none(),
            wake: self.wake && crate::wake::remembered(profile).is_none(),
        }
    }
    pub fn any(self) -> bool {
        self.usbip || self.wake
    }
}

/// The first page's heading and the button that starts the work.
pub fn heading(updating: bool) -> String {
    if updating {
        format!("Update Rubylight to {}", env!("CARGO_PKG_VERSION"))
    } else {
        format!("Install Rubylight {}", env!("CARGO_PKG_VERSION"))
    }
}
pub fn start(updating: bool) -> &'static str {
    if updating {
        "Update Rubylight"
    } else {
        "Install Rubylight"
    }
}

/// What happens to streams and open games. `updating`: only Rubylight's own service stops. `previous_host`:
/// setup stops a host, which can't always say whether it streams.
pub fn streams(activity: Activity, updating: bool, previous_host: bool) -> Option<&'static str> {
    if activity == Activity::Open {
        Some(
            "No device is streaming, but Rubylight reports that a game or Work is still open on this PC. If so, save your work first: installing closes it. If nothing is open, go on: Rubylight 8.0 can report this by mistake.",
        )
    } else if activity == Activity::Streaming {
        Some(
            "Rubylight is streaming. Installing ends the stream and closes games started from Moonlight; connect again when setup has finished.",
        )
    } else if updating {
        Some(
            "Rubylight restarts during the update. A stream that starts meanwhile ends; connect again when setup has finished.",
        )
    } else if previous_host {
        Some(
            "A streaming host is already installed on this PC. Setup stops it, so any stream it is serving ends and games started from it close; connect again when setup has finished.",
        )
    } else {
        None
    }
}

/// What to say right before installing about something that began after the first page asked.
/// With a `previous_host` that page already said that a stream ends, but not that a game or Work
/// closes.
pub fn started_meanwhile(
    before: Activity,
    now: Activity,
    previous_host: bool,
) -> Option<&'static str> {
    let unsaid = now == Activity::Open || (now == Activity::Streaming && !previous_host);
    (before == Activity::Idle && unsaid)
        .then(|| streams(now, false, false))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_asks_only_what_was_never_answered() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path();
        let all = Pages::all(None, None);
        assert_eq!(all.unanswered(profile), all, "nothing was answered yet");
        crate::usbip::remember(profile, false)?;
        assert_eq!(
            all.unanswered(profile),
            Pages {
                usbip: false,
                wake: true
            },
            "a no is an answer too"
        );
        crate::wake::remember(profile, true)?;
        assert!(!all.unanswered(profile).any());
        // Change options… asks both again, except what the command line answered.
        assert!(all.usbip && all.wake);
        let explicit = Pages::all(Some(true), None);
        assert!(!explicit.usbip && explicit.wake);
        // A damaged answer is asked again.
        std::fs::write(profile.join("wake-on-lan.json"), b"interrupted write")?;
        assert!(all.unanswered(profile).wake);
        Ok(())
    }

    #[test]
    fn an_update_speaks_of_rubylight_not_of_another_host() {
        assert!(heading(true).starts_with("Update Rubylight to "));
        assert!(heading(false).starts_with("Install Rubylight "));
        assert_eq!(start(true), "Update Rubylight");
        let update = streams(Activity::Idle, true, true).unwrap();
        assert!(update.contains("Rubylight restarts"), "{update}");
        let replaced = streams(Activity::Idle, false, true).unwrap();
        assert!(replaced.contains("Setup stops it"), "{replaced}");
        for updating in [true, false] {
            let live = streams(Activity::Streaming, updating, true).unwrap();
            assert!(live.contains("ends the stream"), "{live}");
        }
        assert_eq!(streams(Activity::Idle, false, false), None);
        // Nobody streams: that is not what the window says, but that work may be lost.
        let open = streams(Activity::Open, true, true).unwrap();
        assert!(open.contains("save your work first") && !open.contains("ends the stream"));
    }

    #[test]
    fn a_game_opened_while_setup_asks_is_named_before_it_is_closed() {
        use Activity::{Idle, Open, Streaming};
        // In an update too, where a host is always there.
        for previous_host in [true, false] {
            let text = started_meanwhile(Idle, Open, previous_host).unwrap();
            assert!(text.contains("save your work first"));
            assert_eq!(started_meanwhile(Idle, Idle, previous_host), None);
            // The first page has said it.
            assert_eq!(started_meanwhile(Open, Open, previous_host), None);
            assert_eq!(started_meanwhile(Streaming, Streaming, previous_host), None);
        }
        assert!(started_meanwhile(Idle, Streaming, false).is_some());
        assert_eq!(started_meanwhile(Idle, Streaming, true), None);
    }
}
