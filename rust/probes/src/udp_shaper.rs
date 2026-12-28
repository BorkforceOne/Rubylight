//! A loopback bottleneck for stream tests: relays a host's RTSP (TCP) and its
//! video, control and audio ports (UDP) from one loopback address to another,
//! and drains the host-to-client direction of shaped ports at a fixed link
//! rate through a bounded drop-tail queue, as a slow switch port does.
//!
//! The client connects to LISTEN (for example 127.0.0.2); the relay connects to
//! the host at UPSTREAM (127.0.0.1) from that address, so the host sees the
//! same IP for pairing, RTSP and UDP. A packet is admitted when the bytes still
//! queued or on the wire plus its own fit the queue, and leaves when the link
//! has serialized it; each datagram counts its Ethernet, IP and UDP framing.
//! Every 250 ms the counters are written to STATS as JSON.
//!
//! Usage:
//!   udp_shaper [--loss PERCENT[:SECONDS]] [--loss-up PERCENT] [--gaps MIN_MS-MAX_MS:PER_MINUTE | --gaps FILE.csv]
//!              [--steps FILE.csv] LISTEN UPSTREAM RATE_KBPS QUEUE_BYTES STATS PORT[:shape|:tcp]...
//!   udp_shaper --selftest [RATE_KBPS]
//! RATE_KBPS 0 relays without shaping (the control). `--loss` drops that share
//! of the shaped ports' datagrams at random (a fixed pattern), with or without
//! a rate: loss with no bottleneck behind it. With SECONDS the loss stops that
//! long after the port's first datagram: a path that heals mid-stream.
//! `--loss-up` drops a share of what the client sends, on every UDP port.
//! `--gaps` silences all UDP ports together, both ways, as a radio that hears
//! nothing does: at fixed pseudo-random times, or the `start_ms,length_ms` rows
//! of a recording, repeated from its end. They count from the relay's start.
//! `--steps` writes, for each port without a rate and each tenth of a second, the longest time
//! between two datagrams from the host, between two passed on, and from the one to the other.
//! UPSTREAM may be another PC: the relay then runs beside the client, and the
//! host sees the client's own address.
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::VecDeque,
    io::{ErrorKind, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// Ethernet preamble, header, FCS and gap plus IPv4 and UDP, beyond the payload.
const OVERHEAD: u64 = 66;

/// The link: a FIFO that holds at most `capacity` wire bytes, serialized at `bps`.
struct Link {
    bps: u64,
    capacity: u64,
    free_at: Option<Instant>,
}

impl Link {
    fn new(bps: u64, capacity: u64) -> Self {
        Self {
            bps,
            capacity,
            free_at: None,
        }
    }
    fn wire_time(&self, bytes: u64) -> Duration {
        Duration::from_nanos(bytes.saturating_mul(8_000_000_000) / self.bps.max(1))
    }
    /// Wire bytes queued or still being serialized at `now`.
    fn backlog(&self, now: Instant) -> u64 {
        let left = self
            .free_at
            .map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
        (left.as_nanos() * u128::from(self.bps) / 8_000_000_000) as u64
    }
    /// When the datagram has crossed the link, or None when the queue is full.
    fn offer(&mut self, now: Instant, payload: usize) -> Option<Instant> {
        let wire = payload as u64 + OVERHEAD;
        if self.backlog(now) + wire > self.capacity {
            return None;
        }
        let start = self.free_at.map_or(now, |at| at.max(now));
        let done = start + self.wire_time(wire);
        self.free_at = Some(done);
        Some(done)
    }
}

#[derive(Default)]
struct Counters {
    packets_in: AtomicU64,
    bytes_in: AtomicU64,
    packets_dropped: AtomicU64,
    bytes_dropped: AtomicU64,
    packets_out: AtomicU64,
    bytes_out: AtomicU64,
    max_backlog: AtomicU64,
    /// Sum of each forwarded packet's time in the queue and on the link.
    delay_us: AtomicU64,
    max_delay_us: AtomicU64,
    /// Drop events separated by at least 2 ms of admitted traffic.
    drop_bursts: AtomicU64,
    /// Datagrams dropped at random (`--loss`), before the queue.
    packets_lost_random: AtomicU64,
    /// Datagrams from the host that met a gap (`--gaps`).
    packets_lost_gap: AtomicU64,
    /// Datagrams from the client, and those lost to `--loss-up` or a gap.
    up_in: AtomicU64,
    up_lost: AtomicU64,
}

/// Independent random loss of `ppm` datagrams per million, as a lossy cable
/// or a busy NIC loses them; a fixed seed repeats the same pattern.
#[derive(Clone)]
struct RandomLoss {
    ppm: u64,
    state: u64,
    /// Loss stops this long after the first datagram (`--loss PERCENT:SECONDS`).
    window: Option<Duration>,
    first: Option<Instant>,
}

impl RandomLoss {
    fn new(ppm: u64, window: Option<Duration>) -> Self {
        Self {
            ppm,
            state: 0x9e37_79b9_7f4a_7c15,
            window,
            first: None,
        }
    }
    fn drop(&mut self) -> bool {
        self.drop_at(Instant::now())
    }
    fn drop_at(&mut self, now: Instant) -> bool {
        if self.ppm == 0 {
            return false;
        }
        if let Some(window) = self.window {
            let first = *self.first.get_or_insert(now);
            if now.saturating_duration_since(first) >= window {
                return false;
            }
        }
        self.next() % 1_000_000 < self.ppm
    }
    /// xorshift64*
    fn next(&mut self) -> u64 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        self.state.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

/// Times in which nothing gets through in either direction, on any port.
#[derive(Debug, Default)]
struct Gaps {
    /// Start and end of each, in microseconds, in order and apart.
    at: Vec<(u64, u64)>,
    /// They repeat after this many microseconds.
    cycle: u64,
}

impl Gaps {
    /// `per_minute` gaps of `shortest` to `longest` milliseconds over ten minutes: one in each
    /// equal share of the time, somewhere in it. The same numbers give the same gaps.
    fn random(shortest: f64, longest: f64, per_minute: f64) -> Result<Self> {
        ensure!(
            0. < shortest && shortest <= longest && per_minute > 0.,
            "--gaps needs 0 < MIN <= MAX and a rate above 0"
        );
        let share = 60e6 / per_minute;
        ensure!(
            longest * 1000. < share,
            "--gaps would leave no time between them"
        );
        let mut random = RandomLoss::new(1, None);
        let mut unit = || (random.next() >> 11) as f64 / (1u64 << 53) as f64;
        let count = (per_minute * 10.).ceil() as u64;
        let at = (0..count)
            .map(|i| {
                let length = (shortest + (longest - shortest) * unit()) * 1000.;
                let start = i as f64 * share + (share - length) * unit();
                (start as u64, (start + length) as u64)
            })
            .collect();
        Ok(Self {
            at,
            cycle: (count as f64 * share) as u64,
        })
    }
    /// The rows of a recording, `start_ms,length_ms`; a line that starts with a letter is a header.
    fn recorded(text: &str) -> Result<Self> {
        let mut at: Vec<(u64, u64)> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with(|c: char| c.is_ascii_alphabetic() || c == '#') {
                continue;
            }
            let (start, length) = line
                .split_once(',')
                .with_context(|| format!("gap row without a comma: {line}"))?;
            let (start, length): (f64, f64) = (start.trim().parse()?, length.trim().parse()?);
            let (start, end) = ((start * 1000.) as u64, ((start + length) * 1000.) as u64);
            ensure!(
                length > 0. && at.last().is_none_or(|last| last.1 < start),
                "gaps must be in order and apart: {line}"
            );
            at.push((start, end));
        }
        let cycle = at.last().context("the recording has no gap")?.1 + 1_000_000;
        Ok(Self { at, cycle })
    }
    fn parse(spec: &str) -> Result<Self> {
        if let Some((lengths, per_minute)) = spec.rsplit_once(':')
            && let Some((shortest, longest)) = lengths.split_once('-')
            && let (Ok(a), Ok(b), Ok(n)) = (shortest.parse(), longest.parse(), per_minute.parse())
        {
            return Self::random(a, b, n);
        }
        Self::recorded(&std::fs::read_to_string(spec).with_context(|| format!("--gaps {spec}"))?)
    }
    fn silent(&self, elapsed: Duration) -> bool {
        if self.cycle == 0 {
            return false;
        }
        let now = elapsed.as_micros() as u64 % self.cycle;
        let next = self.at.partition_point(|&(start, _)| start <= now);
        next > 0 && now < self.at[next - 1].1
    }
}

/// What every port of the relay shares.
#[derive(Clone)]
struct Air {
    gaps: Arc<Gaps>,
    started: Instant,
    /// Share of the client's datagrams lost, per million.
    up_ppm: u64,
    /// Rows for `--steps`, kept here until the statistics thread takes them.
    steps: Option<Arc<Mutex<Vec<Step>>>>,
}

impl Air {
    fn quiet() -> Self {
        Self {
            gaps: Arc::default(),
            started: Instant::now(),
            up_ppm: 0,
            steps: None,
        }
    }
    fn silent(&self) -> bool {
        self.gaps.silent(self.started.elapsed())
    }
}

/// The longest waits of one port within one tenth of a second, in microseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    port: u16,
    /// Tenths of a second since the relay's start.
    tenth: u128,
    came_us: u128,
    left_us: u128,
    held_us: u128,
}

