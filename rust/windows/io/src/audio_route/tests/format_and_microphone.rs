//! Unit tests for virtual surround format negotiation, policy ABI validation, and Steam microphone routing.

use super::*;

#[test]
fn microphone_journal_keeps_playback_restoration_out_of_recording_roles() -> Result<()> {
    let _active = ACTIVE.lock().unwrap();
    let directory = tempfile::tempdir()?;
    assert!(!microphone_owns_recording(directory.path()));
    let journal = butterpollo_media_policy::audio_defaults::MicrophoneDefaults::new(
        std::array::from_fn(|_| Some("physical-mic".into())),
        "steam-mic".into(),
        None,
    );
    butterpollo_session::state::write_json(&microphone_path(directory.path()), &Some(&journal))?;
    assert!(microphone_owns_recording(directory.path()));
    assert_eq!(
        microphone_pending(directory.path())?.unwrap().before,
        journal.before
    );
    // A corrupt JSON journal is quarantined to `.json.corrupt` instead of
    // permanently wedging eCapture recovery.
    std::fs::write(microphone_path(directory.path()), b"{")?;
    assert!(microphone_pending(directory.path()).is_err());
    assert!(!microphone_owns_recording(directory.path()));
    let mut corrupt = microphone_path(directory.path()).into_os_string();
    corrupt.push(".corrupt");
    assert!(std::path::PathBuf::from(corrupt).exists());
    std::fs::write(microphone_path(directory.path()), b"null")?;
    assert!(!microphone_owns_recording(directory.path()));
    Ok(())
}

#[test]
fn steam_microphone_playback_takes_the_recording_format() {
    // Steam's defaults: stereo 48 kHz float playback, mono 44.1 kHz float
    // recording, which the driver copies without converting (issue 56).
    let playback = device_format(2, 48000, Sample::Float32, 3);
    let recording = device_format(1, 44100, Sample::Float32, 4);
    assert_eq!(
        matching_playback_format(&playback, &recording),
        Some(recording.clone())
    );
    assert_eq!(describe_format(&playback), "2 ch 48000 Hz 32-bit float");
    assert_eq!(describe_format(&recording), "1 ch 44100 Hz 32-bit float");
    // Rate, channels or sample type alone differing is a mismatch too.
    for other in [
        device_format(1, 48000, Sample::Float32, 4),
        device_format(2, 44100, Sample::Float32, 3),
        device_format(1, 44100, Sample::Pcm32, 4),
        device_format(1, 44100, Sample::Pcm24In32, 4),
    ] {
        assert!(matching_playback_format(&other, &recording).is_some());
    }
    // The same samples with another speaker mask need no change.
    let same = device_format(1, 44100, Sample::Float32, 0);
    assert_eq!(matching_playback_format(&same, &recording), None);
    assert_eq!(matching_playback_format(&recording, &recording), None);
    assert_eq!(
        describe_format(&device_format(1, 44100, Sample::Pcm24In32, 4)),
        "1 ch 44100 Hz 24-in-32-bit PCM"
    );
}

#[test]
fn steam_microphone_never_adds_gain_to_a_client_voice() {
    // Its slider at 100% is +30 dB: the voice clipped into noise (issue 56).
    assert_eq!(unity_cap(30.0), Some(0.0));
    assert_eq!(unity_cap(1.5), Some(0.0));
    // Unity, within the endpoint's rounding, and any cut stay as they are.
    for level in [0.75, 0.0, -0.000_01, -12.0, -96.0] {
        assert_eq!(unity_cap(level), None, "{level}");
    }
}

#[test]
fn steam_microphone_formats_are_reported_and_a_kept_format_fails() {
    // The log names both sides whether or not the playback side changed
    // (issue 56: a user's log could not tell whether the match applied).
    let playback = device_format(2, 48000, Sample::Float32, 3);
    let recording = device_format(1, 44100, Sample::Pcm16, 4);
    let kept = MicrophoneFormats::new(&recording, &recording, &recording);
    assert!(!kept.changed());
    assert_eq!(kept.recording, "1 ch 44100 Hz 16-bit PCM");
    let set = MicrophoneFormats::new(&playback, &recording, &recording);
    assert!(set.changed());
    assert_eq!(
        (set.before.as_str(), set.after.as_str()),
        ("2 ch 48000 Hz 32-bit float", "1 ch 44100 Hz 16-bit PCM")
    );
    // Windows accepting the format but reading back the old one is an error.
    check_matched(&recording, &recording).unwrap();
    let error = check_matched(&playback, &recording)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("still 2 ch 48000 Hz 32-bit float")
            && error.contains("1 ch 44100 Hz 16-bit PCM"),
        "{error}"
    );
}

