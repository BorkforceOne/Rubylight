use super::*;

#[test]
#[ignore = "needs the default playback device; proves the fix only while nothing plays"]
fn an_endpoint_capture_keeps_delivering_through_silence() {
    // SAFETY: no pointers; the thread keeps COM for the test.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    // The host's 1 ms timer resolution, so 5 ms waits are not 15.6 ms ones.
    // SAFETY: no pointers.
    unsafe { windows::Win32::Media::timeBeginPeriod(1) };
    let mut capture = Loopback::new(2).unwrap();
    let start = std::time::Instant::now();
    let (mut first, mut last, mut worst, mut packets) = (None, start, std::time::Duration::ZERO, 0);
    while start.elapsed() < std::time::Duration::from_secs(2) {
        capture.wait(std::time::Duration::from_millis(5));
        while capture.read(240).unwrap().is_some() {
            let now = std::time::Instant::now();
            // The endpoint takes a moment to start delivering.
            if first.is_some_and(|at| now - at > std::time::Duration::from_millis(200)) {
                worst = worst.max(now - last);
            }
            first.get_or_insert(now);
            last = now;
            packets += 1;
        }
    }
    // An idle endpoint without the keep-alive delivers nothing at all. With it, the audio
    // keeps time, and no wait comes near the 50 ms after which the host sends its own
    // silence (deliveries bunch up to about 40 ms on a busy PC, as they do with sound).
    eprintln!("{packets} packets, worst gap {worst:?}");
    assert!(packets >= 360, "{packets} packets of 5 ms in 2 s");
    assert!(
        worst < std::time::Duration::from_millis(50),
        "a {worst:?} gap between deliveries"
    );
}

fn capture_samples_with_output_rate(
    rate: u32,
    output_rate: u32,
    matrix: Vec<Vec<f32>>,
) -> CaptureSamples {
    let input_channels = matrix[0].len();
    let channels = matrix.len();
    CaptureSamples {
        channels: input_channels,
        bits: 32,
        float: true,
        resampler: butterpollo_media_policy::audio::Resampler::with_output_rate(
            rate,
            output_rate,
            channels,
        )
        .unwrap(),
        output_rate,
        mix: SpeakerMix::new(matrix, rate),
        input: vec![0.; input_channels],
        output: vec![0.; channels],
        trimmed: 0,
    }
}

fn capture_samples_with(rate: u32, matrix: Vec<Vec<f32>>) -> CaptureSamples {
    capture_samples_with_output_rate(rate, 48_000, matrix)
}

fn capture_samples(rate: u32) -> CaptureSamples {
    capture_samples_with(
        rate,
        butterpollo_media_policy::audio::mix_matrix(2, 3, 2).unwrap(),
    )
}

fn captured(samples: &mut CaptureSamples, values: &[f32], flags: u32) {
    assert_eq!((samples.bits, samples.float), (32, true));
    assert!(values.len().is_multiple_of(samples.channels));
    let frames = values.len() / samples.channels;
    // SAFETY: values contains complete float frames and outlives the call.
    unsafe { samples.push_packet(values.as_ptr().cast(), frames, flags) };
}

/// What the capture path queued before the identity shortcut: the conversion
/// clamps, the matrix mixes, and the queue clamps again. `silent` frames of
/// zero follow the raw ones.
fn mixed_queue(raw: &[f32], matrix: &[Vec<f32>], silent: usize) -> Vec<f32> {
    let clamp = |v: f32| if v.is_finite() { v.clamp(-1., 1.) } else { 0. };
    let mut queued = Vec::new();
    for frame in raw.chunks(2) {
        let input: Vec<f32> = frame.iter().copied().map(clamp).collect();
        for row in matrix {
            let mixed: f32 = input.iter().zip(row).map(|(v, gain)| v * gain).sum();
            queued.push(clamp(mixed));
        }
    }
    queued.extend(std::iter::repeat_n(0., silent * matrix.len()));
    queued
}

