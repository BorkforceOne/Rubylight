//! Logs where a stream thread is when it stops making progress
//! (`butterpollo_media_policy::stall_watch`), with how long a trivial query on the
//! stream's GPU has been outstanding. A stalled GPU holds both; a thread stuck
//! on the host's own work (a lock, a fence, the network) only the thread. The
//! threads' marks change nothing in a stream; what follows from a card that
//! stopped answering is in [`gpu`].
pub(crate) mod gpu;

use butterpollo_media_policy::stall_watch::{Event, Silence, Watch};
pub(crate) use gpu::Pictures;
use gpu::{Card, Gpu};
pub use gpu::{Cards, GpuProbe};
use std::{
    sync::{
        Arc, Condvar, Mutex, OnceLock, Weak,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// Longer than any normal wait in a stream thread (a 50 ms repeat, a 20 fps
/// static picture), short of a freeze anyone would report.
const LIMIT: Duration = Duration::from_millis(500);
/// Before a picture is claimed every wait is bounded by about a stream period
/// (a 50 ms capture wait, a repeat, a pacing deadline), so a stall there is
/// reported sooner: a 285 ms gap while a game launched stayed under `LIMIT`
/// and named no phase. At most two stream periods, so a very low frame rate
/// is not reported every frame.
const CLAIM_LIMIT: Duration = Duration::from_millis(150);
const TICK: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Loop,
    Picture,
    EncoderCreate,
    Encode,
    Output,
    Send,
    Capture,
    Reopen,
    /// Handing the game on the stream's display to the running app.
    AppTracking,
    /// Opening what the thread works with, before its first phase.
    Setup,
}
impl Phase {
    fn name(phase: u8) -> &'static str {
        [
            "stream loop",
            "waiting for a picture",
            "creating the encoder",
            "encoding",
            "collecting encoder output",
            "sending",
            "capturing",
            "reopening capture",
            "tracking the app's game",
            "setting up",
        ]
        .get(usize::from(phase))
        .copied()
        .unwrap_or("unknown")
    }
    /// How long a thread whose stream period is `period` may stay in `phase`
    /// before it is reported. The encoder, the network and capture reopening
    /// have longer waits of their own (encoder recovery at 250 ms, slow sends)
    /// and keep `LIMIT`.
    fn limit(phase: u8, period: Duration) -> Duration {
        const CLAIM_PHASES: [Phase; 3] = [Phase::Loop, Phase::Picture, Phase::AppTracking];
        if CLAIM_PHASES.iter().any(|claim| *claim as u8 == phase) {
            CLAIM_LIMIT.max(period * 2)
        } else {
            LIMIT
        }
    }
}

fn now() -> u64 {
    stamp(Instant::now())
}
/// `at` on the clock of [`now`].
fn stamp(at: Instant) -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = *ORIGIN.get_or_init(Instant::now);
    at.saturating_duration_since(origin).as_nanos() as u64 + 1
}

pub struct Progress {
    thread: &'static str,
    stream: String,
    phase: AtomicU8,
    at: AtomicU64,
    /// The stream's frame period in nanoseconds; 0 until set.
    period: AtomicU64,
    gpu: Option<Arc<GpuProbe>>,
}
impl Progress {
    pub fn mark(&self, phase: Phase) {
        self.phase.store(phase as u8, Ordering::Relaxed);
        self.at.store(now(), Ordering::Release);
    }
    /// The stream's frame period, which a claim may take twice before it is
    /// reported.
    pub fn set_period(&self, period: Duration) {
        self.period
            .store(period.as_nanos() as u64, Ordering::Relaxed);
    }
    /// Whether the stream's graphics card answers nothing: whatever its driver is asked now
    /// waits inside it.
    pub(crate) fn card_silent(&self) -> bool {
        self.gpu.as_ref().is_some_and(|gpu| gpu.silent())
    }
    /// Windows has reset the card and taken the stream's devices away.
    pub(crate) fn card_lost(&self) {
        if let Some(gpu) = &self.gpu {
            gpu.lost();
        }
    }
    /// The stream encodes on `gpu` from now on.
    pub(crate) fn follow_card(&self, card: anyhow::Result<Gpu>) -> Pictures {
        match (&self.gpu, card) {
            (Some(gpu), Ok(card)) => {
                gpu.follow(card);
                return gpu.pictures();
            }
            (Some(_), Err(error)) => {
                tracing::info!(error = %format!("{error:#}"), stream_id = %self.stream, "GPU stall probe unavailable");
            }
            (None, _) => {}
        }
        Pictures::default()
    }
    /// Windows composed a new picture at `captured`, which a hung card cannot do.
    pub(crate) fn picture(&self, captured: Instant) {
        if let Some(gpu) = &self.gpu {
            gpu.picture(stamp(captured));
        }
    }
}

#[derive(Default)]
struct Lists {
    streams: Vec<(Weak<Progress>, Watch)>,
    cards: Vec<(Weak<Card>, Silence)>,
}
impl Lists {
    /// Forgets what has ended, and whether nothing is left to watch.
    fn none_left(&mut self) -> bool {
        self.streams
            .retain(|(progress, _)| progress.strong_count() > 0);
        self.cards.retain(|(card, _)| card.strong_count() > 0);
        self.streams.is_empty() && self.cards.is_empty()
    }
}
#[derive(Default)]
struct Watched {
    lists: Mutex<Lists>,
    wake: Condvar,
}