#[test]
fn the_steam_microphone_is_found_by_its_adapter_not_the_speakers() {
    let endpoint = |name: &str, adapter: &str| Endpoint {
        id: name.into(),
        name: name.into(),
        description: "Speakers".into(),
        adapter: adapter.into(),
        default: false,
        virtual_sink: false,
    };
    let endpoints = [
        endpoint(
            "Speakers (Steam Streaming Speakers)",
            "Steam Streaming Speakers",
        ),
        endpoint(
            "Speakers (Steam Streaming Microphone)",
            "Steam Streaming Microphone",
        ),
    ];
    assert_eq!(
        steam_microphone(&endpoints).unwrap().id,
        "Speakers (Steam Streaming Microphone)"
    );
    assert!(steam_microphone(&endpoints[..1]).is_none());
}

#[test]
fn virtual_speakers_preserve_valid_depth_and_offer_pcm_fallbacks() -> Result<()> {
    let formats = virtual_formats(2, 24)?;
    // SAFETY: `formats[0]` is a whole WAVEFORMATEXTENSIBLE from virtual_format, read unaligned.
    let first =
        unsafe { std::ptr::read_unaligned(formats[0].as_ptr().cast::<WAVEFORMATEXTENSIBLE>()) };
    let container_bits = first.Format.wBitsPerSample;
    let alignment = first.Format.nBlockAlign;
    assert_eq!(container_bits, 32);
    assert_eq!(valid_bits(&formats[0]), 24);
    assert_eq!(alignment, 8);
    let subformat = first.SubFormat;
    assert_eq!(
        subformat,
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71)
    );
    let formats = virtual_formats(2, 32)?;
    assert_eq!(formats.len(), 5);
    // SAFETY: `formats[1]` is a whole WAVEFORMATEXTENSIBLE from virtual_format, read unaligned.
    let pcm =
        unsafe { std::ptr::read_unaligned(formats[1].as_ptr().cast::<WAVEFORMATEXTENSIBLE>()) };
    let subformat = pcm.SubFormat;
    assert_eq!(
        subformat,
        GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71)
    );
    assert!(virtual_formats(4, 24).is_err());
    assert_eq!(virtual_formats(6, 16)?.len(), 10);
    assert_eq!(virtual_formats(8, 16)?.len(), 5);
    Ok(())
}

#[test]
fn policy_config_abi_and_surround_formats_match_windows_contract() {
    assert_eq!(
        std::mem::offset_of!(PolicyVtbl, default),
        13 * size_of::<usize>()
    );
    assert_eq!(
        std::mem::offset_of!(PolicyVtbl, visibility),
        14 * size_of::<usize>()
    );
    assert_eq!(full_range_mask(3), 3);
    assert_eq!(full_range_mask(0x3f), 0x37);
    assert_eq!(full_range_mask(0x63f), 0x637);
    assert_eq!(full_range_mask(0x2d63f), 0x2d637);
    for (channels, mask) in [(2, 3), (6, 0x3f), (8, 0x63f), (12, 0x2d63f)] {
        let bytes = virtual_format(channels, Sample::Pcm24, false);
        // SAFETY: `bytes` is a whole WAVEFORMATEXTENSIBLE from virtual_format, read unaligned.
        let format =
            unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<WAVEFORMATEXTENSIBLE>()) };
        let actual_mask = format.dwChannelMask;
        let rate = format.Format.nAvgBytesPerSec;
        assert_eq!(actual_mask, mask);
        assert_eq!(rate, 48000 * channels as u32 * 3);
    }
}