/// Finds a port's steps as its datagrams pass.
struct Stepper {
    now: Step,
    started: Instant,
    last: Option<(Instant, Instant)>,
}

impl Stepper {
    fn new(port: u16, started: Instant) -> Self {
        let now = Step {
            port,
            tenth: 0,
            came_us: 0,
            left_us: 0,
            held_us: 0,
        };
        Self {
            now,
            started,
            last: None,
        }
    }
    /// A datagram that came and left at these times; gives the step that ended before it.
    fn passed(&mut self, came: Instant, left: Instant) -> Option<Step> {
        let tenth = came.duration_since(self.started).as_millis() / 100;
        let done = (tenth != self.now.tenth).then(|| self.now.clone());
        if done.is_some() {
            self.now = Self::new(self.now.port, self.started).now;
            self.now.tenth = tenth;
        }
        let (last_came, last_left) = self.last.replace((came, left)).unwrap_or((came, left));
        let step = &mut self.now;
        step.came_us = step.came_us.max((came - last_came).as_micros());
        step.left_us = step.left_us.max((left - last_left).as_micros());
        step.held_us = step.held_us.max((left - came).as_micros());
        done
    }
}

impl Counters {
    fn json(&self) -> serde_json::Value {
        let get = |value: &AtomicU64| value.load(Ordering::Relaxed);
        let out = get(&self.packets_out);
        serde_json::json!({
            "packets_in": get(&self.packets_in),
            "bytes_in": get(&self.bytes_in),
            "packets_dropped": get(&self.packets_dropped),
            "bytes_dropped": get(&self.bytes_dropped),
            "packets_out": out,
            "bytes_out": get(&self.bytes_out),
            "max_backlog_bytes": get(&self.max_backlog),
            "mean_delay_ms": if out > 0 { get(&self.delay_us) as f64 / out as f64 / 1000. } else { 0. },
            "max_delay_ms": get(&self.max_delay_us) as f64 / 1000.,
            "drop_bursts": get(&self.drop_bursts),
            "packets_lost_random": get(&self.packets_lost_random),
            "packets_lost_gap": get(&self.packets_lost_gap),
            "up_in": get(&self.up_in),
            "up_lost": get(&self.up_lost),
        })
    }
}

