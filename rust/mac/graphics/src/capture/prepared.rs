//! Encoder pre-warming before capture. No hardware encoder is opened on macOS yet, so preparation
//! completes immediately.

use butterpollo_config::config::Config;
use std::time::{Duration, Instant};

pub struct Preparing(());

impl Preparing {
    pub fn wait(&self, _limit: Duration, _stop: &dyn Fn() -> bool) -> bool {
        true
    }
}

pub fn prepare(
    _output: &str,
    _config: &Config,
    _ten_bit: bool,
    done: impl FnOnce(Instant, Duration) + Send + 'static,
) -> Preparing {
    let now = Instant::now();
    done(now, Duration::ZERO);
    Preparing(())
}

pub fn release() {}