#[test]
fn surround_fallback_drops_714_to_71_and_rechecks_cleanly() -> Result<()> {
    assert_eq!(fallback_channels(12)?, &[12, 8, 6]);
    assert_eq!(fallback_channels(8)?, &[8, 6]);
    assert_eq!(fallback_channels(6)?, &[6]);
    assert_eq!(fallback_channels(2)?, &[2]);
    let dir = tempfile::tempdir()?;
    let orig = virtual_format(2, Sample::Pcm16, false);
    let policy = FakeFormatPolicy::new(orig.clone(), 8);
    let mut journal = Journal {
        applied: "{virtual}".into(),
        ..Journal::default()
    };
    let applied = apply_virtual_format_with(
        &policy,
        "{virtual}",
        12,
        16,
        dir.path(),
        &mut journal,
        |_| Ok(()),
    )?;
    assert_eq!(applied, 8);
    assert_eq!(sample_layout(&policy.format("{virtual}")?).0, 8);
    let saved: Journal = serde_json::from_slice(&std::fs::read(path(dir.path()))?)?;
    assert_eq!(saved.format.as_ref().unwrap().before, orig);
    assert_eq!(
        saved.format.as_ref().unwrap().applied,
        policy.format("{virtual}")?
    );
    // Subsequent set_channels(12) from stream/audio.rs falls back to 8 cleanly
    // without disturbing the active 8ch format or corrupting the journal.
    let mut active = Some(Active {
        directory: dir.path().to_path_buf(),
        sink: "{virtual}".into(),
        virtual_sink: true,
        host_audio: false,
        requested_sink: String::new(),
        owns_journal: true,
        users: 1,
        channels: BTreeMap::from([(1, 8)]),
    });
    let calls_before = policy.set_calls.borrow().len();
    let applied = set_channels_with(&mut active, 1, "{virtual}", dir.path(), 12, &policy, |_| {
        Ok(())
    })?;
    // The caller learns the sink took less than it asked for.
    assert_eq!(applied, 8);
    // Only tried 12ch candidates, then recognized 8ch is already active and applied.
    assert!(
        policy.set_calls.borrow()[calls_before..]
            .iter()
            .all(|&ch| ch == 12)
    );
    assert_eq!(active.as_ref().unwrap().channels[&1], 8);
    let saved_after: Journal = serde_json::from_slice(&std::fs::read(path(dir.path()))?)?;
    assert_eq!(
        saved_after.format.as_ref().unwrap().applied,
        policy.format("{virtual}")?
    );
    Ok(())
}

#[test]
fn failed_surround_preserves_journal_format_and_shared_channels_for_teardown() -> Result<()> {
    let dir = tempfile::tempdir()?;
    // 1. Stereo-only sink refusing 8ch during acquire leaves journal.format None.
    let stereo_orig = virtual_format(2, Sample::Pcm16, false);
    let stereo_only = FakeFormatPolicy::new(stereo_orig.clone(), 2);
    let mut journal = Journal {
        applied: "{virtual}".into(),
        ..Journal::default()
    };
    assert!(
        apply_virtual_format_with(
            &stereo_only,
            "{virtual}",
            8,
            16,
            dir.path(),
            &mut journal,
            |_| Ok(()),
        )
        .is_err()
    );
    assert!(journal.format.is_none());
    let saved: Journal = serde_json::from_slice(&std::fs::read(path(dir.path()))?)?;
    assert!(saved.format.is_none());

    // 2. Previously applied 2ch format is preserved when a later set_channels(8) fails,
    // and shared.channels is NOT polluted with 8 so teardown restores `stereo_orig`.
    let applied_2ch = virtual_format(2, Sample::Pcm24In32, false);
    let policy = FakeFormatPolicy::new(applied_2ch.clone(), 2);
    let initial_journal = Journal {
        applied: "{virtual}".into(),
        format: Some(FormatChange {
            id: "{virtual}".into(),
            before: stereo_orig.clone(),
            applied: applied_2ch.clone(),
        }),
        ..Journal::default()
    };
    save(dir.path(), &initial_journal)?;
    let mut active = Some(Active {
        directory: dir.path().to_path_buf(),
        sink: "{virtual}".into(),
        virtual_sink: true,
        host_audio: false,
        requested_sink: String::new(),
        owns_journal: true,
        users: 1,
        channels: BTreeMap::from([(1, 2)]),
    });
    assert!(
        set_channels_with(&mut active, 1, "{virtual}", dir.path(), 8, &policy, |_| {
            Ok(())
        })
        .is_err()
    );
    // shared.channels stays 2 (not 8).
    assert_eq!(active.as_ref().unwrap().channels[&1], 2);
    // audio-recovery.json still records applied_2ch (matching current format), NOT a rejected 6ch/8ch format.
    let saved: Journal = serde_json::from_slice(&std::fs::read(path(dir.path()))?)?;
    let fmt = saved.format.unwrap();
    assert_eq!(fmt.before, stereo_orig);
    assert_eq!(fmt.applied, applied_2ch);
    assert_eq!(fmt.applied, policy.format("{virtual}")?);
    Ok(())
}