fn udp(address: SocketAddr) -> Result<UdpSocket> {
    let socket = UdpSocket::bind(address).with_context(|| format!("bind {address}"))?;
    #[cfg(windows)]
    butterpollo_win_io::net::configure_udp(&socket)?;
    socket2::SockRef::from(&socket).set_recv_buffer_size(16 << 20)?;
    Ok(socket)
}

fn ignorable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::ConnectionReset | ErrorKind::TimedOut | ErrorKind::WouldBlock
    )
}

/// Client to host, unshaped: pings, control and input are small.
fn upward(
    listen: Arc<UdpSocket>,
    upstream: Arc<UdpSocket>,
    client: Arc<Mutex<Option<SocketAddr>>>,
    counters: Arc<Counters>,
    air: Air,
) {
    let mut buffer = vec![0; 65536];
    let mut loss = RandomLoss::new(air.up_ppm, None);
    loop {
        match listen.recv_from(&mut buffer) {
            Ok((n, from)) => {
                *client.lock().unwrap() = Some(from);
                counters.up_in.fetch_add(1, Ordering::Relaxed);
                if air.silent() || loss.drop() {
                    counters.up_lost.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let _ = upstream.send(&buffer[..n]);
            }
            Err(error) if ignorable(&error) => {}
            Err(error) => {
                eprintln!("relay {}: {error}", listen.local_addr().unwrap());
                return;
            }
        }
    }
}

fn downward_plain(
    listen: Arc<UdpSocket>,
    upstream: Arc<UdpSocket>,
    client: Arc<Mutex<Option<SocketAddr>>>,
    counters: Arc<Counters>,
    mut loss: RandomLoss,
    air: Air,
) {
    let mut buffer = vec![0; 65536];
    let port = listen.local_addr().map_or(0, |address| address.port());
    let mut stepper = Stepper::new(port, air.started);
    loop {
        match upstream.recv(&mut buffer) {
            Ok(n) => {
                let came = Instant::now();
                counters.packets_in.fetch_add(1, Ordering::Relaxed);
                counters.bytes_in.fetch_add(n as u64, Ordering::Relaxed);
                if air.silent() {
                    counters.packets_lost_gap.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if loss.drop() {
                    counters.packets_lost_random.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let to = *client.lock().unwrap();
                if let Some(to) = to
                    && listen.send_to(&buffer[..n], to).is_ok()
                {
                    counters.packets_out.fetch_add(1, Ordering::Relaxed);
                    counters.bytes_out.fetch_add(n as u64, Ordering::Relaxed);
                    if let Some(steps) = &air.steps
                        && let Some(step) = stepper.passed(came, Instant::now())
                    {
                        steps.lock().unwrap().push(step);
                    }
                }
            }
            Err(error) if ignorable(&error) => {}
            Err(error) => {
                eprintln!("relay {}: {error}", upstream.local_addr().unwrap());
                return;
            }
        }
    }
}

/// Host to client through the link. Spins while packets are queued, so that
/// arrivals are stamped and departures sent within microseconds.
fn downward_shaped(
    listen: Arc<UdpSocket>,
    upstream: Arc<UdpSocket>,
    client: Arc<Mutex<Option<SocketAddr>>>,
    counters: Arc<Counters>,
    mut link: Link,
    mut loss: RandomLoss,
    air: Air,
) -> Result<()> {
    // A switch port is never descheduled: keep the link's clock ahead of
    // builds and other load on the test machine.
    #[cfg(windows)]
    let _priority = butterpollo_win_graphics::capture::Priority::new();
    let mut buffer = vec![0; 65536];
    let mut queue: VecDeque<(Instant, Instant, Vec<u8>)> = VecDeque::new();
    let mut last_drop: Option<Instant> = None;
    let mut last_admit = Instant::now();
    let mut blocking = false;
    loop {
        if queue.is_empty() != blocking {
            blocking = queue.is_empty();
            upstream.set_nonblocking(!blocking)?;
            if blocking {
                upstream.set_read_timeout(Some(Duration::from_millis(50)))?;
            }
        }
        match upstream.recv(&mut buffer) {
            Ok(n) => {
                let now = Instant::now();
                counters.packets_in.fetch_add(1, Ordering::Relaxed);
                counters.bytes_in.fetch_add(n as u64, Ordering::Relaxed);
                if air.silent() {
                    counters.packets_lost_gap.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                if loss.drop() {
                    counters.packets_lost_random.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                match link.offer(now, n) {
                    Some(leaves) => {
                        counters
                            .max_backlog
                            .fetch_max(link.backlog(now), Ordering::Relaxed);
                        queue.push_back((now, leaves, buffer[..n].to_vec()));
                        last_admit = now;
                    }
                    None => {
                        counters.packets_dropped.fetch_add(1, Ordering::Relaxed);
                        counters
                            .bytes_dropped
                            .fetch_add(n as u64, Ordering::Relaxed);
                        if last_drop.is_none_or(|at| last_admit > at + Duration::from_millis(2)) {
                            counters.drop_bursts.fetch_add(1, Ordering::Relaxed);
                        }
                        last_drop = Some(now);
                    }
                }
                // Stamp every waiting arrival before sending.
                continue;
            }
            Err(error) if ignorable(&error) => {}
            Err(error) => return Err(error.into()),
        }
        let now = Instant::now();
        while queue.front().is_some_and(|(_, leaves, _)| *leaves <= now) {
            let (arrived, _, packet) = queue.pop_front().unwrap();
            let to = *client.lock().unwrap();
            if let Some(to) = to
                && listen.send_to(&packet, to).is_ok()
            {
                let delay = now.saturating_duration_since(arrived).as_micros() as u64;
                counters.packets_out.fetch_add(1, Ordering::Relaxed);
                counters
                    .bytes_out
                    .fetch_add(packet.len() as u64, Ordering::Relaxed);
                counters.delay_us.fetch_add(delay, Ordering::Relaxed);
                counters.max_delay_us.fetch_max(delay, Ordering::Relaxed);
            }
        }
        if !queue.is_empty() {
            std::hint::spin_loop();
        }
    }
}

fn copy(mut from: TcpStream, mut to: TcpStream) {
    let _ = std::io::copy(&mut from, &mut to);
    let _ = to.shutdown(std::net::Shutdown::Write);
}

fn tcp(listen: SocketAddr, upstream: SocketAddr) -> Result<()> {
    let listener = TcpListener::bind(listen).with_context(|| format!("bind {listen}"))?;
    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let Ok(host) = TcpStream::connect(upstream) else {
                continue;
            };
            let _ = (client.set_nodelay(true), host.set_nodelay(true));
            let (Ok(client_reader), Ok(host_reader)) = (client.try_clone(), host.try_clone())
            else {
                continue;
            };
            thread::spawn(move || copy(client_reader, host));
            thread::spawn(move || copy(host_reader, client));
        }
    });
    Ok(())
}

struct Relay {
    ports: Vec<(u16, bool, Arc<Counters>)>,
}

/// `bps` and `capacity` make the link, `loss` is the random loss in ppm and the window it keeps to.
fn relay(
    (listen, upstream): (IpAddr, IpAddr),
    (bps, capacity): (u64, u64),
    (loss_ppm, loss_window): (u64, Option<Duration>),
    air: &Air,
    ports: &[String],
) -> Result<Relay> {
    let mut relay = Relay { ports: Vec::new() };
    for spec in ports {
        let (port, kind) = spec.split_once(':').unwrap_or((spec, "udp"));
        let port: u16 = port.parse().with_context(|| format!("port {spec}"))?;
        if kind == "tcp" {
            tcp((listen, port).into(), (upstream, port).into())?;
            continue;
        }
        ensure!(
            matches!(kind, "udp" | "shape"),
            "port kind must be udp, shape or tcp: {spec}"
        );
        let shaped = kind == "shape" && bps > 0;
        // Random loss applies to shaped ports, with or without a rate.
        let loss = RandomLoss::new(if kind == "shape" { loss_ppm } else { 0 }, loss_window);
        let listen_socket = Arc::new(udp((listen, port).into())?);
        // On loopback the host sees the address it was reached at; another PC needs this one's own.
        let from: IpAddr = match upstream {
            IpAddr::V4(ip) if !ip.is_loopback() => std::net::Ipv4Addr::UNSPECIFIED.into(),
            IpAddr::V6(ip) if !ip.is_loopback() => std::net::Ipv6Addr::UNSPECIFIED.into(),
            loopback => loopback,
        };
        let upstream_socket = Arc::new(udp((from, 0).into())?);
        upstream_socket.connect((upstream, port))?;
        let client = Arc::new(Mutex::new(None));
        let counters = Arc::new(Counters::default());
        relay.ports.push((port, shaped, counters.clone()));
        let (l, u, c) = (
            listen_socket.clone(),
            upstream_socket.clone(),
            client.clone(),
        );
        let (up_counters, up_air, air) = (counters.clone(), air.clone(), air.clone());
        thread::spawn(move || upward(l, u, c, up_counters, up_air));
        thread::spawn(move || {
            if shaped {
                if let Err(error) = downward_shaped(
                    listen_socket,
                    upstream_socket,
                    client,
                    counters,
                    Link::new(bps, capacity),
                    loss,
                    air,
                ) {
                    eprintln!("shaped relay {port}: {error:#}");
                }
            } else {
                downward_plain(listen_socket, upstream_socket, client, counters, loss, air);
            }
        });
    }
    Ok(relay)
}

impl Relay {
    fn json(&self, started: Instant, bps: u64, capacity: u64) -> serde_json::Value {
        serde_json::json!({
            "seconds": started.elapsed().as_secs_f64(),
            "rate_bps": bps,
            "queue_bytes": capacity,
            "overhead_bytes": OVERHEAD,
            "ports": self.ports.iter().map(|(port, shaped, counters)| {
                let mut value = counters.json();
                value["port"] = (*port).into();
                value["shaped"] = (*shaped).into();
                value
            }).collect::<Vec<_>>(),
        })
    }
}

/// Accuracy check on loopback: a paced sender, the shaper and a receiver.
/// The link runs at `link_kbps` (100 Mbps by default); the inputs are 0.8 and
/// 2 times the link and the bursts 2.5 ms of it (250 KB at 100 Mbps).
fn selftest(link_kbps: u64) -> Result<()> {
    struct Case {
        name: &'static str,
        input_bps: u64,
        burst_bytes: usize,
        capacity: u64,
    }
    let link_bps = link_kbps * 1000;
    let payload = 1440usize;
    let burst_bytes = (link_bps / 400) as usize;
    let cases = [
        Case {
            name: "steady 0.8 times the link",
            input_bps: link_bps * 4 / 5,
            burst_bytes: 0,
            capacity: 65536,
        },
        Case {
            name: "steady 2 times the link",
            input_bps: link_bps * 2,
            burst_bytes: 0,
            capacity: 65536,
        },
        Case {
            name: "2.5 ms bursts into 16 KiB",
            input_bps: 0,
            burst_bytes,
            capacity: 16384,
        },
        Case {
            name: "2.5 ms bursts into 64 KiB",
            input_bps: 0,
            burst_bytes,
            capacity: 65536,
        },
        Case {
            name: "2.5 ms bursts into 256 KiB",
            input_bps: 0,
            burst_bytes,
            capacity: 262144,
        },
    ];
    let mut failures = 0;
    for case in cases {
        // The relay listens on the host's port number at its own address.
        let host = udp("127.0.0.1:0".parse()?)?;
        let host_port = host.local_addr()?.port();
        let relay = relay(
            ("127.0.0.2".parse()?, "127.0.0.1".parse()?),
            (link_bps, case.capacity),
            (0, None),
            &Air::quiet(),
            &[format!("{host_port}:shape")],
        )?;
        let client = udp("127.0.0.3:0".parse()?)?;
        client.send_to(b"ping", ("127.0.0.2", host_port))?;
        host.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut buffer = vec![0; 65536];
        let (_, upstream) = host
            .recv_from(&mut buffer)
            .context("relay did not forward the ping")?;
        client.set_read_timeout(Some(Duration::from_millis(300)))?;
        let receiver = thread::spawn(move || {
            let mut arrivals = Vec::new();
            let mut buffer = vec![0; 65536];
            while let Ok(n) = client.recv(&mut buffer) {
                arrivals.push((Instant::now(), n));
            }
            arrivals
        });
        let duration = Duration::from_secs(3);
        let started = Instant::now();
        let mut sent = 0u64;
        let mut stamps = Vec::new();
        let packet = vec![0x5a; payload];
        if let Some(nanos) =
            ((payload as u64 + OVERHEAD) * 8_000_000_000).checked_div(case.input_bps)
        {
            let interval = Duration::from_nanos(nanos);
            let mut due = started;
            while started.elapsed() < duration {
                while Instant::now() < due {
                    std::hint::spin_loop();
                }
                host.send_to(&packet, upstream)?;
                stamps.push(Instant::now());
                sent += 1;
                due += interval;
            }
        } else {
            // A keyframe-sized burst every 100 ms, back to back.
            let mut due = started;
            while started.elapsed() < duration {
                while Instant::now() < due {
                    thread::sleep(Duration::from_millis(1));
                }
                for _ in 0..case.burst_bytes.div_ceil(payload) {
                    host.send_to(&packet, upstream)?;
                    stamps.push(Instant::now());
                    sent += 1;
                }
                due += Duration::from_millis(100);
            }
        }
        let arrivals = receiver.join().unwrap();
        let counters = &relay.ports[0].2;
        let get = |value: &AtomicU64| value.load(Ordering::Relaxed);
        let (input, dropped, out) = (
            get(&counters.packets_in),
            get(&counters.packets_dropped),
            get(&counters.packets_out),
        );
        let received = arrivals.len() as u64;
        // Throughput from the first to the last arrival.
        let busy_bps = if let (Some(first), Some(last)) = (arrivals.first(), arrivals.last()) {
            let bytes: u64 = arrivals[1..]
                .iter()
                .map(|(_, n)| *n as u64 + OVERHEAD)
                .sum();
            bytes as f64 * 8. / last.0.duration_since(first.0).as_secs_f64().max(1e-9)
        } else {
            0.
        };
        let mut gaps: Vec<f64> = arrivals
            .windows(2)
            .map(|pair| pair[1].0.duration_since(pair[0].0).as_secs_f64() * 1e6)
            .collect();
        gaps.sort_by(f64::total_cmp);
        let median_gap_us = gaps.get(gaps.len() / 2).copied().unwrap_or(0.);
        let wire_us = (payload as u64 + OVERHEAD) as f64 * 8. / link_bps as f64 * 1e6;
        // The same link fed with the sender's own send times: the relay's
        // admissions may differ only by loopback delivery jitter. A sender
        // that was descheduled and caught up sent a burst the model drops too.
        let mut model = Link::new(link_bps, case.capacity);
        let expected = stamps
            .iter()
            .filter(|at| model.offer(**at, payload).is_some())
            .count() as u64;
        let mut problems = Vec::new();
        if input != sent {
            problems.push(format!("relay saw {input} of {sent} datagrams"));
        }
        if received != out || input != out + dropped {
            problems.push(format!(
                "in {input}, out {out}, dropped {dropped}, received {received}"
            ));
        }

        // Back-to-back departures are the link's own rate. The average over
        // the run (busy_bps) falls short of it whenever the sender stalled.
        if case.input_bps > link_bps && (median_gap_us / wire_us - 1.).abs() > 0.02 {
            problems.push(format!(
                "median spacing {median_gap_us:.1} us, expected {wire_us:.1} us"
            ));
        }
        if out.abs_diff(expected) > (expected / 50).max(2) {
            problems.push(format!("forwarded {out}, expected about {expected}"));
        }
        println!(
            "{}",
            serde_json::json!({
                "case": case.name, "sent": sent, "relay_in": input, "dropped": dropped,
                "forwarded": out, "received": received, "busy_bps": busy_bps.round(),
                "median_gap_us": (median_gap_us * 10.).round() / 10., "link_wire_us": (wire_us * 10.).round() / 10.,
                "expected_forwarded": expected, "max_backlog_bytes": get(&counters.max_backlog),
                "problems": problems,
            })
        );
        failures += usize::from(!problems.is_empty());
    }
    if failures > 0 {
        bail!("{failures} self-test case(s) outside tolerance");
    }
    println!("SHAPER SELFTEST PASS");
    Ok(())
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--selftest") {
        let link_kbps = args.get(1).map_or(Ok(100_000), |rate| rate.parse())?;
        ensure!(
            link_kbps > 0,
            "the self-test link rate must be above 0 Kbps"
        );
        return selftest(link_kbps);
    }
    let mut loss_ppm = 0;
    let mut loss_window = None;
    if args.first().map(String::as_str) == Some("--loss") {
        let spec = args.get(1).context("--loss needs a percentage")?;
        let (percent, seconds) = spec
            .split_once(':')
            .map_or((spec.as_str(), None), |(p, s)| (p, Some(s)));
        let percent: f64 = percent.parse()?;
        ensure!(
            (0.0..=100.0).contains(&percent),
            "--loss must be 0..100 percent"
        );
        loss_ppm = (percent * 10_000.).round() as u64;
        if let Some(seconds) = seconds {
            let seconds: f64 = seconds.parse().context("--loss PERCENT:SECONDS")?;
            ensure!(seconds > 0.0, "--loss seconds must be above 0");
            loss_window = Some(Duration::from_secs_f64(seconds));
        }
        args.drain(..2);
    }
    let mut air = Air::quiet();
    let mut steps_file = None;
    while let Some(option) = args.first().filter(|arg| arg.starts_with("--")).cloned() {
        let value = args
            .get(1)
            .with_context(|| format!("{option} needs a value"))?;
        match option.as_str() {
            "--loss-up" => {
                let percent: f64 = value.parse()?;
                ensure!(
                    (0.0..=100.0).contains(&percent),
                    "--loss-up must be 0..100 percent"
                );
                air.up_ppm = (percent * 10_000.).round() as u64;
            }
            "--gaps" => air.gaps = Arc::new(Gaps::parse(value)?),
            "--steps" => {
                let mut file = std::io::BufWriter::new(std::fs::File::create(value)?);
                writeln!(file, "unix_ms,port,came_us,left_us,held_us")?;
                steps_file = Some(file);
                air.steps = Some(Arc::default());
            }
            other => bail!("unknown option {other}; --loss comes first"),
        }
        args.drain(..2);
    }
    ensure!(
        args.len() >= 6,
        "usage: udp_shaper [--loss PERCENT[:SECONDS]] [--loss-up PERCENT] [--gaps MIN-MAX:PER_MINUTE|FILE] [--steps FILE] LISTEN UPSTREAM RATE_KBPS QUEUE_BYTES STATS PORT[:shape|:tcp]..."
    );
    let listen: IpAddr = args[0].parse()?;
    let upstream: IpAddr = args[1].parse()?;
    let bps = args[2].parse::<u64>()? * 1000;
    let capacity: u64 = args[3].parse()?;
    ensure!(
        bps == 0 || capacity >= 1600,
        "the queue must hold a full-size datagram"
    );
    let stats = std::path::PathBuf::from(&args[4]);
    let relay = relay(
        (listen, upstream),
        (bps, capacity),
        (loss_ppm, loss_window),
        &air,
        &args[5..],
    )?;
    let started = Instant::now();
    println!(
        "SHAPER ready listen={listen} upstream={upstream} rate_bps={bps} queue_bytes={capacity} loss_ppm={loss_ppm} loss_seconds={}",
        loss_window.map_or(0., |window| window.as_secs_f64())
    );
    let temporary = stats.with_extension("tmp");
    let began = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .saturating_sub(air.started.elapsed())
        .as_millis();
    loop {
        thread::sleep(Duration::from_millis(250));
        if let (Some(file), Some(steps)) = (&mut steps_file, &air.steps) {
            for step in std::mem::take(&mut *steps.lock().unwrap()) {
                let (at, port) = (began + step.tenth * 100, step.port);
                let Step {
                    came_us,
                    left_us,
                    held_us,
                    ..
                } = step;
                writeln!(file, "{at},{port},{came_us},{left_us},{held_us}")?;
            }
            file.flush()?;
        }
        std::fs::write(
            &temporary,
            serde_json::to_vec_pretty(&relay.json(started, bps, capacity))?,
        )?;
        std::fs::rename(&temporary, &stats)?;
    }
}

#[cfg(test)]
mod tests {
    use super::{Gaps, RandomLoss, Step, Stepper};
    use std::time::{Duration, Instant};

    #[test]
    fn a_step_names_the_side_that_waited() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut stepper = Stepper::new(9, start);
        assert_eq!(stepper.passed(at(10), at(10)), None);
        // The host falls silent for 60 ms.
        assert_eq!(stepper.passed(at(70), at(71)), None);
        let step = |tenth, came_us, left_us, held_us| Step {
            port: 9,
            tenth,
            came_us,
            left_us,
            held_us,
        };
        // The relay holds the next one for 40 ms.
        assert_eq!(
            stepper.passed(at(110), at(150)),
            Some(step(0, 60_000, 61_000, 1_000))
        );
        assert_eq!(
            stepper.passed(at(200), at(200)),
            Some(step(1, 40_000, 79_000, 40_000))
        );
    }

    #[test]
    fn random_loss_drops_about_its_share_and_none_at_zero() {
        let mut loss = RandomLoss::new(3_000, None);
        let dropped = (0..1_000_000).filter(|_| loss.drop()).count();
        assert!((2_700..=3_300).contains(&dropped), "{dropped}");
        let mut none = RandomLoss::new(0, None);
        assert!((0..10_000).all(|_| !none.drop()));
    }

    #[test]
    fn windowed_loss_stops_after_its_seconds_from_the_first_datagram() {
        let start = Instant::now();
        let mut loss = RandomLoss::new(100_000, Some(Duration::from_secs(30)));
        let early = (0..100_000u64)
            .filter(|i| loss.drop_at(start + Duration::from_micros(i * 100)))
            .count();
        assert!((9_000..=11_000).contains(&early), "{early}");
        let late = (0..100_000u64)
            .filter(|i| loss.drop_at(start + Duration::from_secs(30) + Duration::from_micros(*i)))
            .count();
        assert_eq!(late, 0);
    }

    #[test]
    fn random_gaps_have_their_number_and_length_and_repeat() {
        let gaps = Gaps::random(5., 40., 12.).unwrap();
        assert_eq!((gaps.at.len(), gaps.cycle), (120, 600_000_000));
        for pair in gaps.at.windows(2) {
            assert!(pair[0].1 < pair[1].0);
        }
        for &(start, end) in &gaps.at {
            assert!((4_999..=40_001).contains(&(end - start)));
            for round in [0, gaps.cycle] {
                assert!(gaps.silent(Duration::from_micros(round + start)));
                assert!(!gaps.silent(Duration::from_micros(round + end)));
            }
        }
        assert!(Gaps::random(5., 400., 200.).is_err());
        assert!(!Gaps::default().silent(Duration::from_secs(5)));
    }

    #[test]
    fn recorded_gaps_keep_their_times() {
        let gaps = Gaps::recorded("start_ms,length_ms\n10,5\n100.5,20\n").unwrap();
        assert_eq!(gaps.at, [(10_000, 15_000), (100_500, 120_500)]);
        assert!(gaps.silent(Duration::from_millis(12)));
        assert!(!gaps.silent(Duration::from_millis(50)));
        assert!(Gaps::recorded("10,5\n12,5\n").is_err());
        assert!(Gaps::recorded("").is_err());
    }
}
