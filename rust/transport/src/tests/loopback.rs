//! Loopback pacing measurement with the video sender's batch and timer.
use crate::{Batch, ReplySocket, Timer, configure_udp};
use std::net::UdpSocket;
use std::time::{Duration, Instant};

#[test]
#[ignore = "release measurement: sends 80 and 300 Mbit/s for five seconds each"]
fn paced_video() -> anyhow::Result<()> {
    const SIZE: usize = 1200;
    const BURST: usize = 8;
    for rate in [80, 300] {
        let rx = UdpSocket::bind("127.0.0.1:0")?;
        let tx = ReplySocket::bind("127.0.0.1:0")?;
        configure_udp(&tx)?;
        tx.set_nonblocking(true)?;
        let peer = rx.local_addr()?;
        rx.set_read_timeout(Some(Duration::from_millis(500)))?;
        let recv = socket2::SockRef::from(&rx);
        recv.set_recv_buffer_size(1 << 20)?;
        let buffers = (
            socket2::SockRef::from(&*tx).send_buffer_size()?,
            recv.recv_buffer_size()?,
        );
        let count = rate * 5_000_000 / (8 * SIZE * BURST);
        let period = Duration::from_secs_f64((8 * SIZE * BURST) as f64 / (rate * 1_000_000) as f64);
        let reader = std::thread::spawn(move || -> std::io::Result<_> {
            let mut seen = vec![None; count];
            let mut packet = [0; SIZE];
            let mut packets = 0;
            while packets < count * BURST {
                match rx.recv(&mut packet) {
                    Ok(SIZE) => {
                        let n = u32::from_be_bytes(packet[..4].try_into().unwrap()) as usize;
                        if n < count * BURST {
                            seen[n / BURST].get_or_insert_with(Instant::now);
                            packets += 1;
                        }
                    }
                    Ok(_) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        break;
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok((packets, seen))
        });
        let mut batch = Batch::default();
        let timer = Timer::new()?;
        let mut slab = [0; SIZE * BURST];
        let began = Instant::now();
        for n in 0..count {
            for (i, packet) in slab.as_chunks_mut::<SIZE>().0.iter_mut().enumerate() {
                packet[..4].copy_from_slice(&((n * BURST + i) as u32).to_be_bytes());
            }
            timer.until(began + period * n as u32);
            batch.send_slab(&tx, &slab, SIZE, BURST, peer)?;
        }
        let elapsed = began.elapsed().as_secs_f64();
        let (packets, seen) = reader.join().unwrap()?;
        let mut jitter: Vec<_> = seen
            .windows(2)
            .filter_map(|pair| {
                Some(
                    pair[1]?
                        .saturating_duration_since(pair[0]?)
                        .abs_diff(period)
                        .as_micros(),
                )
            })
            .collect();
        jitter.sort_unstable();
        assert!(!jitter.is_empty());
        let p = |pct: usize| jitter[(jitter.len() - 1) * pct / 100];
        println!(
            "target={rate} Mbit/s actual={:.2} buffers={buffers:?} packets={packets} loss={} send_drops={} calls={} burst_jitter_us p50={} p95={} p99={} max={}",
            (packets * SIZE * 8) as f64 / elapsed / 1e6,
            count * BURST - packets,
            batch.dropped,
            batch.system_calls,
            p(50),
            p(95),
            p(99),
            p(100)
        );
    }
    Ok(())
}
