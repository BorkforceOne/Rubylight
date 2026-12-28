//! Fixed packet pacing with a constrained receive socket (#291, #339).
use super::*;

fn reported_packetizer() -> VideoPacketizer {
    VideoPacketizer {
        fec_percent: 5,
        key: None,
        ..pacing_packetizer()
    }
}

#[test]
fn a_fixed_limit_protects_large_pictures_and_keeps_normal_ones_fast() {
    // The wired 1440p60 run reported no Ethernet speed. Its 256 KiB grant
    // allows 192 KiB per drain window including parity and headers.
    let fixture = crate::state::test_support::Fixture::new();
    let period = Duration::from_nanos(16_666_666);
    let peer = "127.0.0.1:47998".parse().unwrap();
    let route = Link {
        bps: 1_000_000_000,
        ..Default::default()
    };
    let packetizer = reported_packetizer();
    let bitrate = 29_388;
    let now = Instant::now();
    for (kib, limit, ordinary, large, target) in [
        (256, 200_000, 200_000_000, 98_304_000, 171_082),
        (256, 80_000, 80_000_000, 80_000_000, 171_082),
        (256, 0, 98_304_000, 98_304_000, 171_082),
        (1024, 200_000, 200_000_000, 200_000_000, 489_799),
        (0, 200_000, 200_000_000, 200_000_000, 489_799),
    ] {
        let session = Session::new(
            fixture.launch(fixture.client(0), Role::Stream),
            butterpollo_media_policy::rtsp::Negotiated {
                codec: 1,
                bitrate_kbps: bitrate,
                client_recv_buf_kib: kib,
                ..Default::default()
            },
        );
        session.configure_fec(5);
        let config = Config::parse(&format!("packet_pacing={limit}")).unwrap();
        session.configure_keyframe_loss(configure(&session, &config));
        let pacing = PacingConfig::from_config(&config, false);
        assert_eq!(
            recovery_target(&session, pacing, &packetizer, period, peer, route, bitrate),
            target,
        );
        let wire_bytes = |payload| {
            network_pacing::frame_wire_bytes(
                &packetizer,
                payload,
                network_pacing::overhead(false),
                false,
                butterpollo_media_policy::pyrowave::BASE_FRAME_HEADER_BYTES,
            )
        };
        let repair = wire_bytes(180 * 1024);
        assert!(repair > 192 * 1024, "headers and parity tip it over");
        let mut pacer = network_pacing::Pacer::new(now);
        let mut receiver = network_pacing::RecvBurst::new(kib, now);
        for (frame, idr, wire, expected) in [
            (1, true, Some(223 * 1024), large),
            (2, false, Some(60 * 1024), ordinary),
            (3, false, Some(128 * 1024), ordinary),
            (4, true, Some(346_390), large),
            (6, true, Some(275_638), large),
            (7, false, Some(repair), large),
            (8, false, Some(128 * 1024 + 1), large),
            (9, false, None, large),           // Already streaming in slices.
            (10, true, Some(160_666), large),  // Rollover in the 8.1.6 run.
            (11, false, Some(160_666), large), // Reference repair of the same size.
            (12, false, Some(160_666), large), // An ordinary picture can finish faster.
            (3836, true, Some(297_748), large),
            (30_001, true, Some(295 * 1024), large),
            (30_002, false, Some(55 * 1024), ordinary),
            (30_003, true, Some(wire_bytes(target as usize)), large),
        ] {
            let after_invalidation = matches!(frame, 7 | 11);
            let pace = if idr || after_invalidation {
                recovery_pace_with(&session, pacing, &packetizer, period, peer, route)
            } else {
                pace_with(&session, pacing, &packetizer, period, peer, route)
            };
            let picture = picture_pace(
                &session,
                pace,
                idr || after_invalidation,
                wire,
                (frame, idr),
                now,
                &mut receiver,
                &mut pacer,
            );
            assert_eq!(picture.bps, expected, "{kib} KiB at {limit}, frame {frame}");
            assert_eq!(
                picture.tail.is_some(),
                kib == 256 && limit == 200_000 && matches!(frame, 8 | 12),
                "{kib} KiB at {limit}, frame {frame}"
            );
        }
    }
}

