//! GPU device-loss marker carried across stream and probe errors.

/// The OS error code associated with a lost graphics device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceLost(pub i32);

impl DeviceLost {
    pub fn fatal(self) -> bool {
        self.0 == libc::EIO
    }

    pub fn fatal_latched() -> bool {
        false
    }

    pub fn latched() -> Option<Self> {
        None
    }

    pub fn latch() -> Self {
        Self(libc::EIO)
    }

    pub fn check() -> anyhow::Result<()> {
        Ok(())
    }

    pub fn capture(_gpu: &crate::capture::Device) -> Option<Self> {
        None
    }

    pub fn from_errno(code: i32) -> Option<Self> {
        matches!(code, libc::ENODEV | libc::ECANCELED | libc::EIO).then_some(Self(code))
    }

    pub fn from_error(error: &anyhow::Error) -> Option<Self> {
        error
            .downcast_ref::<Self>()
            .or_else(|| error.chain().find_map(|cause| cause.downcast_ref()))
            .copied()
    }
}

impl std::fmt::Display for DeviceLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