#[test]
fn set_channels_refuses_to_alter_unclaimed_sink_format() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let stereo_orig = virtual_format(2, Sample::Pcm16, false);
    let policy = FakeFormatPolicy::new(stereo_orig.clone(), 8);
    let initial_journal = Journal {
        applied: "{virtual}".into(),
        format: None,
        ..Journal::default()
    };
    save(dir.path(), &initial_journal)?;
    let mut active = Some(Active {
        directory: dir.path().to_path_buf(),
        sink: "{virtual}".into(),
        virtual_sink: true,
        host_audio: false,
        requested_sink: String::new(),
        owns_journal: true,
        users: 1,
        channels: BTreeMap::from([(1, 2)]),
    });
    let err = set_channels_with(&mut active, 1, "{virtual}", dir.path(), 8, &policy, |_| {
        Ok(())
    })
    .unwrap_err();
    assert!(err.to_string().contains("not claimed"), "{err}");
    assert!(policy.set_calls.borrow().is_empty());
    assert_eq!(policy.format("{virtual}")?, stereo_orig);
    let saved: Journal = serde_json::from_slice(&std::fs::read(path(dir.path()))?)?;
    assert!(saved.format.is_none());
    Ok(())
}

#[test]
fn apply_virtual_format_skips_set_format_when_already_matching_48khz_and_preserves_journal()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let stereo_orig = virtual_format(2, Sample::Pcm16, false);
    let surround_6ch = virtual_format(6, Sample::Float32, false);

    // 1. Reconnect with pending journaled `before` format while virtual sink is
    // already 6-ch 48 kHz float: zero `set_format` calls, zero `mark_audio`
    // calls, and `before` stays `stereo_orig`.
    let policy = FakeFormatPolicy::new(surround_6ch.clone(), 6);
    let mut journal = Journal {
        applied: "{steam}".into(),
        format: Some(FormatChange {
            id: "{steam}".into(),
            before: stereo_orig.clone(),
            applied: surround_6ch.clone(),
        }),
        ..Journal::default()
    };
    let marked = std::sync::atomic::AtomicUsize::new(0);
    let applied =
        apply_virtual_format_with(&policy, "{steam}", 6, 24, dir.path(), &mut journal, |_| {
            marked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        })?;
    assert_eq!(applied, 6);
    assert!(
        policy.set_calls.borrow().is_empty(),
        "already 6-ch 48 kHz sink must make zero set_format calls"
    );
    assert_eq!(marked.load(std::sync::atomic::Ordering::SeqCst), 0);
    let fmt = journal.format.as_ref().unwrap();
    assert_eq!(fmt.id, "{steam}");
    assert_eq!(fmt.before, stereo_orig);
    assert_eq!(fmt.applied, surround_6ch);

    // 2. Fresh acquire (no prior journal.format) when virtual sink is already
    // 6-ch 48 kHz PCM: zero `set_format` calls, and journal records
    // `before == applied == current` so later `set_channels` works while
    // teardown skips `set_format`.
    let surround_pcm = virtual_format(6, Sample::Pcm24In32, true);
    let policy_pcm = FakeFormatPolicy::new(surround_pcm.clone(), 8);
    let mut fresh_journal = Journal {
        applied: "{steam}".into(),
        format: None,
        ..Journal::default()
    };
    let applied = apply_virtual_format_with(
        &policy_pcm,
        "{steam}",
        6,
        16,
        dir.path(),
        &mut fresh_journal,
        |_| {
            marked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
    )?;
    assert_eq!(applied, 6);
    assert!(policy_pcm.set_calls.borrow().is_empty());
    assert_eq!(marked.load(std::sync::atomic::Ordering::SeqCst), 0);
    let fresh_fmt = fresh_journal.format.as_ref().unwrap();
    assert_eq!(fresh_fmt.before, surround_pcm);
    assert_eq!(fresh_fmt.applied, surround_pcm);

    // 3. Non-48 kHz 6-ch format (e.g. 44.1 kHz) or non-PCM/float subformat
    // is NOT accepted as-is and MUST call `set_format`.
    let surround_44k = device_format(6, 44_100, Sample::Float32, 0x3f);
    assert!(!is_usable_virtual_format(&surround_44k, 6));
    assert!(is_usable_virtual_format(&surround_6ch, 6));
    assert!(!is_usable_virtual_format(&surround_6ch, 8));
    let mut unknown_subformat = surround_6ch.clone();
    // Corrupt SubFormat GUID to a non-PCM/non-IEEE-float subtype.
    let subformat_offset = std::mem::offset_of!(WAVEFORMATEXTENSIBLE, SubFormat);
    unknown_subformat[subformat_offset] = 0x99;
    assert!(!is_usable_virtual_format(&unknown_subformat, 6));

    let policy_44k = FakeFormatPolicy::new(surround_44k.clone(), 6);
    let mut journal_44k = Journal {
        applied: "{steam}".into(),
        ..Journal::default()
    };
    let applied = apply_virtual_format_with(
        &policy_44k,
        "{steam}",
        6,
        32,
        dir.path(),
        &mut journal_44k,
        |_| Ok(()),
    )?;
    assert_eq!(applied, 6);
    assert_eq!(policy_44k.set_calls.borrow().as_slice(), &[6]);
    assert_eq!(journal_44k.format.as_ref().unwrap().before, surround_44k);
    assert_eq!(sample_layout(&policy_44k.format("{steam}")?).1, 48_000);
    Ok(())
}

