//! Tests for the parity a burst of loss raises: who gets it, that it never puts more on the
//! wire, and that a full link still shows its loss to the bitrate controller.
use super::*;
use butterpollo_media_policy::burst_parity::{HOLD, picture_packets};

/// A wire frame's report: `received` of its 100 data and `parity` packets are there, and `holes`
/// data packets are missing before the last of them.
fn report(frame: u32, parity: u16, received: u16, holes: u16) -> [u8; 21] {
    let mut report = [0; 21];
    report[..4].copy_from_slice(&frame.to_be_bytes());
    for (offset, word) in [
        (4, received + holes - 1),
        (8, holes),
        (10, 100),
        (12, parity),
        (14, received.min(100 - holes)),
        (16, received.saturating_sub(100 - holes)),
    ] {
        report[offset..offset + 2].copy_from_slice(&word.to_be_bytes());
    }
    report[18] = parity as u8;
    report[20] = 1;
    report
}

fn burst_session(in_place: bool) -> Arc<Session> {
    let s = Session::new(
        launch("burst", Role::Stream),
        Negotiated {
            codec: 1,
            fps: 60,
            packet_size: 1024,
            bitrate_kbps: 30_000,
            moonlight_features: butterpollo_media_policy::rtsp::FEC_STATUS_FEATURE,
            ..Default::default()
        },
    );
    s.configure_fec(20);
    s.configure_host_adaptive_fec(true);
    s.configure_link_rate(true, 0);
    s.set_rate_in_place(in_place);
    // A second of pictures at the stream's rate: 62 data packets and 13 of parity.
    s.stats.video_frame.store(100, Ordering::Release);
    let end = Instant::now();
    for frame in 1..100 {
        let at = end - Duration::from_millis(17 * (100 - u64::from(frame)));
        s.record_link_sent_at(frame, 75, 78_000, at);
    }
    s
}

#[test]
fn the_first_lost_picture_moves_bits_to_parity_and_the_wire_stays_as_it_was() {
    let s = burst_session(true);
    let before = s.encoder_bitrate(false);
    let average = before as usize * 125 / 60;
    assert_eq!(s.video_fec_percent(false, average), 20);
    assert!(!s.fec_raised());

    // 30 of 100 packets missing.
    s.record_fec_status(&report(90, 20, 70, 30));
    assert!(s.fec_raised());
    // Pacing and the controllers go on budgeting with the ordinary share.
    assert_eq!(s.fec_percent(), 20);
    let raised = s.encoder_bitrate(false);
    assert_eq!(raised, before * 120 / 180);
    // A picture of the new size carries all of it, on no more packets than before.
    let packets = |payload: usize, percent| picture_packets(s.fec_shards(payload), percent, 0);
    let small = raised as usize * 125 / 60;
    let percent = s.video_fec_percent(false, small);
    assert!(percent >= 70, "{percent}");
    assert!(packets(small, percent) <= 75);
    // One the encoder made before it heard of the raise keeps its ordinary parity.
    assert_eq!(s.video_fec_percent(false, average), 20);
    // A repair may use two average pictures, as without a raise, and a keyframe past that
    // keeps what it had.
    let percent = s.video_fec_percent(true, 3 * small / 2);
    assert!(percent >= 70, "{percent}");
    assert_eq!(s.video_fec_percent(true, 6 * average), 20);

    // It ends by itself.
    assert_eq!(s.tick_fec(Instant::now() + HOLD), None);
    assert!(!s.fec_raised());
    assert_eq!(s.encoder_bitrate(false), before);
    assert_eq!(s.video_fec_percent(false, small), 20);
}

/// A calm stream has no large pictures to take bits from: its pictures keep their size and get
/// no more parity than keeps the wire where it was.
#[test]
fn a_calm_stream_does_not_grow() {
    let s = burst_session(true);
    for frame in 100..400 {
        s.record_link_sent(frame, 12, 12_500);
    }
    s.record_fec_status(&report(90, 20, 70, 30));
    assert!(s.fec_raised());
    let payload = 10 * 1_000;
    let percent = s.video_fec_percent(false, payload);
    assert!(picture_packets(s.fec_shards(payload), percent, 0) <= 13);
}