/// The lists the watcher goes through, and the watcher itself from the first use on.
fn watched() -> &'static Watched {
    static WATCHED: OnceLock<Arc<Watched>> = OnceLock::new();
    WATCHED.get_or_init(|| {
        let watched = Arc::new(Watched::default());
        let watcher = watched.clone();
        if let Err(error) = thread::Builder::new()
            .name("stall watch".into())
            .spawn(move || watch(&watcher))
        {
            tracing::warn!(%error, "stream stalls are not reported");
        }
        watched
    })
}

/// Watched until its probe's thread lets go of it.
fn look_at(card: &Arc<Card>) {
    let watched = watched();
    let entry = (Arc::downgrade(card), Silence::default());
    watched.lists.lock().unwrap().cards.push(entry);
    watched.wake.notify_one();
}

/// Watched until the returned handle is dropped.
/// The thread starts in `Phase::Setup`.
pub fn register(thread: &'static str, stream: &str, gpu: Option<Arc<GpuProbe>>) -> Arc<Progress> {
    let progress = Arc::new(Progress {
        thread,
        stream: stream.to_owned(),
        phase: AtomicU8::new(Phase::Setup as u8),
        at: AtomicU64::new(now()),
        period: AtomicU64::new(0),
        gpu,
    });
    let watched = watched();
    let entry = (Arc::downgrade(&progress), Watch::default());
    watched.lists.lock().unwrap().streams.push(entry);
    watched.wake.notify_one();
    progress
}

fn watch(watched: &Watched) {
    loop {
        thread::sleep(TICK);
        let mut lists = watched.lists.lock().unwrap();
        while lists.none_left() {
            lists = watched.wake.wait(lists).unwrap();
        }
        for (card, silence) in &mut lists.cards {
            if let Some(card) = card.upgrade()
                && card.look(silence, now())
            {
                card.ask_before_end(butterpollo_win_graphics::gpu_probe::Probe::new);
            }
        }
        for (progress, watch) in &mut lists.streams {
            let Some(progress) = progress.upgrade() else {
                continue;
            };
            let at = progress.at.load(Ordering::Acquire);
            let phase = progress.phase.load(Ordering::Relaxed);
            let period = Duration::from_nanos(progress.period.load(Ordering::Relaxed));
            let limit = Phase::limit(phase, period).as_nanos() as u64;
            let event = watch.check(at, phase, false, now(), limit);
            let (gpu_query_outstanding_ms, gpu_query_last_ms) = progress
                .gpu
                .as_ref()
                .map_or((None, None), |gpu| gpu.state());
            match event {
                Some(Event::Stalled { phase, ms }) => tracing::warn!(
                    thread = progress.thread,
                    stream_id = %progress.stream,
                    phase = Phase::name(phase),
                    stalled_ms = ms,
                    gpu_query_outstanding_ms,
                    gpu_query_last_ms,
                    "stream thread stopped making progress"
                ),
                Some(Event::Resumed { phase, ms }) => tracing::warn!(
                    thread = progress.thread,
                    stream_id = %progress.stream,
                    phase = Phase::name(phase),
                    stalled_ms = ms,
                    gpu_query_outstanding_ms,
                    gpu_query_last_ms,
                    "stream thread resumed after a stall"
                ),
                None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stall_before_the_claim_is_reported_sooner_than_one_in_the_encoder_or_capture() {
        let ms = |ms: u64| ms * 1_000_000;
        // 160 ms in the steps before a claim, the app's game look among them.
        for phase in [Phase::Loop, Phase::Picture, Phase::AppTracking] {
            let limit = Phase::limit(phase as u8, Duration::from_millis(8)).as_nanos() as u64;
            assert_eq!(
                Watch::default().check(ms(100), phase as u8, false, ms(260), limit),
                Some(Event::Stalled {
                    phase: phase as u8,
                    ms: 160
                }),
                "{}",
                Phase::name(phase as u8)
            );
        }
        // Encoder creation, capture reopening and a thread still setting up
        // have longer waits of their own.
        for phase in [
            Phase::Setup,
            Phase::EncoderCreate,
            Phase::Encode,
            Phase::Output,
            Phase::Send,
            Phase::Capture,
            Phase::Reopen,
        ] {
            let limit = Phase::limit(phase as u8, Duration::from_millis(8)).as_nanos() as u64;
            assert_eq!(
                Watch::default().check(ms(100), phase as u8, false, ms(260), limit),
                None,
                "{}",
                Phase::name(phase as u8)
            );
        }
        // A stream at 5 fps waits 200 ms for a picture as a matter of course.
        let slow = Duration::from_millis(200);
        assert_eq!(
            Phase::limit(Phase::Picture as u8, slow),
            Duration::from_millis(400)
        );
        assert_eq!(Phase::limit(Phase::Encode as u8, slow), LIMIT);
        assert_eq!(
            Phase::name(Phase::AppTracking as u8),
            "tracking the app's game"
        );
        assert_eq!(Phase::name(Phase::Setup as u8), "setting up");
    }
}