#[test]
fn policy_validate_format_bytes_rejects_truncated_cb_size_and_extensible_blobs() {
    // Valid plain PCM WAVEFORMATEX (`cbSize = 0`).
    let pcm = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 2,
        nSamplesPerSec: 48_000,
        nAvgBytesPerSec: 192_000,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: `pcm` is a live packed `WAVEFORMATEX` with all bytes initialized.
    let pcm_bytes = unsafe {
        std::slice::from_raw_parts((&raw const pcm).cast::<u8>(), size_of::<WAVEFORMATEX>())
            .to_vec()
    };
    assert!(policy::validate_format_bytes(&pcm_bytes).is_ok());

    // Valid WAVEFORMATEXTENSIBLE (`cbSize = 22`).
    let ext = device_format(2, 48_000, Sample::Float32, 3);
    assert!(policy::validate_format_bytes(&ext).is_ok());

    // Corrupted `cbSize` exceeding slice length must be rejected before SetDeviceFormat.
    let mut inflated_cb = pcm;
    inflated_cb.cbSize = 22;
    // SAFETY: `inflated_cb` is a live `WAVEFORMATEX` with all bytes initialized.
    let mut short_bytes = unsafe {
        std::slice::from_raw_parts(
            (&raw const inflated_cb).cast::<u8>(),
            size_of::<WAVEFORMATEX>(),
        )
        .to_vec()
    };
    short_bytes.extend_from_slice(&[0u8; 4]);
    assert!(policy::validate_format_bytes(&short_bytes).is_err());

    // `WAVE_FORMAT_EXTENSIBLE` (`65534`) with `cbSize = 0` lacks `WAVEFORMATEXTENSIBLE` tail.
    let mut bad_ext = pcm;
    bad_ext.wFormatTag = 65534;
    // SAFETY: `bad_ext` is a live `WAVEFORMATEX` with all bytes initialized.
    let bad_ext_bytes = unsafe {
        std::slice::from_raw_parts((&raw const bad_ext).cast::<u8>(), size_of::<WAVEFORMATEX>())
            .to_vec()
    };
    assert!(policy::validate_format_bytes(&bad_ext_bytes).is_err());

    // Too short / too long blobs are also rejected.
    assert!(policy::validate_format_bytes(&pcm_bytes[..size_of::<WAVEFORMATEX>() - 1]).is_err());
    assert!(policy::validate_format_bytes(&vec![0u8; 4097]).is_err());
}

