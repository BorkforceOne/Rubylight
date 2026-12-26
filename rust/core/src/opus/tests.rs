//! Round-trip channel layouts and microphone packet recovery.
use super::*;

#[cfg(target_os = "linux")]
#[test]
fn a_tone_survives_the_encoder() {
    let mut encoder = Opus::new(Path::new("/"), 2, false).unwrap();
    let mut decoder = OpusDecoder::new(Path::new("/")).unwrap();
    let mut heard = vec![];
    for packet in 0..40 {
        let samples: Vec<f32> = (0..240)
            .flat_map(|i| {
                let t = (packet * 240 + i) as f32 / 48_000.;
                [(t * 440. * std::f32::consts::TAU).sin() * 0.5; 2]
            })
            .collect();
        let bytes = encoder.encode_frame(&samples).unwrap();
        assert!(bytes.len() <= OPUS_PACKET_ROOM);
        decoder.decode(Some(bytes), false, &mut heard).unwrap();
    }
    assert_eq!(heard.len(), 40 * 240);
    let tail = &heard[4800..];
    let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
    assert!((0.3..0.4).contains(&rms), "{rms}");
}

#[test]
#[cfg_attr(windows, ignore = "requires the packaged libopus DLL")]
fn native_opus_round_trip_preserves_every_surround_channel_and_quality_layout() {
    type DecoderCreate =
        unsafe extern "C" fn(i32, i32, i32, i32, *const u8, *mut i32) -> *mut c_void;
    type Decode = unsafe extern "C" fn(*mut c_void, *const u8, i32, *mut f32, i32, i32) -> i32;
    struct Decoder {
        state: *mut c_void,
        destroy: Destroy,
        _library: libloading::Library,
    }
    impl Drop for Decoder {
        fn drop(&mut self) {
            // SAFETY: `self.state` came from opus_multistream_decoder_create and is destroyed
            // once, here.
            unsafe {
                (self.destroy)(self.state);
            }
        }
    }
    #[cfg(target_os = "linux")]
    let root = std::path::PathBuf::from("/");
    #[cfg(windows)]
    let root = std::path::PathBuf::from(
        std::env::var_os("BUTTERPOLLO_TEST_OPUS_ROOT").expect("set BUTTERPOLLO_TEST_OPUS_ROOT"),
    );
    // The subwoofer's channel carries a tone only it plays, the others distinct higher ones.
    fn frequency(channel: usize, channels: usize) -> f64 {
        if channels > 2 && channel == 3 {
            40.0
        } else {
            320.0 + 160.0 * channel as f64
        }
    }
    let mut reports = vec![];
    for (channels, quality, custom) in [
        (2, false, None),
        (2, true, None),
        (6, false, None),
        (6, true, None),
        (8, false, None),
        (8, true, None),
        (12, false, None),
        (12, true, None),
        (6, true, Some("642543210")),
    ] {
        for packet_ms in [5, 10, 20] {
            let layout =
                butterpollo_media_policy::audio::OpusLayout::select(channels, quality, custom)
                    .unwrap();
            let mut encoder = Opus::new_layout_duration(&root, &layout, packet_ms as u8).unwrap();
            // SAFETY: the symbol types match libopus, `layout.mapping` has `channels` entries,
            // and the library is kept in Decoder with its pointers.
            let (decoder, decode) = unsafe {
                let library = open_opus(&root).unwrap();
                let create = *library
                    .get::<DecoderCreate>(b"opus_multistream_decoder_create\0")
                    .unwrap();
                let destroy = *library
                    .get::<Destroy>(b"opus_multistream_decoder_destroy\0")
                    .unwrap();
                let decode = *library
                    .get::<Decode>(b"opus_multistream_decode_float\0")
                    .unwrap();
                let mut error = 0;
                let state = create(
                    48000,
                    channels as i32,
                    layout.streams,
                    layout.coupled,
                    layout.mapping.as_ptr(),
                    &mut error,
                );
                assert_eq!(error, 0);
                assert!(!state.is_null());
                (
                    Decoder {
                        state,
                        destroy,
                        _library: library,
                    },
                    decode,
                )
            };
            let frames = packet_ms * 48;
            let mut tones = vec![vec![]; channels];
            let mut bytes = 0;
            for packet in 0..80 {
                let samples: Vec<_> = (0..frames)
                    .flat_map(|frame| {
                        (0..channels).map(move |channel| {
                            let frequency = frequency(channel, channels) as f32;
                            ((packet * frames + frame) as f32 * std::f32::consts::TAU * frequency
                                / 48000.0)
                                .sin()
                                * 0.2
                        })
                    })
                    .collect();
                let encoded = encoder.encode(&samples).unwrap();
                assert!(encoded.len() <= 1360);
                bytes += encoded.len();
                let mut decoded = vec![0.0; frames * channels];
                // SAFETY: `decoder.state` is a live decoder, `encoded` is read for its length,
                // and `decoded` holds `frames` frames of `channels` samples.
                let result = unsafe {
                    decode(
                        decoder.state,
                        encoded.as_ptr(),
                        encoded.len() as i32,
                        decoded.as_mut_ptr(),
                        frames as i32,
                        0,
                    )
                };
                assert_eq!(result, frames as i32);
                if packet >= 8 {
                    for frame in decoded.chunks_exact(channels) {
                        for (channel, sample) in frame.iter().enumerate() {
                            assert!(sample.is_finite());
                            tones[channel].push(*sample);
                        }
                    }
                }
            }
            for (channel, signal) in tones.iter().enumerate() {
                let energy = (0..channels)
                    .map(|tone| {
                        let frequency = frequency(tone, channels);
                        let (real, imaginary) = signal.iter().enumerate().fold(
                            (0.0, 0.0),
                            |(real, imaginary), (at, sample)| {
                                let phase = at as f64 * std::f64::consts::TAU * frequency / 48000.0;
                                (
                                    real + f64::from(*sample) * phase.cos(),
                                    imaginary + f64::from(*sample) * phase.sin(),
                                )
                            },
                        );
                        real * real + imaginary * imaginary
                    })
                    .collect::<Vec<_>>();
                let strongest = energy
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .unwrap()
                    .0;
                assert_eq!(
                    strongest, channel,
                    "{channels} channels, quality={quality}, packet={packet_ms}ms"
                );
                assert!(energy[channel] > 100.0);
                if channels > 2 && channel == 3 {
                    let gain = 2.0 * energy[channel].sqrt() / signal.len() as f64 / 0.2;
                    assert!(
                        (0.9..1.1).contains(&gain),
                        "subwoofer at {gain}, {channels} channels"
                    );
                }
            }
            reports.push(serde_json::json!({"channels":channels,"quality":quality,"custom":custom,"packet_ms":packet_ms,"encoded_kbps":bytes as f64 * 8.0 / (80.0 * packet_ms as f64),"channel_errors":0}));
        }
    }
    if let Some(path) = std::env::var_os("BUTTERPOLLO_TEST_AUDIO_REPORT") {
        std::fs::write(path, serde_json::to_vec_pretty(&reports).unwrap()).unwrap();
    }
    eprintln!(
        "Validated {} native Opus encode/decode layouts and packet durations",
        reports.len()
    );
}

