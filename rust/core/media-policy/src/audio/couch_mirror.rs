//! Non-blocking 48 kHz stereo feed for the host speakers while the client streams.
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Interleaved stereo 48 kHz ring capacity (4096 stereo frames = ~85 ms).
const RING_SAMPLES: usize = 8192;
const RING_MASK: usize = RING_SAMPLES - 1;

/// Lock-free single-producer / single-consumer stereo 48 kHz ring buffer feeding the couch
/// mirror render thread. Overruns drop oldest audio rather than ever blocking the audio thread.
pub struct CouchMirrorRing {
    samples: Box<[AtomicU32; RING_SAMPLES]>,
    /// Advanced with a release fence BEFORE writing `samples` so the consumer
    /// can detect a concurrent producer lap mid-copy even before `write_pos` advances.
    write_started: AtomicU64,
    write_pos: AtomicU64,
    read_pos: AtomicU64,
}

impl Default for CouchMirrorRing {
    fn default() -> Self {
        Self::new()
    }
}

impl CouchMirrorRing {
    pub fn new() -> Self {
        Self {
            samples: Box::new([const { AtomicU32::new(0) }; RING_SAMPLES]),
            write_started: AtomicU64::new(0),
            write_pos: AtomicU64::new(0),
            read_pos: AtomicU64::new(0),
        }
    }

    /// Push interleaved PCM samples (1, 2, or multichannel) downmixed to stereo without locking
    /// or allocating.
    pub fn push_interleaved(&self, pcm: &[f32], channels: usize) {
        if channels == 0 || pcm.len() < channels {
            return;
        }
        let frames = pcm.len() / channels;
        // Single-writer ring (matching `PartyVoiceSlot`): producer owns `write_pos` exclusively
        // and never touches `read_pos`; the consumer snaps `read_pos` forward on overflow.
        let mut w = self.write_pos.load(Ordering::Relaxed);
        let next_w = w.wrapping_add((frames * 2) as u64);
        self.write_started.store(next_w, Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::Release);
        let mut push = |sample: f32| {
            let clean = if sample.is_finite() {
                sample.clamp(-1., 1.)
            } else {
                0.
            };
            self.samples[w as usize & RING_MASK].store(clean.to_bits(), Ordering::Relaxed);
            w = w.wrapping_add(1);
        };
        match channels {
            1 => {
                for &sample in pcm {
                    push(sample);
                    push(sample);
                }
            }
            2 => pcm[..frames * 2].iter().copied().for_each(push),
            _ => {
                for frame in pcm.chunks_exact(channels) {
                    // Center feeds both speakers. Skip LFE and fold in each surround pair.
                    let center = frame[2] * std::f32::consts::FRAC_1_SQRT_2;
                    let mut left = frame[0] + center;
                    let mut right = frame[1] + center;
                    if channels >= 6 {
                        left += frame[4] * 0.5;
                        right += frame[5] * 0.5;
                    }
                    if channels >= 8 {
                        left += frame[6] * 0.5;
                        right += frame[7] * 0.5;
                    }
                    push(left);
                    push(right);
                }
            }
        }
        self.write_pos.store(w, Ordering::Release);
    }