#[test]
fn a_raise_comes_off_a_controllers_cut_as_well() {
    let s = burst_session(true);
    // The link controller cut 30 to 12 Mbps.
    s.store_limited(30_000, 12_000, Some(30_000));
    let cut = s.encoder_bitrate(false);
    s.record_fec_status(&report(90, 20, 70, 30));
    let raised = u64::from(s.encoder_bitrate(false));
    assert!(raised * 180 <= u64::from(cut) * 120, "{raised} of {cut}");
}

/// Three lost pictures cut the bitrate of a link that is too full. With the raise the second and
/// third arrive after all, and the cut comes all the same.
#[test]
fn a_block_only_the_raise_saved_still_counts_as_lost() {
    let cut = |later: [u8; 2]| {
        let s = burst_session(true);
        s.record_fec_status(&report(90, 20, 70, 30));
        for (frame, holes) in [91, 92].into_iter().zip(later) {
            s.record_fec_status(&report(frame, 80, 100, u16::from(holes)));
        }
        let at = Instant::now() + Duration::from_millis(200);
        s.tick_link_rate(at, Duration::from_millis(10))
    };
    // Rebuilt from 100 of 180 with 40 holes: 20 % parity would have lost it.
    assert!(cut([40, 40]).is_some_and(|(from, to)| to < from));
    // Few holes are what ordinary parity is there for.
    assert_eq!(cut([40, 10]), None);

    let s = burst_session(true);
    s.record_fec_status(&report(90, 20, 70, 30));
    let saved = rubylight_wire::fec_status::Status::parse(&report(91, 80, 100, 40)).unwrap();
    assert!(s.burst_saved(&saved, 0.0, Instant::now()));
    // As many as this path delivers late anyway are no loss.
    assert!(!s.burst_saved(&saved, 0.2, Instant::now()));
}

/// Three lost pictures slow a send pace that is too fast for the client's port, which ends that
/// loss. A raise after the first would keep the second and third from being lost, not the cause.
#[test]
fn nothing_is_raised_before_the_send_pace_has_been_slowed() {
    let s = burst_session(true);
    s.configure_keyframe_loss(true);
    s.record_fec_status(&report(90, 20, 70, 30));
    s.record_fec_status(&report(91, 20, 70, 30));
    assert!(!s.fec_raised());
    assert!(!s.keyframe_loss.lock().unwrap().latched());
    // The third slows the pace; from here on the raise is what helps.
    s.record_fec_status(&report(92, 20, 70, 30));
    assert!(s.keyframe_loss.lock().unwrap().latched());
    assert!(s.fec_raised());
}

#[test]
fn who_gets_no_raise() {
    use butterpollo_media_policy::extensions::FecChoice;
    // An encoder that answers a new rate with a keyframe.
    let s = burst_session(false);
    s.record_fec_status(&report(90, 20, 70, 30));
    assert!(!s.fec_raised());
    // One that takes over from an encoder that did not, in the middle of a raise.
    let s = burst_session(true);
    s.record_fec_status(&report(90, 20, 70, 30));
    assert!(s.fec_raised());
    s.set_rate_in_place(false);
    assert!(!s.fec_raised());
    // A share the device chose, and bitrate adaptation turned off.
    let s = burst_session(true);
    s.configure_fec_choice(FecChoice::Fixed(10), 20, 50);
    s.configure_host_adaptive_fec(true);
    s.record_fec_status(&report(90, 10, 70, 30));
    assert!(!s.fec_raised());
    let s = burst_session(true);
    s.configure_host_adaptive_fec(false);
    s.record_fec_status(&report(90, 20, 70, 30));
    assert!(!s.fec_raised());
    // Error correction whose packets the size limit does not count.
    let s = burst_session(true);
    let mut wide = s.config.clone();
    wide.fec_gf16 = true;
    let s = Session::new(launch("wide", Role::Stream), wide);
    s.configure_fec(20);
    s.configure_host_adaptive_fec(true);
    s.set_rate_in_place(true);
    s.stats.video_frame.store(100, Ordering::Release);
    s.record_fec_status(&report(90, 20, 70, 30));
    assert!(!s.fec_raised());
    // A picture the host itself gave up.
    let s = burst_session(true);
    s.keyframe_abandoned(90);
    s.record_fec_status(&report(90, 20, 70, 30));
    assert!(!s.fec_raised());
}