#[test]
fn ordinary_and_recovery_pictures_share_the_fixed_receive_window() {
    const FIXED: u64 = 200_000_000;
    const CAP: u64 = 98_304_000;
    const PACKET: usize = 1408;
    const WIRE: u64 = (PACKET + 66) as u64;
    let fixture = crate::state::test_support::Fixture::new();
    let session = Session::new(
        fixture.launch(fixture.client(0), Role::Stream),
        butterpollo_media_policy::rtsp::Negotiated {
            codec: 1,
            bitrate_kbps: 29_388,
            client_recv_buf_kib: 256,
            ..Default::default()
        },
    );
    session.configure_fec(5);
    let config = Config::parse("packet_pacing=200000").unwrap();
    session.configure_keyframe_loss(configure(&session, &config));
    let pacing = PacingConfig::from_config(&config, false);
    let period = Duration::from_nanos(16_666_666);
    let peer = "127.0.0.1:47998".parse().unwrap();
    let route = Link {
        bps: 1_000_000_000,
        ..Default::default()
    };
    let packetizer = reported_packetizer();
    let start = Instant::now();
    let mut pacer = network_pacing::Pacer::new(start);
    let mut receiver = network_pacing::RecvBurst::new(256, start);
    // Each 83-packet picture is just under 120 KiB. It fits alone, but a
    // pair exceeds the 192 KiB allowance even when one picture is an IDR.
    for (frame, ready_ms, idr, packets, expected) in [
        (1, 0, false, 83, FIXED),
        (2, 8, false, 83, CAP),
        (3, 40, false, 83, FIXED),
        (4, 48, true, 83, CAP),
        (5, 80, true, 83, FIXED),
        (6, 88, false, 83, CAP),
        (7, 120, true, 235, CAP), // The 346,390-byte IDR in #291.
        (8, 170, false, 40, FIXED),
        (9, 186, false, 40, FIXED),
        (10, 220, false, 109, CAP),
        (11, 228, true, 109, CAP),
        (12, 270, false, 109, CAP), // The socket refuses one packet in the prefix.
        // At 120 Hz a batch of the first picture is still in the window when
        // the third arrives, but expires by the time the second is paid for.
        (13, 320, false, 33, FIXED),
        (14, 328, false, 91, CAP),
        (15, 337, false, 42, FIXED),
        (16, 370, false, 33, FIXED),
        (17, 378, false, 91, CAP),
        (18, 387, true, 42, FIXED), // A small IDR can also fit after the wait.
    ] {
        let pace = if idr {
            recovery_pace_with(&session, pacing, &packetizer, period, peer, route)
        } else {
            pace_with(&session, pacing, &packetizer, period, peer, route)
        };
        let ready = start + Duration::from_millis(ready_ms);
        let mut picture = picture_pace(
            &session,
            pace,
            idr,
            Some(packets as u64 * WIRE),
            (frame, idr),
            ready,
            &mut receiver,
            &mut pacer,
        );
        assert_eq!(picture.bps, expected, "frame {frame}");
        assert_eq!(picture.receiver_limited, expected == CAP);
        assert_eq!(picture.capped_bps, (expected == FIXED).then_some(CAP));
        if expected == CAP && packets == 83 {
            assert!(pacer.due() > ready, "a capped picture waits out the burst");
        }
        let limit = network_pacing::startup_batch_payload_limit_for_period(
            frame,
            picture.bps,
            PACKET,
            false,
            network_pacing::recv_buf_batch_cap(256, 64 * 1024),
            period,
        ) / PACKET;
        let mut left = packets;
        let mut window_bytes = 0;
        if frame == 11 {
            assert!(pacer.due() >= start + Duration::from_millis(232));
        }
        if frame == 12 {
            let mut small_packets = picture;
            small_packets.after_batch(&mut receiver, &pacer, 1024, 66, 8, 8);
            assert!(small_packets.tail.is_none());
        }
        if matches!(frame, 15 | 18) {
            assert!(
                pacer.due() > ready,
                "the faster finish still owes pacing time"
            );
        }
        while left > 0 {
            let at = ready.max(pacer.due());
            let n = left.min(limit);
            let sent = n - usize::from(frame == 12 && left == packets);
            pacer.sent(at, sent * PACKET, sent, false, picture.bps);
            receiver.sent(at, sent * PACKET, sent, false, picture.capped_bps);
            picture.after_batch(&mut receiver, &pacer, PACKET, 66, n, sent);
            if at < ready + network_pacing::RECV_BUF_DRAIN_WINDOW {
                window_bytes += sent as u64 * WIRE;
            }
            left -= n;
        }
        assert_eq!(picture.opening_bps(), expected);
        if matches!(frame, 10 | 14 | 17) {
            assert_eq!(picture.bps, FIXED);
            assert!(pacer.due() < ready + Duration::from_millis(9));
        } else {
            assert_eq!(picture.bps, expected);
        }
        if packets == 235 {
            // A receiver stalled for one window previously had to absorb
            // this entire frame. Spreading it costs extra wire time.
            assert!(window_bytes < 256 * 1024);
            assert!(pacer.due() > ready + network_pacing::RECV_BUF_DRAIN_WINDOW);
        }
    }
}