#[test]
fn an_identity_capture_queues_what_a_mixing_one_queues() {
    // Samples beyond full scale, non-finite ones and a silent packet: the
    // identity path's single clamp must land every sample where the mix
    // path's two clamps did.
    let raw = [
        0.25,
        -0.75,
        1.5,
        -1.5,
        f32::INFINITY,
        f32::NAN,
        -0.0,
        1.0,
        1.0,
        -1.0,
    ];
    let identity = butterpollo_media_policy::audio::mix_matrix(2, 3, 2).unwrap();
    let mixing = butterpollo_media_policy::audio::mix_matrix(2, 3, 6).unwrap();
    let weighted = vec![vec![0.25, 0.75], vec![-0.5, 0.125]];
    for (name, matrix) in [
        ("identity", identity),
        ("mixing", mixing),
        ("weighted", weighted),
    ] {
        let mut samples = capture_samples_with(48_000, matrix.clone());
        // SAFETY: raw contains complete float stereo frames and outlives the call.
        unsafe { samples.push_packet(raw.as_ptr().cast(), raw.len() / 2, 0) };
        // SAFETY: Silent packets do not read the null data pointer.
        unsafe { samples.push_packet(std::ptr::null(), 3, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) };
        let want = mixed_queue(&raw, &matrix, 3);
        assert_eq!(samples.read(8).unwrap(), want, "{name} matrix");
    }
}

#[test]
fn a_10_ms_endpoint_period_gives_two_5_ms_packets_per_wake_and_carries_nothing_over() {
    // The Steam Streaming Speakers cadence: 480 frames every 10 ms. Each wake reads both
    // packets at once, and nothing waits behind them for the next wake.
    let mut samples = capture_samples(48_000);
    for wake in 0..100 {
        captured(&mut samples, &vec![0.25; 480 * 2], 0);
        assert!(samples.read(240).is_some(), "wake {wake}, first packet");
        assert!(samples.read(240).is_some(), "wake {wake}, second packet");
        assert!(samples.read(240).is_none(), "wake {wake}, nothing more");
        assert_eq!(samples.queued(48_000), 0, "wake {wake} carried audio over");
    }
    assert_eq!(samples.take_trimmed(48_000), 0);
}

#[test]
fn stream_capture_follows_the_device_clock_across_bursts_and_skew() {
    // With 480-frame bursts, the 20th 50-frame read leaves 440 frames.
    // That is the rest of the burst, even on a perfectly steady clock.
    for (rate, period) in [
        (48_000, 128),
        (48_000, 240),
        (44_100, 441),
        (48_000, 448),
        (48_000, 480),
        (96_000, 480),
    ] {
        for (channels, packet) in [(8, 50), (2, 240)] {
            let matrix =
                butterpollo_media_policy::audio::mix_matrix(channels, 0, channels).unwrap();
            // Device skew of -100, 0 and +100 ppm.
            for scale in [9_999, 10_000, 10_001] {
                let mut samples = capture_samples_with_output_rate(rate, rate, matrix.clone());
                let supplied = |tick: usize| tick * period * scale / 10_000;
                let input: Vec<_> = (0..supplied(100) * channels)
                    .map(|i| (i % 1021) as f32 / 512. - 1.)
                    .collect();
                let mut out = Vec::new();
                let mut sent = 0;
                for tick in 1usize..=100 {
                    let chunk = &input[supplied(tick - 1) * channels..supplied(tick) * channels];
                    captured(&mut samples, chunk, 0);
                    if tick.is_multiple_of(7) {
                        // A late wake drains two periods together next time.
                        continue;
                    }
                    while samples.read_into(packet, &mut out) {
                        assert!(
                            out == input[sent * channels..(sent + packet) * channels],
                            "{rate} Hz, {period} frames, {packet} per read, {scale}/10000 at {sent}"
                        );
                        sent += packet;
                    }
                    assert_eq!(samples.resampler.queued(), supplied(tick) % packet);
                    assert_eq!(sent + samples.resampler.queued(), supplied(tick));
                }
                assert_eq!(samples.trimmed, 0);
                assert_eq!(samples.resampler.drift_ppm(), 0.);
            }
        }
    }
}