#[test]
fn apply_virtual_format_preserves_pending_capture_before_across_writes_and_merge() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let all = vec![
        Endpoint {
            id: "{hdmi-tv}".into(),
            name: "LG TV".into(),
            description: "LG TV".into(),
            adapter: "AMD HDMI".into(),
            default: false,
            virtual_sink: false,
        },
        steam_endpoint("{steam}"),
        Endpoint {
            id: "{steam-mic}".into(),
            name: "Microphone (Steam Streaming Microphone)".into(),
            description: "Microphone".into(),
            adapter: "Steam Streaming Microphone".into(),
            default: false,
            virtual_sink: false,
        },
        Endpoint {
            id: "{usb-mic}".into(),
            name: "USB Mic".into(),
            description: "Microphone".into(),
            adapter: "USB Audio".into(),
            default: false,
            virtual_sink: false,
        },
    ];
    let prior = Journal {
        before: [Some("{hdmi-tv}".into()), None, None],
        applied: "{steam}".into(),
        format: None,
        capture_before: [Some("{usb-mic}".into()), None, None],
        reenabled_endpoint: None,
    };
    save(dir.path(), &prior)?;
    let pending_before = pending(dir.path());

    // When microphone forwarding owns recording, seeding stays empty so MicrophoneRoute keeps ownership.
    assert_eq!(
        seed_capture_before(pending_before.as_ref(), true),
        [None, None, None]
    );

    // 1. Seeded `journal.capture_before` survives `apply_virtual_format_with` writing `audio-recovery.json`
    // and carries into the post-format merge even when `pre_display` is `None`.
    let stereo = virtual_format(2, Sample::Pcm16, false);
    let policy = FakeFormatPolicy::new(stereo, 6);
    let mut journal = Journal {
        before: prior.before.clone(),
        applied: "{steam}".into(),
        format: None,
        capture_before: seed_capture_before(pending_before.as_ref(), false),
        reenabled_endpoint: None,
    };
    let applied =
        apply_virtual_format_with(&policy, "{steam}", 6, 24, dir.path(), &mut journal, |_| {
            Ok(())
        })?;
    assert_eq!(applied, 6);
    let on_disk = pending(dir.path()).expect("journal must remain pending after format write");
    assert_eq!(
        on_disk.capture_before,
        [Some("{usb-mic}".into()), None, None]
    );

    let current_capture = [Some("{steam-mic}".into()), None, None];
    let merged = merge_capture_before(
        &all,
        current_capture.clone(),
        Some(&on_disk),
        pending_before.as_ref(),
        None,
    );
    assert_eq!(merged, [Some("{usb-mic}".into()), None, None]);

    // Even if `pending_now` were absent, `pending_before` still supplies the saved mic.
    let merged_fallback =
        merge_capture_before(&all, current_capture, None, pending_before.as_ref(), None);
    assert_eq!(merged_fallback, [Some("{usb-mic}".into()), None, None]);

    // 2. Rejected format setup rollback (`format.rs:328`) also preserves `capture_before` on disk.
    let stereo_only_format = virtual_format(2, Sample::Pcm16, false);
    let stereo_only = FakeFormatPolicy::new(stereo_only_format, 2);
    let mut rejected_journal = Journal {
        before: prior.before,
        applied: "{steam}".into(),
        format: None,
        capture_before: seed_capture_before(pending_before.as_ref(), false),
        reenabled_endpoint: None,
    };
    assert!(
        apply_virtual_format_with(
            &stereo_only,
            "{steam}",
            8,
            16,
            dir.path(),
            &mut rejected_journal,
            |_| Ok(()),
        )
        .is_err()
    );
    let after_reject = pending(dir.path()).expect("journal must remain pending after rejection");
    assert_eq!(
        after_reject.capture_before,
        [Some("{usb-mic}".into()), None, None]
    );
    Ok(())
}

