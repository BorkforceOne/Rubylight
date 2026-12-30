//! Process-local encoder observations. No encoder or disk access on a read. The
//! standard codec check stops at the first packet, so never supplies a percentile.
use super::{Session, Shared};
use butterpollo_config::config::Config;
use butterpollo_media_policy::encoder_start::Gpu;
use butterpollo_session::state::Client;
use rubylight_native_api::measurement::*;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Recent {
    settings: String,
    path: String,
    rows: Vec<(Instant, Encoder)>,
}

fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for p in parts {
        hash.update(p.len().to_le_bytes());
        hash.update(p.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

fn settings(c: &Config) -> String {
    digest(
        &[
            "stream_preset",
            "capture",
            "output_name",
            "encoder",
            "adapter_name",
            "nvenc_preset",
            "amd_quality",
            "qsv_preset",
            "sw_preset",
            "encoder_focus",
        ]
        .map(|k| c.get(k, "")),
    )
}

impl Recent {
    fn prune(&mut self, now: Instant) {
        self.rows.retain(|(at, _)| {
            now.checked_duration_since(*at)
                .is_some_and(|age| age < Duration::from_secs(86400))
        });
    }
    fn add(&mut self, now: Instant, settings: String, path: String, row: Encoder) {
        self.prune(now);
        if self.settings != settings || self.path != path {
            self.rows.clear();
        }
        self.settings = settings;
        self.path = path;
        self.rows.insert(0, (now, row));
        self.rows.truncate(MODES);
    }
    fn read(&mut self, now: Instant, settings: &str) -> Facts {
        self.prune(now);
        let same = self.settings == settings;
        let mut encoders: Vec<Encoder> = Vec::new();
        if same {
            for (_, e) in &self.rows {
                if let Some(old) = encoders.iter_mut().find(|old| {
                    (old.codec, old.width, old.height, old.fps)
                        == (e.codec, e.width, e.height, e.fps)
                }) {
                    old.max_kbps = old.max_kbps.max(e.max_kbps);
                    old.encode_p95_us = old.encode_p95_us.max(e.encode_p95_us);
                } else {
                    encoders.push(e.clone());
                }
            }
        }
        Facts {
            fingerprint: digest(&[settings, if same { &self.path } else { "" }]),
            encoders,
        }
    }
}

pub(crate) fn ended(h: &Shared, s: &Session, gpu: &Gpu, capture: &str, c: &Config) {
    if capture.is_empty() || s.config.ten_bit() || s.config.yuv444 || s.config.chroma_packing != 0 {
        return;
    }
    let codec = match s.config.codec {
        0 => Codec::H264,
        1 => Codec::Hevc,
        2 => Codec::Av1,
        _ => return,
    };
    let now = Instant::now();
    let Ok(performance) = s.stats.performance.lock() else {
        return;
    };
    let window = performance.window(now);
    drop(performance);
    let snapshot = window.snapshot();
    let encode_p95_us =
        (snapshot["encode_p95_ms"].as_f64().unwrap_or_default() * 1000.).round() as u32;
    let max_kbps = (snapshot["bitrate_mbps"].as_f64().unwrap_or_default() * 1000.) as u32;
    let mode = s.stream_mode();
    let fps = mode.fps_millihz.saturating_add(500) / 1000;
    if snapshot["sample_frames"].as_u64().unwrap_or_default() < 20
        || encode_p95_us == 0
        || max_kbps == 0
        || fps == 0
        || snapshot["fps"].as_f64().unwrap_or_default() < f64::from(fps) * 0.95
    {
        return;
    }
    let Ok(backend) = s.encoder.read() else {
        return;
    };
    if backend.is_empty() || (gpu.driver.is_empty() && *backend != "software") {
        return;
    }
    let path = digest(&[&gpu.card, &gpu.driver, capture, &backend]);
    if let Ok(mut recent) = h.measured.lock() {
        recent.add(
            now,
            settings(c),
            path,
            Encoder {
                codec,
                width: mode.width,
                height: mode.height,
                fps,
                encode_p95_us,
                max_kbps,
            },
        );
    }
}

impl super::Host {
    pub fn pc_facts(self: &Shared, client: &Client) -> anyhow::Result<Facts> {
        let c = crate::stream::device_config(self, client)?;
        Ok(self
            .measured
            .lock()
            .unwrap()
            .read(Instant::now(), &settings(&c)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(rate: u32) -> Encoder {
        Encoder {
            codec: Codec::Hevc,
            width: 1920,
            height: 1080,
            fps: 60,
            encode_p95_us: 2100,
            max_kbps: rate,
        }
    }
    #[test]
    fn measurement_bounds_expiry_and_clock_reversal() {
        let mut store = Recent::default();
        let now = Instant::now();
        for n in 1..=64 {
            store.add(now, "a".into(), "b".into(), row(n));
        }
        assert_eq!(store.rows.len(), MODES);
        assert_eq!(store.read(now, "a").encoders, vec![row(64)]);
        assert!(
            store
                .read(now + Duration::from_secs(86400), "a")
                .encoders
                .is_empty()
        );
        store.add(
            now + Duration::from_secs(1),
            "a".into(),
            "b".into(),
            row(42),
        );
        assert!(store.read(now, "a").encoders.is_empty());
    }
    #[test]
    fn measurement_invalidates_changed_paths_and_never_exposes_names() {
        let mut store = Recent::default();
        let now = Instant::now();
        store.add(now, "private".into(), "game".into(), row(50));
        let old = store.read(now, "private");
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("private") && !text.contains("game"));
        assert!(store.read(now, "different").encoders.is_empty());
        store.add(now, "private".into(), "new driver".into(), row(40));
        let new = store.read(now, "private");
        assert_ne!(old.fingerprint, new.fingerprint);
        assert_eq!(new.encoders, vec![row(40)]);
    }
}