#[test]
fn opus_decoder_uses_previous_frame_size_for_in_band_fec_and_preserves_it() {
    struct FakeState {
        next_nb_samples: i32,
        samples_calls: usize,
        decode_calls: Vec<(bool, i32, i32)>,
    }
    unsafe extern "C" fn fake_samples(state: *const c_void, _data: *const u8, _len: i32) -> i32 {
        // SAFETY: test-owned `FakeState` outlives `decode_opus_with`.
        let st = unsafe { &mut *(state as *mut FakeState) };
        st.samples_calls += 1;
        st.next_nb_samples
    }
    unsafe extern "C" fn fake_decode(
        state: *mut c_void,
        data: *const u8,
        _len: i32,
        _out: *mut f32,
        frame_size: i32,
        decode_fec: i32,
    ) -> i32 {
        // SAFETY: test-owned `FakeState` outlives `decode_opus_with`.
        let st = unsafe { &mut *(state as *mut FakeState) };
        st.decode_calls
            .push((!data.is_null(), frame_size, decode_fec));
        frame_size
    }

    let mut state = FakeState {
        next_nb_samples: 480, // 10 ms newly arrived packet
        samples_calls: 0,
        decode_calls: Vec::new(),
    };
    let mut ops = DecoderOps {
        state: (&raw mut state).cast(),
        decode: fake_decode,
        samples: fake_samples,
    };
    let mut last_frames = 960; // missing frame was 20 ms
    let mut out = Vec::new();
    let packet = [0xAAu8; 16];

    // 1. In-band FEC recovery: must NOT query next packet's nb_samples, must pass 960 (`last_frames`),
    //    must set decode_fec = 1, and must NOT overwrite `last_frames`.
    let recovered =
        decode_opus_with(&mut ops, &mut last_frames, Some(&packet), true, &mut out).unwrap();
    assert_eq!(recovered, 960);
    assert_eq!(state.samples_calls, 0);
    assert_eq!(last_frames, 960);

    // 2. Normal decode of the same packet: queries nb_samples (480), decodes 480 with decode_fec = 0,
    //    and updates `last_frames` to 480.
    let decoded =
        decode_opus_with(&mut ops, &mut last_frames, Some(&packet), false, &mut out).unwrap();
    assert_eq!(decoded, 480);
    assert_eq!(state.samples_calls, 1);
    assert_eq!(last_frames, 480);

    // 3. Concealment (`packet = None`, even if `fec = true`): uses `last_frames = 480` and `decode_fec = 0`.
    let concealed = decode_opus_with(&mut ops, &mut last_frames, None, true, &mut out).unwrap();
    assert_eq!(concealed, 480);
    assert_eq!(state.samples_calls, 1);
    assert_eq!(
        state.decode_calls,
        vec![(true, 960, 1), (true, 480, 0), (false, 480, 0)]
    );
}