#[test]
fn apply_virtual_format_save_never_repersists_capture_before_after_microphone_claims_recording()
-> Result<()> {
    use butterpollo_media_policy::audio_defaults::MicrophoneDefaults;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct RacingMicPolicy {
        current: std::cell::RefCell<Vec<u8>>,
        directory: PathBuf,
        fail_set_format: bool,
    }

    impl FormatPolicy for RacingMicPolicy {
        fn format(&self, _id: &str) -> Result<Vec<u8>> {
            Ok(self.current.borrow().clone())
        }
        fn set_format(&self, _id: &str, bytes: &[u8]) -> Result<()> {
            // Simulate concurrent MicrophoneRoute::acquire claiming recording ownership and
            // clearing pending `capture_before` while `apply_virtual_format` runs unlocked.
            let mic_journal = MicrophoneDefaults::new(
                [Some("{usb-mic}".into()), None, None],
                "{steam-mic}".into(),
                None,
            );
            butterpollo_session::state::write_json(
                &microphone_path(&self.directory),
                &Some(&mic_journal),
            )?;
            clear_pending_capture_before(&self.directory)?;
            if self.fail_set_format {
                bail!("set_format rejected");
            }
            *self.current.borrow_mut() = bytes.to_vec();
            Ok(())
        }
    }

    // 1. Success path (`format.rs:318` `save()`): stale `journal.capture_before` must be stripped
    // when persisted so it cannot overwrite the live MicrophoneRoute journal.
    let dir = tempfile::tempdir()?;
    let prior = Journal {
        before: [Some("{hdmi-tv}".into()), None, None],
        applied: "{steam}".into(),
        format: None,
        capture_before: [Some("{usb-mic}".into()), None, None],
        reenabled_endpoint: None,
    };
    save(dir.path(), &prior)?;
    let policy = RacingMicPolicy {
        current: std::cell::RefCell::new(virtual_format(2, Sample::Pcm16, false)),
        directory: dir.path().to_path_buf(),
        fail_set_format: false,
    };
    let mut journal = prior.clone();
    let applied =
        apply_virtual_format_with(&policy, "{steam}", 6, 24, dir.path(), &mut journal, |_| {
            Ok(())
        })?;
    assert_eq!(applied, 6);
    let saved_after_success = pending(dir.path()).expect("playback journal remains pending");
    assert_eq!(saved_after_success.capture_before, [None, None, None]);

    // 2. Rejected format rollback path (`format.rs:328` `save()`): also strips stale `capture_before`.
    let dir_reject = tempfile::tempdir()?;
    save(dir_reject.path(), &prior)?;
    let reject_policy = RacingMicPolicy {
        current: std::cell::RefCell::new(virtual_format(2, Sample::Pcm16, false)),
        directory: dir_reject.path().to_path_buf(),
        fail_set_format: true,
    };
    let mut reject_journal = prior.clone();
    assert!(
        apply_virtual_format_with(
            &reject_policy,
            "{steam}",
            6,
            24,
            dir_reject.path(),
            &mut reject_journal,
            |_| Ok(()),
        )
        .is_err()
    );
    let saved_after_reject = pending(dir_reject.path()).expect("playback journal remains pending");
    assert_eq!(saved_after_reject.capture_before, [None, None, None]);

    // 3. `MICROPHONE_ACTIVE` Acquire/Release check clears `capture_before` even before disk file exists.
    let dir_flag = tempfile::tempdir()?;
    let journal_file = Mutex::new(());
    let mic_active = AtomicBool::new(false);
    mic_active.store(true, Ordering::Release);
    save_with(&journal_file, &mic_active, dir_flag.path(), &prior)?;
    let saved_via_flag = pending(dir_flag.path()).expect("journal saved");
    assert_eq!(saved_via_flag.capture_before, [None, None, None]);
    Ok(())
}

