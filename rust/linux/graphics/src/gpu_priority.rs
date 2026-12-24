//! GPU scheduling. Linux has no scheduling class for a whole process; an encoder's queue priority
//! is asked for where the queue is made.
use anyhow::Result;

pub fn configure(
    _gpu: &crate::capture::Device,
    _config: &butterpollo_config::config::Config,
) -> Result<()> {
    Ok(())
}