#[test]
fn capture_discontinuity_preserves_valid_packets_from_the_same_drain() {
    let discontinuity = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;
    for packet_ms in [5, 10, 20] {
        let mut samples = capture_samples(48_000);
        // Windows delivers two 10 ms packets in one drain. The flag on
        // the later packet must not erase any of the earlier packet.
        let first = vec![0.25; 480 * 2];
        let second = vec![-0.25; 480 * 2];
        captured(&mut samples, &first, 0);
        captured(&mut samples, &second, discontinuity);
        let mut output = Vec::new();
        while let Some(packet) = samples.read(packet_ms * 48) {
            output.extend(packet);
        }
        assert_eq!(output, [first, second].concat(), "{packet_ms} ms packets");
    }
}

#[test]
fn capture_discontinuity_preserves_a_partial_packet_across_reads() {
    let mut samples = capture_samples(48_000);
    let first = vec![0.25; 480 * 2];
    captured(&mut samples, &first, 0);
    assert!(samples.read(960).is_none());
    // A silent discontinuity also carries valid frames, without a data
    // pointer; the preceding half packet must still be delivered.
    // SAFETY: Silent packets do not read the null data pointer.
    unsafe {
        samples.push_packet(
            std::ptr::null(),
            480,
            (AUDCLNT_BUFFERFLAGS_SILENT.0 | AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0) as u32,
        );
    }
    assert_eq!(
        samples.read(960).unwrap(),
        [first, vec![0.; 480 * 2]].concat()
    );
    assert!(samples.read(960).is_none());
}

#[test]
fn capture_discontinuity_keeps_fractional_resampling_position() {
    let mut samples = capture_samples(44_100);
    // Feed >= 225 input frames per chunk so the 8-tap polyphase sinc resampler (half=4)
    // has full lookahead for all 240 output frames before the discontinuity packet arrives.
    let ramp = |start| {
        (start..start + 225)
            .flat_map(|frame| [frame as f32 / 1000., -(frame as f32) / 1000.])
            .collect::<Vec<_>>()
    };
    captured(&mut samples, &ramp(0), 0);
    let mut output = samples.read(240).unwrap();
    captured(
        &mut samples,
        &ramp(225),
        AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32,
    );
    output.extend(samples.read(240).unwrap());
    for (frame, stereo) in output.as_chunks::<2>().0.iter().enumerate() {
        let expected = frame as f32 * 44_100. / 48_000. / 1000.;
        assert!((stereo[0] - expected).abs() < 1e-4, "frame {frame}");
        assert!((stereo[1] + expected).abs() < 1e-4, "frame {frame}");
    }
}

/// What a late audio thread leaves: `queued_ms` of audio waiting when it wakes, all read in
/// one pass. Returns the packets read and the samples discarded, both at 48 kHz.
fn late_wake(rate: u32, queued_ms: usize, packet_ms: usize) -> (usize, u64) {
    let mut samples = capture_samples(rate);
    let frames = rate as usize * queued_ms / 1000;
    let input = vec![0.1; frames * 2];
    // Windows hands over its 10 ms chunks as they come; the thread has not read any yet.
    for chunk in input.chunks(rate as usize / 100 * 2) {
        captured(&mut samples, chunk, 0);
    }
    let mut packets = 0;
    while samples.read(packet_ms * 48).is_some() {
        packets += 1;
    }
    (packets, samples.take_trimmed(rate))
}

