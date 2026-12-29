//! Captured samples on their way to the encoder.
use butterpollo_media_policy::audio::{Limiter, Resampler, SpeakerMix};

/// Largest standard PipeWire desktop graph quantum (85.3 ms at 48 kHz) exempted
/// from backlog trimming; larger bursts still trip the bound so stalls do not pile up.
const MAX_CYCLE_FRAMES: usize = 4096;

/// PCM queued across PipeWire buffers: the Windows host's own bounding and drift rules.
pub(super) struct CaptureSamples {
    pub(super) resampler: Resampler,
    pub(super) output_rate: u32,
    /// For what arrives. PipeWire adds up programs, and the channels an output lacks, without a
    /// limit: a game that plays 7.1 into a stereo output can come at three times full scale.
    pub(super) arriving: Limiter,
    pub(super) mix: SpeakerMix,
    pub(super) input: Vec<f32>,
    pub(super) output: Vec<f32>,
    /// Frames delivered by a single PipeWire graph callback (at 48 kHz input rate).
    pub(super) cycle_frames: usize,
    /// Frames, at the resampler's input rate, this host discarded from the queue since
    /// they were last taken: audio PipeWire delivered and nothing sent.
    pub(super) trimmed: u64,
}
impl CaptureSamples {
    /// The audio discarded since the last call, as 48 kHz samples of a device running at `rate`.
    pub(super) fn take_trimmed(&mut self, rate: u32) -> u64 {
        std::mem::take(&mut self.trimmed) * 48_000 / u64::from(rate)
    }
    /// The audio queued and not yet read, as 48 kHz samples of a device running at `rate`.
    pub(super) fn queued(&self, rate: u32) -> u64 {
        self.resampler.queued() as u64 * 48_000 / u64::from(rate)
    }
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn push_packet(&mut self, samples: &[f32]) {
        let cycle_frames = samples.len() / self.mix.inputs().max(1);
        self.push_packet_with_cycle(samples, cycle_frames);
    }
    pub(super) fn push_packet_with_cycle(&mut self, samples: &[f32], cycle_frames: usize) {
        if cycle_frames > 0 {
            self.cycle_frames = cycle_frames.min(MAX_CYCLE_FRAMES);
        }
        self.input.clear();
        self.input.extend_from_slice(samples);
        self.arriving.process(&mut self.input, self.mix.inputs());
        let mixed = self.mix.apply(&self.input, &mut self.output);
        self.trimmed += self.resampler.push_slice_clamped(mixed) as u64;
    }
    /// One packet of `frames` into `out` (emptied first), when that much is queued.
    ///
    /// The node that drives the packets is drained each time, so what is queued in between is only
    /// the rest of a graph cycle and says nothing about its clock. A node read at that one's pace
    /// (`paced`) may run apart from it, and its queue shows by how much.
    pub(super) fn read_into(&mut self, frames: usize, out: &mut Vec<f32>, paced: bool) -> bool {
        // Steady state queues up to one PipeWire graph cycle plus the sub-packet
        // residual from the previous drain; keep two full packets once a stall
        // leaves more than both 30 ms and one healthy graph cycle + residual.
        // Round up so non-integer-ms packet sizes (e.g. 44.1 kHz 5 ms = 221 frames
        // or 24-bit Hi-Res PCM) never trim below two full packets.
        let rate = u64::from(self.output_rate.max(1));
        const INPUT_RATE: u64 = 48_000;
        let packet_in = (frames as u64).saturating_mul(INPUT_RATE).div_ceil(rate);
        let healthy_ms = (self.cycle_frames as u64)
            .saturating_add(packet_in)
            .saturating_mul(1000)
            .div_ceil(INPUT_RATE);
        let limit_ms = (frames as u64)
            .saturating_mul(3000)
            .div_ceil(rate)
            .max(30)
            .max(healthy_ms) as u32;
        let target_ms = (frames as u64).saturating_mul(2000).div_ceil(rate).max(1) as u32;
        let trimmed_frames = self.resampler.bound(limit_ms, target_ms);
        if trimmed_frames > 0 {
            self.trimmed += trimmed_frames as u64;
            tracing::debug!("audio capture backlog dropped");
        }
        let read = self.resampler.read_into(frames, out);
        if read && paced {
            self.resampler.step_drift(target_ms);
        }
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use butterpollo_media_policy::audio::mix_matrix;

    fn capture(channels: usize) -> CaptureSamples {
        let matrix = mix_matrix(channels, 0, channels).unwrap();
        CaptureSamples {
            resampler: Resampler::with_output_rate(48_000, 48_000, channels).unwrap(),
            output_rate: 48_000,
            arriving: Limiter::new(48_000),
            mix: SpeakerMix::new(matrix, 48_000),
            input: Vec::new(),
            output: Vec::new(),
            cycle_frames: 0,
            trimmed: 0,
        }
    }

    #[test]
    fn stream_capture_follows_the_graph_clock_across_bursts_and_skew() {
        for quantum in [128, 256, 480, 1024, 2048] {
            for (channels, packet) in [(8, 50), (2, 240)] {
                // A clock 100 ppm slow, exact and 100 ppm fast.
                for scale in [9_999, 10_000, 10_001] {
                    let supplied = |cycle: usize| cycle * quantum * scale / 10_000;
                    let input: Vec<_> = (0..supplied(60) * channels)
                        .map(|i| (i % 1021) as f32 / 512. - 1.)
                        .collect();
                    let (mut samples, mut out, mut sent) = (capture(channels), Vec::new(), 0);
                    for cycle in 1usize..=60 {
                        samples.push_packet(
                            &input[supplied(cycle - 1) * channels..supplied(cycle) * channels],
                        );
                        while samples.read_into(packet, &mut out, false) {
                            assert!(out == input[sent * channels..(sent + packet) * channels]);
                            sent += packet;
                        }
                        assert_eq!(sent + samples.resampler.queued(), supplied(cycle));
                    }
                    assert_eq!((samples.trimmed, samples.resampler.drift_ppm()), (0, 0.));
                }
            }
        }
    }

    #[test]
    fn a_game_louder_than_full_scale_is_turned_down_instead_of_clipped() {
        let wave = |peak: f32| -> Vec<f32> {
            (0..4800)
                .flat_map(|at| {
                    let phase = std::f32::consts::TAU * 110. * at as f32 / 48_000.;
                    [phase.sin() * peak, phase.sin() * -peak]
                })
                .collect()
        };
        let through = |input: &[f32]| {
            let (mut samples, mut out, mut all) = (capture(2), Vec::new(), Vec::new());
            for packet in input.chunks(256 * 2) {
                samples.push_packet(packet);
                while samples.read_into(240, &mut out, false) {
                    all.extend_from_slice(&out);
                }
            }
            all
        };
        // What a 110 Hz tone at 0.9 in all eight channels of a game comes to in stereo.
        let input = wave(3.13);
        let heard = through(&input);
        assert_eq!(heard.len(), input.len());
        assert!(heard.iter().all(|v| v.abs() <= 1.));
        // From the first peak on, a quarter of a wave in, it is the same tone.
        for (heard, played) in heard.iter().zip(&input).skip(2 * 110) {
            assert!((heard - played / 3.13).abs() < 1e-3, "{heard} of {played}");
        }
        // Up to full scale every bit stays.
        let quiet = wave(1.);
        assert_eq!(
            through(&quiet)
                .iter()
                .map(|v| v.to_bits())
                .collect::<Vec<_>>(),
            quiet.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        );
        assert_eq!(through(&[f32::NAN; 480]), [0.; 480]);
    }

    #[test]
    fn a_node_read_at_another_ones_pace_is_steered_before_it_has_to_drop_sound() {
        let (mut samples, mut out) = (capture(2), Vec::new());
        // Always 20 ms ahead of the packets, where 10 ms are wanted.
        samples.push_packet(&[0.25; 960 * 2]);
        for _ in 0..200 {
            samples.push_packet(&[0.25; 240 * 2]);
            assert!(samples.read_into(240, &mut out, true));
        }
        assert!(samples.resampler.drift_ppm() > 0.);
        assert_eq!(samples.trimmed, 0);
    }

    #[test]
    fn large_pipewire_quantum_survives_healthy_cycles_but_trims_multi_cycle_stalls() {
        let (mut samples, mut out) = (capture(2), Vec::new());
        // Healthy 2048-frame (42.7 ms) PipeWire desktop cycles drained promptly in 5 ms (240-frame)
        // packets must never be trimmed even with residual frames left from the previous cycle.
        let cycle: Vec<f32> = (0..2048 * 2)
            .map(|i| ((i % 257) as f32 / 128.0) - 1.0)
            .collect();
        let mut drained_frames = 0usize;
        for _ in 0..8 {
            samples.push_packet_with_cycle(&cycle, 2048);
            while samples.read_into(240, &mut out, false) {
                drained_frames += 240;
            }
        }
        assert_eq!(samples.trimmed, 0);
        assert_eq!(drained_frames + samples.resampler.queued(), 8 * 2048);

        // A genuine stall that piles two 2048-frame callbacks into the inbox before a drain
        // still exceeds the single-cycle + residual bound and trims back to two packets.
        let stalled = vec![0.25f32; 4096 * 2];
        samples.push_packet_with_cycle(&stalled, 2048);
        assert!(samples.read_into(240, &mut out, false));
        assert!(samples.trimmed > 0);
        assert!(samples.resampler.queued() <= 480);
    }
}