#[test]
fn channel_mask_reads_extensible_masks_and_falls_back_to_standard_layouts() {
    assert_eq!(
        channel_mask(&virtual_format(8, Sample::Float32, false)),
        Some(0x63f)
    );
    assert_eq!(
        channel_mask(&virtual_format(6, Sample::Float32, true)),
        Some(0x60f)
    );
    assert_eq!(
        channel_mask(&virtual_format(12, Sample::Float32, false)),
        Some(0x2d63f)
    );
    assert_eq!(
        channel_mask(&virtual_format(2, Sample::Pcm16, false)),
        Some(3)
    );
    // A mask that does not match the channel count uses the standard layout.
    assert_eq!(
        channel_mask(&device_format(8, 48_000, Sample::Float32, 0x3)),
        Some(0x63f)
    );
    assert_eq!(channel_mask(&[0; 4]), None);
}

#[test]
fn surround_format_aligns_the_virtual_sinks_speaker_layout_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let policy = FakeFormatPolicy::new(virtual_format(2, Sample::Pcm16, false), 8);
    let mut journal = Journal::default();
    // Steam's sink took a 7.1 mix format, but Windows' speaker setup stayed stereo (#299).
    assert_eq!(
        apply_virtual_format_with(
            &policy,
            "{virtual}",
            8,
            16,
            dir.path(),
            &mut journal,
            |_| { Ok(()) }
        )?,
        8
    );
    assert_eq!(*policy.speaker_writes.borrow(), vec![0x63f]);
    // Already matching: neither the format nor the speaker layout is written again.
    align_speakers(&policy, "{virtual}", &policy.format("{virtual}")?);
    assert_eq!(*policy.speaker_writes.borrow(), vec![0x63f]);
    // Back to stereo: the layout follows.
    apply_virtual_format_with(
        &policy,
        "{virtual}",
        2,
        16,
        dir.path(),
        &mut journal,
        |_| Ok(()),
    )?;
    assert_eq!(*policy.speaker_writes.borrow(), vec![0x63f, 3]);
    Ok(())
}

#[test]
fn surround_format_aligns_speakers_before_set_format_and_reloads_when_drifted() -> Result<()> {
    let dir = tempfile::tempdir()?;
    // 1. Switching 5.1 -> 7.1 writes PhysicalSpeakers + FullRangeSpeakers (0x63f) BEFORE
    // SetDeviceFormat so Windows' audio engine builds the endpoint graph for 7.1 on the first try (#299).
    let policy = FakeFormatPolicy::new(virtual_format(6, Sample::Float32, false), 8);
    let mut journal = Journal::default();
    assert_eq!(
        apply_virtual_format_with(
            &policy,
            "{virtual}",
            8,
            24,
            dir.path(),
            &mut journal,
            |_| Ok(()),
        )?,
        8
    );
    assert_eq!(
        *policy.events.borrow(),
        vec!["set_speakers:0x63f".to_owned(), "set_format:8".to_owned()]
    );

    // 2. Fast path with matching speakers: zero set_speakers and zero set_format calls (#226).
    policy.events.borrow_mut().clear();
    assert_eq!(
        apply_virtual_format_with(
            &policy,
            "{virtual}",
            8,
            24,
            dir.path(),
            &mut journal,
            |_| Ok(()),
        )?,
        8
    );
    assert!(policy.events.borrow().is_empty());

    // 3. Fast path where Windows left PhysicalSpeakers at stereo (0x3) while mix format was 7.1:
    // updates PhysicalSpeakers to 0x63f AND reloads set_format once so audiosrv picks up 7.1 (#299).
    policy.speakers.replace(Some(3));
    policy.events.borrow_mut().clear();
    assert_eq!(
        apply_virtual_format_with(
            &policy,
            "{virtual}",
            8,
            24,
            dir.path(),
            &mut journal,
            |_| Ok(()),
        )?,
        8
    );
    assert_eq!(
        *policy.events.borrow(),
        vec!["set_speakers:0x63f".to_owned(), "set_format:8".to_owned()]
    );

    // 4. All candidates rejected (stereo-only sink asked for 7.1): restores initial speaker mask.
    let stereo_only = FakeFormatPolicy::new(virtual_format(2, Sample::Pcm16, false), 2);
    let mut stereo_journal = Journal::default();
    assert!(
        apply_virtual_format_with(
            &stereo_only,
            "{stereo-only}",
            8,
            16,
            dir.path(),
            &mut stereo_journal,
            |_| Ok(()),
        )
        .is_err()
    );
    assert_eq!(*stereo_only.speakers.borrow(), Some(3));
    Ok(())
}
