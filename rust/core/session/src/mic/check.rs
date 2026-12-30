//! Local microphone check. A short swept tone has a distinct correlation peak
//! even after gain, sample rate conversion and an unknown amount of silence.
use super::RATE;

pub const FRAMES: usize = RATE / 40;

pub fn stimulus() -> Vec<f32> {
    (0..FRAMES)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let edge = (i.min(FRAMES - 1 - i) as f32 / 96.).min(1.);
            0.125 * edge * (std::f32::consts::TAU * t * (550. + 55_000. * t)).sin()
        })
        .collect()
}

#[derive(Debug, PartialEq)]
pub struct Signal {
    pub offset: usize,
    pub peak_db: f32,
    pub clipped: bool,
}

pub fn detect(samples: &[f32]) -> Option<Signal> {
    let reference = stimulus();
    let power = |s: &[f32]| s.iter().map(|x| x * x).sum::<f32>();
    let norm = power(&reference);
    let mut best = 0.65;
    let mut found = None;
    for (offset, window) in samples.windows(FRAMES).enumerate() {
        let energy = power(window);
        if energy < 1e-8 * FRAMES as f32 {
            continue;
        }
        let dot = reference
            .iter()
            .zip(window)
            .map(|(a, b)| a * b)
            .sum::<f32>();
        let score = dot.abs() / (norm * energy).sqrt();
        if score > best {
            best = score;
            let peak = window.iter().map(|x| x.abs()).fold(0., f32::max);
            found = Some(Signal {
                offset,
                peak_db: peak.log10() * 20.,
                clipped: peak >= 0.999,
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_quiet_inverted_signal_ignores_unrelated_peak() {
        let mut data = vec![0.; 757];
        data[4] = 1.;
        data.extend(stimulus().iter().map(|s| -s * 0.2));
        let result = detect(&data).unwrap();
        assert_eq!(result.offset, 757);
        assert!((result.peak_db + 32.).abs() < 0.1);
        assert!(!result.clipped);
    }
    #[test]
    fn full_scale_is_reported() {
        let data: Vec<_> = stimulus()
            .iter()
            .map(|x| (x * 14.).clamp(-1., 1.))
            .collect();
        assert!(detect(&data).unwrap().clipped);
    }
    #[test]
    fn rejects_silence_truncation_and_unrelated_sound() {
        assert_eq!(detect(&[0.; FRAMES]), None);
        assert_eq!(detect(&stimulus()[..FRAMES / 2]), None);
        let tone: Vec<_> = (0..FRAMES * 2).map(|i| (i as f32 * 0.12).sin()).collect();
        assert_eq!(detect(&tone), None);
    }
}