    /// Pop up to `out.len()` interleaved stereo samples (rounded down to whole stereo frames).
    /// Returns the number of stereo frames popped.
    pub fn pop_stereo_frames(&self, out: &mut [f32]) -> usize {
        let max_frames = out.len() / 2;
        if max_frames == 0 {
            return 0;
        }
        let w = self.write_pos.load(Ordering::Acquire);
        let mut r = self.read_pos.load(Ordering::Relaxed);
        let mut avail_samples = w.wrapping_sub(r);
        if avail_samples > RING_SAMPLES as u64 {
            // Producer wrapped past us; snap consumer-owned `read_pos` to a stereo-aligned
            // half-ring window so the producer keeps half a ring of headroom while we copy.
            r = w.wrapping_sub((RING_SAMPLES / 2) as u64) & !1;
            avail_samples = w.wrapping_sub(r);
        }
        let avail_frames = ((avail_samples / 2) as usize).min(RING_SAMPLES / 2);
        let take_frames = avail_frames.min(max_frames);
        let start_r = r;
        for slot in out.iter_mut().take(take_frames * 2) {
            let bits = self.samples[(r as usize) & RING_MASK].load(Ordering::Relaxed);
            *slot = f32::from_bits(bits);
            r = r.wrapping_add(1);
        }
        // Re-check `write_started` after copying with an Acquire fence matching
        // the producer's Release fence before writing `samples`: if the producer
        // started overwriting `start_r` mid-copy, discard the potentially torn
        // L/R frames and snap forward with half-ring headroom.
        std::sync::atomic::fence(Ordering::Acquire);
        let w_started = self.write_started.load(Ordering::Relaxed);
        if w_started.wrapping_sub(start_r) > RING_SAMPLES as u64 {
            let w_after = self.write_pos.load(Ordering::Acquire);
            let snapped = w_after.wrapping_sub((RING_SAMPLES / 2) as u64) & !1;
            self.read_pos.store(snapped, Ordering::Release);
            return 0;
        }
        self.read_pos.store(r, Ordering::Release);
        take_frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_frames_reach_the_speakers() {
        let ring = CouchMirrorRing::new();
        ring.push_interleaved(&[1.], 0);
        ring.push_interleaved(&[-2., f32::NAN], 1);
        ring.push_interleaved(&[2., 0.5, 0.25], 2);
        ring.push_interleaved(&[0., 0., 0., 1., 0.5, -0.5, 0.25, -0.25], 8);
        let mut out = [9.; 9];
        assert_eq!(ring.pop_stereo_frames(&mut out), 4);
        assert_eq!(out, [-1., -1., 0., 0., 1., 0.5, 0.375, -0.375, 9.]);
    }

    #[test]
    fn ring_pushes_and_pops_stereo_and_drops_oldest_on_overrun() {
        let ring = CouchMirrorRing::new();
        let input: Vec<f32> = (0..480).map(|i| (i as f32) / 480.0 - 0.5).collect();
        ring.push_interleaved(&input, 2);
        let mut out = vec![0.0f32; 480];
        let popped = ring.pop_stereo_frames(&mut out);
        assert_eq!(popped, 240);
        assert_eq!(out, input);

        // Overrun: push more than capacity without popping; producer never blocks.
        let big = vec![0.25f32; RING_SAMPLES * 2];
        ring.push_interleaved(&big, 2);
        let mut drained = vec![0.0f32; RING_SAMPLES];
        let frames = ring.pop_stereo_frames(&mut drained);
        // Snaps to half-ring stereo-aligned headroom (RING_SAMPLES / 4 stereo frames).
        assert_eq!(frames, RING_SAMPLES / 4);
        assert!(
            drained[..frames * 2]
                .iter()
                .all(|&s| (s - 0.25).abs() < 1e-6)
        );
    }

    #[test]
    fn ring_overrun_preserves_stereo_alignment_and_half_ring_headroom() {
        let ring = CouchMirrorRing::new();
        // Push 1.5x ring capacity with distinct L (+0.5) and R (-0.5) channels so
        // any stereo misalignment would swap L/R polarity.
        let total_frames = (RING_SAMPLES / 2) + (RING_SAMPLES / 4);
        let mut stereo = Vec::with_capacity(total_frames * 2);
        for _ in 0..total_frames {
            stereo.push(0.5);
            stereo.push(-0.5);
        }
        ring.push_interleaved(&stereo, 2);
        let mut out = vec![0.0f32; RING_SAMPLES];
        let popped = ring.pop_stereo_frames(&mut out);
        assert_eq!(popped, RING_SAMPLES / 4);
        assert_eq!(ring.read_pos.load(Ordering::Acquire) & 1, 0);
        for frame in out[..popped * 2].as_chunks::<2>().0 {
            assert_eq!(*frame, [0.5, -0.5]);
        }
    }

    #[test]
    fn ring_downmixes_multichannel_and_sanitizes_nan() {
        let ring = CouchMirrorRing::new();
        let surround = [0.2, -0.2, 0.4, 0.0, 0.1, -0.1];
        ring.push_interleaved(&surround, 6);
        let mut out = [0.0f32; 2];
        assert_eq!(ring.pop_stereo_frames(&mut out), 1);
        assert!((out[0] - (0.2 + 0.4 * 0.707_106_77 + 0.05)).abs() < 1e-5);
        assert!((out[1] - (-0.2 + 0.4 * 0.707_106_77 - 0.05)).abs() < 1e-5);

        ring.push_interleaved(&[f32::NAN, f32::INFINITY], 2);
        assert_eq!(ring.pop_stereo_frames(&mut out), 1);
        assert_eq!(out, [0.0, 0.0]);
    }
}
