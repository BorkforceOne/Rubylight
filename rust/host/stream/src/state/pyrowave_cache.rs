//! A successful user-session check can serve the Windows sign-in screen.
use super::{Host, codec_probe::PYROWAVE_CODECS};
use butterpollo_media_policy::encoder_start::Gpu;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize)]
struct Checked {
    gpu: Gpu,
    version: String,
    flags: u32,
}

fn restore(path: &Path, gpu: &Gpu, version: &str) -> Option<u32> {
    let checked: Checked = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (checked.version == version
        && checked.gpu == *gpu
        && !gpu.card.is_empty()
        && !gpu.driver.is_empty()
        && checked.flags != 0
        && checked.flags & !PYROWAVE_CODECS == 0)
        .then_some(checked.flags)
}

impl Host {
    pub(super) fn cached_pyrowave(&self, gpu: &Gpu) -> Option<u32> {
        restore(
            &self.directory.join("pyrowave-check.json"),
            gpu,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(super) fn remember_pyrowave(&self, flags: u32) {
        let path = self.directory.join("pyrowave-check.json");
        let gpu = self.encoder_starts.checked();
        if flags == 0 || gpu.card.is_empty() || gpu.driver.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        let check = Checked {
            gpu,
            version: env!("CARGO_PKG_VERSION").into(),
            flags,
        };
        if let Ok(bytes) = serde_json::to_vec(&check)
            && let Err(error) = butterpollo_session::state::atomic_write(&path, &bytes)
        {
            tracing::warn!(%error, "could not save the PyroWave check");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_support::Fixture;

    #[test]
    fn pyrowave_restart_requires_the_same_card_driver_and_host() {
        let f = Fixture::new();
        let gpu = Gpu {
            card: "card".into(),
            driver: "driver".into(),
        };
        f.host.encoder_starts.checks(&gpu, &f.host.warnings);
        f.host.remember_pyrowave(0x0280_0000);
        let restarted = Fixture::load(f.host.directory.clone());
        assert_eq!(restarted.host.cached_pyrowave(&gpu), Some(0x0280_0000));
        for other in [
            Gpu {
                card: "new".into(),
                ..gpu.clone()
            },
            Gpu {
                driver: "new".into(),
                ..gpu.clone()
            },
            Gpu::default(),
        ] {
            assert_eq!(restarted.host.cached_pyrowave(&other), None);
        }
        let path = f.host.directory.join("pyrowave-check.json");
        assert_eq!(restore(&path, &gpu, "new"), None);
        f.host.remember_pyrowave(1);
        assert_eq!(restarted.host.cached_pyrowave(&gpu), None);
        f.host.remember_pyrowave(0);
        assert!(!path.exists());
    }
}
