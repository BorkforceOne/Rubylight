//! A GPU that reset or went away under the stream.

/// The errno the kernel or a driver library gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceLost(pub i32);

// A missing second logind signal must not leave the host asleep forever.
// Serialise the fallback against a real wake and the next suspend.
static SLEEP: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

fn change_power(preparing: bool, expected: Option<u64>) -> Option<u64> {
    let mut sequence = SLEEP.lock().unwrap_or_else(|e| e.into_inner());
    if expected.is_some_and(|ticket| ticket != *sequence) {
        return None;
    }
    *sequence = sequence.wrapping_add(1);
    rubylight_linux_encode::Card::power_changed(preparing);
    crate::capture::prepared::power_change();
    if !preparing {
        crate::encoder::after_wake();
    }
    Some(*sequence)
}

impl DeviceLost {
    /// Distinct from a real driver cancellation.
    pub const SLEEP: Self = Self(-libc::ECANCELED);
    pub fn power_changed(preparing: bool) {
        let ticket = change_power(preparing, None);
        if preparing {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(60));
                change_power(false, ticket);
            });
        }
    }

    pub fn interrupted_by_sleep() -> impl Fn() -> bool {
        let cycle = rubylight_linux_encode::Card::default();
        move || cycle.stale()
    }

    /// Set only by our AMD stall watch, independent of a native EIO.
    pub const AMD_TIMEOUT: Self = Self(libc::ETIMEDOUT);
    /// An encoder I/O error can mean a video-ring reset. Never open another
    /// context on the affected node until the host restarts.
    pub fn fatal(self) -> bool {
        self.0 == libc::EIO || self == Self::AMD_TIMEOUT
    }
    pub fn latched(node: Option<&str>) -> Option<Self> {
        use rubylight_linux_encode::Card;
        if !Card::any_stopped() {
            return None;
        }
        let card = Card::new(node);
        (card.stopped() && !card.stale()).then_some(Self(libc::EIO))
    }

    pub fn selected(config: &butterpollo_config::config::Config) -> Option<Self> {
        if !rubylight_linux_encode::Card::any_stopped() {
            return None;
        }
        let node = crate::capture::stream_node(config).ok();
        Self::latched(node.as_deref().and_then(std::path::Path::to_str))
    }

    /// The child process does not receive the parent's sleep notifications.
    pub fn watch_probe() -> impl FnOnce(Option<&str>) {
        use rubylight_linux_encode::Card;
        let cycle = Card::default();
        move |node| {
            let card = Card::new(node);
            if !cycle.stale() {
                card.stop();
            }
        }
    }

    pub fn check(node: Option<&str>) -> anyhow::Result<()> {
        if let Some(loss) = Self::latched(node) {
            return Err(loss.into());
        }
        Ok(())
    }

    /// The render node can disappear when an external GPU is disconnected. Driver errors
    /// on a node which still exists are reported by the encoder or capture itself.
    pub fn capture(gpu: &crate::capture::Device) -> Option<Self> {
        if let Some(loss) = Self::latched(gpu.node.as_deref().and_then(std::path::Path::to_str)) {
            return Some(loss);
        }
        gpu.node
            .as_ref()?
            .try_exists()
            .is_ok_and(|found| !found)
            .then_some(Self(libc::ENODEV))
    }
    /// `ENODEV` is an unplugged GPU, `ECANCELED` and `EIO` a context lost in a reset.
    pub fn from_errno(code: i32) -> Option<Self> {
        matches!(code, libc::ENODEV | libc::ECANCELED | libc::EIO).then_some(Self(code))
    }
    /// Only a loss that somebody classified counts: an `EIO` anywhere else is a file's.
    pub fn from_error(error: &anyhow::Error) -> Option<Self> {
        error
            .downcast_ref::<Self>()
            .or_else(|| error.chain().find_map(|cause| cause.downcast_ref()))
            .copied()
    }
}
impl std::fmt::Display for DeviceLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if *self == Self::SLEEP {
            return f.write_str("The PC was asleep. The picture will return in a moment.");
        }
        if *self == Self::AMD_TIMEOUT {
            return f.write_str(crate::encoder::interrupted::messages::STOPPED);
        }
        if self.fatal() {
            return f.write_str(
                "The graphics driver failed. GPU work stopped until the host restarts.",
            );
        }
        write!(
            f,
            "GPU device lost: {}",
            std::io::Error::from_raw_os_error(self.0)
        )
    }
}
impl std::error::Error for DeviceLost {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_discards_a_late_child_fault_but_reports_a_fresh_one() {
        // Exercise the real process-wide notification in an isolated test child.
        if std::env::var_os("RUBYLIGHT_FAKE_CHILD_PROBE").is_none() {
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .env("RUBYLIGHT_FAKE_CHILD_PROBE", "1")
                .arg("resume_discards_a_late_child_fault")
                .output()
                .unwrap();
            assert!(
                run.status.success() && String::from_utf8_lossy(&run.stdout).contains("1 passed"),
                "{run:?}"
            );
            return;
        }
        let node = Some("renderD239");
        let before = DeviceLost::watch_probe();
        let cancelled = DeviceLost::interrupted_by_sleep();
        let first = change_power(true, None);
        assert!(cancelled());
        DeviceLost::power_changed(false);
        let fresh = DeviceLost::interrupted_by_sleep();
        assert!(change_power(false, first).is_none());
        assert!(!fresh());
        let second = change_power(true, None);
        assert!(DeviceLost::interrupted_by_sleep()());
        assert!(change_power(false, second).is_some());
        assert!(!DeviceLost::interrupted_by_sleep()());
        before(node);
        assert!(DeviceLost::latched(node).is_none());
        DeviceLost::watch_probe()(node);
        assert!(DeviceLost::latched(node).unwrap().fatal());
        assert!(DeviceLost::latched(Some("renderD240")).is_none());
    }

    #[test]
    fn a_loss_is_found_under_and_over_other_errors() {
        let loss = DeviceLost::from_errno(libc::ENODEV).unwrap();
        assert!(!loss.fatal());
        assert!(DeviceLost(libc::EIO).fatal());
        for error in [
            anyhow::Error::new(loss).context("encoding failed"),
            anyhow::anyhow!("no picture")
                .context(loss)
                .context("capture"),
        ] {
            assert_eq!(DeviceLost::from_error(&error), Some(loss));
        }
        let file = anyhow::Error::from(std::io::Error::from_raw_os_error(libc::EIO));
        assert_eq!(DeviceLost::from_error(&file), None);
        assert_eq!(DeviceLost::from_errno(libc::EAGAIN), None);
    }
}