#[test]
fn a_late_wake_reports_the_backlog_it_trims_so_the_stream_keeps_its_time() {
    for rate in [48_000, 44_100] {
        for (queued_ms, packet_ms) in [(100, 5), (60, 5), (45, 10), (100, 20)] {
            let (packets, trimmed) = late_wake(rate, queued_ms, packet_ms);
            // Every millisecond woken up late is either a packet or counted as trimmed.
            // At 48 kHz that is exact. A fractional rate may leave up to two packets queued
            // unread (still in the stream, not lost).
            let accounted = packets * packet_ms * 48 + trimmed as usize;
            let queued = queued_ms * 48;
            let unread = if rate == 48_000 {
                0
            } else {
                2 * packet_ms * 48
            };
            assert!(
                accounted <= queued && queued - accounted <= unread,
                "{rate} Hz, {queued_ms} ms, {packet_ms} ms packets: {packets} packets, {trimmed} trimmed"
            );
            assert!(trimmed > 0, "{rate} Hz, {queued_ms} ms");
        }
    }
}

#[test]
fn a_wake_within_the_limit_trims_nothing() {
    for (queued_ms, packet_ms) in [(25, 5), (30, 5), (30, 10), (60, 20)] {
        let (packets, trimmed) = late_wake(48_000, queued_ms, packet_ms);
        assert_eq!(trimmed, 0, "{queued_ms} ms, {packet_ms} ms packets");
        assert_eq!(packets, queued_ms / packet_ms);
    }
}

#[test]
fn the_hundred_millisecond_cap_is_reported_as_trimmed_too() {
    let mut samples = capture_samples(48_000);
    // 150 ms pushed before any read: the cap keeps the newest 100 ms.
    for _ in 0..15 {
        captured(&mut samples, &vec![0.1; 480 * 2], 0);
    }
    assert_eq!(samples.take_trimmed(48_000), 50 * 48);
    // Taken once: a second call has nothing new.
    assert_eq!(samples.take_trimmed(48_000), 0);
}

#[test]
fn capture_discontinuities_keep_the_combined_backlog_bounded() {
    for packet_ms in [5, 10, 20] {
        let limit_ms = (packet_ms * 3).max(30);
        for captured_ms in [limit_ms, limit_ms + 10] {
            let mut samples = capture_samples(48_000);
            let input = (0..captured_ms * 48)
                .flat_map(|frame| [frame as f32 / 10_000.; 2])
                .collect::<Vec<_>>();
            for packet in input.as_chunks::<960>().0 {
                captured(
                    &mut samples,
                    packet,
                    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32,
                );
            }
            let mut output = Vec::new();
            while let Some(packet) = samples.read(packet_ms * 48) {
                output.extend(packet);
            }
            let kept_ms = if captured_ms > limit_ms {
                packet_ms * 2
            } else {
                captured_ms
            };
            let expected = &input[input.len() - kept_ms * 48 * 2..];
            assert_eq!(output.len(), expected.len());
            if captured_ms > limit_ms {
                // `Resampler::bound` applies a 2 ms (96-frame) crossfade from the last
                // discarded frame so trims do not dip to silence or click.
                let fade = 48_000 / 500;
                let last_discarded = input[input.len() - kept_ms * 48 * 2 - 2];
                assert_eq!(output[0], last_discarded);
                assert_eq!(
                    output[fade * 2..],
                    expected[fade * 2..],
                    "{packet_ms} ms packets, {captured_ms} ms captured"
                );
            } else {
                assert_eq!(
                    output, expected,
                    "{packet_ms} ms packets, {captured_ms} ms captured"
                );
            }
        }
    }
}

