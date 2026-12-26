//! Co-op on one PC. Nucleus Co-op, which starts and arranges a game's instances, is a Windows
//! program that hooks Windows games from outside, so none is found here and no session starts.
//! The modules that say so are Linux', whose answer is the same.
use anyhow::anyhow;
pub(crate) use std::convert::Infallible as Never;

fn unsupported() -> anyhow::Error {
    anyhow!("Nucleus Co-op needs Windows and is not available on macOS")
}

pub mod desktop {
    //! The desktop its instances would be on.
    #[derive(Default)]
    pub struct Win32;
}
#[path = "../../../linux/io/src/nucleus/elevation.rs"]
pub mod elevation;
#[path = "../../../linux/io/src/nucleus/files.rs"]
pub mod files;
#[path = "../../../linux/io/src/nucleus/install.rs"]
pub mod install;
#[path = "../../../linux/io/src/nucleus/instances.rs"]
pub mod instances;
#[path = "../../../linux/io/src/nucleus/layers.rs"]
pub mod layers;
#[path = "../../../linux/io/src/nucleus/pads.rs"]
pub mod pads;
#[path = "../../../linux/io/src/nucleus/session.rs"]
pub mod session;
#[path = "../../../linux/io/src/nucleus/user_copy.rs"]
pub mod user_copy;
