//! A GPU that reset or went away under the stream.

/// The errno the kernel or a driver library gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceLost(pub i32);

impl DeviceLost {
    pub fn power_changed(preparing: bool) {
        rubylight_linux_encode::Card::power_changed(preparing);
        crate::capture::prepared::release();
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
        DeviceLost::power_changed(true);
        DeviceLost::power_changed(false);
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