#[test]
fn position_tracker_ignores_startup_priming_jumps_and_counts_mid_stream_drops() {
    let base = std::time::Instant::now();
    let at = |ms| base + std::time::Duration::from_millis(ms);
    let discontinuity = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;
    let mut tracker = PositionTracker::new(base);

    // First packet at startup (with DATA_DISCONTINUITY): establishes baseline, 0 skipped.
    tracker.record(100, 480, discontinuity, || at(10));
    assert_eq!(
        tracker.take_delivered(48_000),
        Some(std::time::Duration::ZERO)
    );

    // Startup priming jump of 384 frames (8 ms) within the 100 ms startup grace window:
    // ignored so WASAPI startup priming does not report Windows-dropped audio.
    tracker.record(100 + 480 + 384, 480, discontinuity, || at(22));
    assert_eq!(
        tracker.take_delivered(48_000),
        Some(std::time::Duration::ZERO)
    );

    // Contiguous packet after priming: 0 skipped.
    tracker.record(100 + 480 + 384 + 480, 480, 0, || at(32));
    assert_eq!(
        tracker.take_delivered(48_000),
        Some(std::time::Duration::ZERO)
    );

    // Split packet at the same position continues smoothly without false skip.
    let split_pos = 100 + 480 + 384 + 480 + 480;
    tracker.record(split_pos, 240, 0, || at(150));
    tracker.record(split_pos, 240, 0, || at(150));
    assert_eq!(
        tracker.take_delivered(48_000),
        Some(std::time::Duration::ZERO)
    );

    // Real mid-stream drop of 960 frames (20 ms) after the startup grace window:
    // fully detected and reported.
    tracker.record(split_pos + 480 + 960, 480, discontinuity, || at(200));
    assert_eq!(
        tracker.take_delivered(48_000),
        Some(std::time::Duration::from_millis(20))
    );

    // No packet arrived -> None.
    assert_eq!(tracker.take_delivered(48_000), None);
}

#[test]
fn work_playback_preserves_a_short_stall_and_bounds_a_long_one_to_one_batch() {
    for (queued, kept) in [(7, 7), (8, 8), (12, 6)] {
        let mut samples = capture_samples(48_000);
        for _ in 0..queued {
            captured(&mut samples, &[0.25; 480], 0);
        }
        let mut block = Vec::new();
        let mut total_trimmed = 0usize;
        for _ in 0..kept {
            let result = samples.read_playback(240, &mut block);
            assert!(result.read.is_some());
            assert_eq!(block.len(), 480);
            total_trimmed += result.trimmed_frames;
        }
        assert!(samples.read_playback(240, &mut block).read.is_none());
        assert_eq!(total_trimmed as u64, (queued - kept) * 240);
        assert_eq!(samples.trimmed, (queued - kept) * 240);
    }
}

#[test]
fn capture_samples_bounds_post_stall_backlog_using_output_rate() {
    for (rate, packet_frames) in [(96_000, 480), (176_400, 882), (44_100, 221)] {
        let matrix = butterpollo_media_policy::audio::mix_matrix(2, 3, 2).unwrap();
        let mut samples = capture_samples_with_output_rate(rate, rate, matrix);
        // Push 50 ms of 5 ms packets (> 30 ms limit) to simulate a stall.
        let chunk = vec![0.1f32; packet_frames * 2];
        for _ in 0..10 {
            captured(&mut samples, &chunk, 0);
        }
        let mut packets = 0usize;
        while samples.read(packet_frames).is_some() {
            packets += 1;
        }
        assert_eq!(
            packets, 2,
            "{rate} Hz 5 ms packets must trim post-stall backlog down to 2 packets (10 ms), not inflate or under-trim"
        );
        assert!(samples.trimmed > 0);
    }
}

#[test]
fn timed_work_playback_enables_pi_drift_and_preserves_timestamps_across_many_reads() {
    use butterpollo_media_policy::workstation::playback::CaptureTimes;
    use std::time::{Duration, Instant};

    let mut samples = capture_samples(48_000);
    samples.resampler.preallocate_drift_table();
    let mut times = CaptureTimes::default();
    let origin = Instant::now();
    let block = [0.25f32; 240 * 2];
    let mut out = Vec::new();
    let mut pushed_frames = 0u64;
    let mut cursor_frames = 0u64;
    let mut prev = None;

    let push_block = |samples: &mut CaptureSamples,
                      times: &mut CaptureTimes,
                      pushed: &mut u64,
                      cursor: &mut u64| {
        let before_trimmed = samples.trimmed;
        let at = origin + Duration::from_nanos(*pushed * 1_000_000_000 / 48_000);
        captured(samples, &block, 0);
        *cursor += samples.trimmed - before_trimmed;
        times.push(240, Some(at), samples.resampler.queued());
        *pushed += 240;
    };

    let mut read_checked = |samples: &mut CaptureSamples,
                            times: &mut CaptureTimes,
                            cursor: &mut u64,
                            prev: &mut Option<Instant>| {
        let result = samples.read_playback(240, &mut out);
        let tracked = result.read.expect("timed Work read must succeed");
        assert_eq!(out.len(), 240 * 2);
        let remaining = samples.resampler.queued();
        let stamp = times
            .read_resampled(result.trimmed_frames, result.read, remaining)
            .expect("timed Work read must never clear timestamps under PI drift");
        *cursor += result.trimmed_frames as u64;
        let total_thirds = *cursor * 62_500;
        let expected_ns = total_thirds / 3
            + (((total_thirds % 3) as f64 + tracked.start_phase * 62_500.0) / 3.0).floor() as u64;
        assert_eq!(
            stamp,
            origin + Duration::from_nanos(expected_ns),
            "timed Work timestamp drifted from exact resampled input position"
        );
        if let Some(prior) = *prev {
            assert!(
                stamp > prior,
                "timed Work timestamps must advance monotonically"
            );
        }
        *prev = Some(stamp);
        *cursor += tracked.consumed_frames as u64;
        (result.trimmed_frames, tracked.consumed_frames)
    };

    // Seed 45 ms (2160 frames > 30 ms target, < 50 ms bound) so PI drift engages positive trim.
    for _ in 0..9 {
        push_block(
            &mut samples,
            &mut times,
            &mut pushed_frames,
            &mut cursor_frames,
        );
    }
    assert_eq!(samples.resampler.queued(), 2160);

    let mut saw_positive_drift = false;
    let mut saw_241 = false;
    for _ in 0..200 {
        let (trimmed, consumed) =
            read_checked(&mut samples, &mut times, &mut cursor_frames, &mut prev);
        assert_eq!(trimmed, 0);
        saw_positive_drift |= samples.resampler.drift_ppm() > 0.0;
        saw_241 |= consumed == 241;
        push_block(
            &mut samples,
            &mut times,
            &mut pushed_frames,
            &mut cursor_frames,
        );
    }
    assert!(saw_positive_drift, "expected PI drift to engage positively");
    assert!(
        saw_241,
        "expected positive PI drift to consume 241 input frames on at least one block"
    );

    // Trigger a backlog trim (> 50 ms) while PI drift and fractional phase are active.
    for _ in 0..12 {
        push_block(
            &mut samples,
            &mut times,
            &mut pushed_frames,
            &mut cursor_frames,
        );
    }
    let (trimmed, _) = read_checked(&mut samples, &mut times, &mut cursor_frames, &mut prev);
    assert!(trimmed > 0, "expected >50 ms burst to trigger backlog trim");

    // Drain below 30 ms target so PI drift steers negative and consumes 239-frame blocks.
    for _ in 0..3 {
        read_checked(&mut samples, &mut times, &mut cursor_frames, &mut prev);
    }
    let mut saw_negative_drift = false;
    let mut saw_239 = false;
    for _ in 0..160 {
        let (trimmed, consumed) =
            read_checked(&mut samples, &mut times, &mut cursor_frames, &mut prev);
        assert_eq!(trimmed, 0);
        saw_negative_drift |= samples.resampler.drift_ppm() < 0.0;
        saw_239 |= consumed == 239;
        push_block(
            &mut samples,
            &mut times,
            &mut pushed_frames,
            &mut cursor_frames,
        );
    }
    assert!(saw_negative_drift, "expected PI drift to steer negative");
    assert!(
        saw_239,
        "expected negative PI drift to consume 239 input frames on at least one block"
    );
    assert!(samples.take_trimmed(48_000) > 0);
}
