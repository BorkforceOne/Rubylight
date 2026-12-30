//! Whether the graphics card behind a stream still answers: a trivial query every 100 ms, on a
//! thread and a device of its own.
//!
//! A game can hang the card for everybody. The driver then takes whatever it is asked and keeps
//! the asking thread, for tens of seconds. So the stall watch, which never asks a driver
//! anything, judges by the open query how long the card has been silent
//! ([`butterpollo_media_policy::stall_watch`]), and the host asks less of it meanwhile:
//!
//! - After [`CARD_SILENT`] a stream leaves its stopped encoder alone (`EncoderRecovery`).
//! - After [`CARD_HUNG`] nothing new is started on it ([`Cards::answers_nothing`]).
//! - After [`CARD_GIVE_UP`] the stream ends, and its device is told why, unless the card has
//!   answered on a new device ([`CARD_ASKED_ANEW`]).
mod pictures;
use super::now;
use anyhow::Result;
use butterpollo_media_policy::stall_watch::{
    CARD_ASKED_ANEW, CARD_GIVE_UP, CARD_HUNG, CARD_SILENT, Silence,
};
pub(crate) use pictures::Pictures;
use pictures::Signals;
use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

const PROBE_EVERY: Duration = Duration::from_millis(100);
/// How often an open query is looked at, and how often once the card is silent.
const LOOK_EVERY: Duration = Duration::from_millis(1);
const LOOK_EVERY_SILENT: Duration = Duration::from_millis(20);
/// A query slower than this is logged even without a thread stall.
const PROBE_LATE: Duration = Duration::from_millis(100);
/// How long a start waits for a new device's answer from a card that is taken for hung. A card
/// that is well has made the device and answered in a tenth of that.
const ANEW_WAIT: Duration = Duration::from_secs(1);
/// How long an unanswered question of that kind keeps the next one back: each may keep its thread
/// in the driver.
const ANEW_EVERY: Duration = Duration::from_secs(30);

/// A GPU by its LUID.
pub(crate) type Gpu = (u32, i32);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the card is asked.
pub(super) trait Query {
    fn issue(&self);
    /// Whether the card has answered the query issued last. An error when Windows has taken the
    /// device away, as it does once it has reset the card.
    fn done(&self) -> Result<bool>;
}
impl Query for butterpollo_win_graphics::gpu_probe::Probe {
    fn issue(&self) {
        self.issue();
    }
    fn done(&self) -> Result<bool> {
        self.done()
    }
}

/// One device's queries, as every thread may read them. Its probe's thread keeps it until the
/// open query is answered, beyond the end of the stream, so that the next one knows.
pub(crate) struct Card {
    stream: String,
    signals: Arc<Signals>,
    gpu: Gpu,
    /// When the open query was issued (`now()`); 0 when none is.
    issued: AtomicU64,
    last_us: AtomicU64,
    /// When Windows composed the newest picture the stream has seen (`now()`).
    picture: AtomicU64,
    /// How long the card has been silent, as the stall watch counts it.
    silent_ms: AtomicU64,
    /// When a start last asked a new device whose answer is still open (`now()`), or 0.
    asked_anew: AtomicU64,
    /// The stream ended or asks on another device: no further query.
    over: AtomicBool,
    /// There is no device to ask on: none could be made, or Windows took it away.
    gone: AtomicBool,
    end: Arc<dyn Fn() + Send + Sync>,
}
impl Card {
    fn new(stream: &str, gpu: Gpu, end: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            stream: stream.to_owned(),
            signals: Arc::default(),
            gpu,
            issued: AtomicU64::new(0),
            last_us: AtomicU64::new(0),
            picture: AtomicU64::new(0),
            silent_ms: AtomicU64::new(0),
            asked_anew: AtomicU64::new(0),
            over: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            end,
        }
    }
    fn silent_for(&self, length: Duration) -> bool {
        !self.gone.load(Ordering::Acquire)
            && u128::from(self.silent_ms.load(Ordering::Acquire)) >= length.as_millis()
    }
    /// One look of the stall watch at `now`. True when the card has to be asked on a new device
    /// ([`Self::ask_before_end`]), because its stream ends soon.
    #[must_use]
    pub(super) fn look(&self, silence: &mut Silence, now: u64) -> bool {
        let asked = if self.gone.load(Ordering::Acquire) {
            0
        } else {
            self.issued.load(Ordering::Acquire)
        };
        let length = silence.check(asked, self.picture.load(Ordering::Acquire), now);
        let before = self
            .silent_ms
            .swap(length.as_millis() as u64, Ordering::AcqRel);
        let reached = |limit: Duration| length >= limit && u128::from(before) < limit.as_millis();
        let runs = !self.over.load(Ordering::Acquire);
        if runs && reached(CARD_GIVE_UP) {
            tracing::error!(stream_id = %self.stream, silent_ms = length.as_millis() as u64, "the graphics card has answered nothing for too long; ending the stream");
            (self.end)();
        }
        runs && reached(CARD_ASKED_ANEW)
    }
    /// Asks the card on a new device, and waits [`ANEW_WAIT`] for it. The probe's thread can be
    /// kept in the driver for good, also when the card has long come back, and nobody could start
    /// a stream until the host is started again. Any answer counts, also that there is no such
    /// card or no device: the start then says by itself what is wrong.
    fn ask_anew<Q: Query>(self: &Arc<Self>, query: impl FnOnce(Gpu) -> Result<Q> + Send + 'static) {
        let before = self.asked_anew.load(Ordering::Acquire);
        let at = now();
        if before != 0 && u128::from(at.saturating_sub(before)) < ANEW_EVERY.as_nanos() {
            return;
        }
        self.asked_anew.store(at, Ordering::Release);
        let (answered, answer) = mpsc::channel();
        self.question(query, move |card, _| {
            card.answered_anew(now());
            let _ = answered.send(());
        });
        // At once when no thread could be started: its sender is gone.
        let _ = answer.recv_timeout(ANEW_WAIT);
    }
    /// The same shortly before the card's stream is ended, for a card that has come back while the
    /// probe's thread has not and the desktop stands still. Nobody waits. Only an answer counts:
    /// where no device can be made, the stream has no picture either.
    pub(super) fn ask_before_end<Q: Query>(
        self: &Arc<Self>,
        query: impl FnOnce(Gpu) -> Result<Q> + Send + 'static,
    ) {
        self.question(query, |card, answer| match answer {
            Ok(()) => card.answered_anew(now()),
            Err(error) => {
                tracing::info!(error = %format!("{error:#}"), stream_id = %card.stream, "the graphics card has no answer on a new device either");
            }
        });
    }
    /// Asks on a device and a thread of their own, and hands `then` what came of it, also
    /// once the silence is over otherwise.
    fn question<Q: Query>(
        self: &Arc<Self>,
        query: impl FnOnce(Gpu) -> Result<Q> + Send + 'static,
        then: impl FnOnce(&Card, Result<()>) + Send + 'static,
    ) {
        let card = self.clone();
        let started = thread::Builder::new().name("gpu probe".into()).spawn(move || {
            let answer = query(card.gpu).and_then(|query| {
                query.issue();
                while card.silent_for(CARD_HUNG) && !query.done()? {
                    thread::sleep(LOOK_EVERY_SILENT);
                }
                Ok(())
            });
            if answer.is_ok() && card.silent_for(CARD_HUNG) {
                tracing::info!(stream_id = %card.stream, "the graphics card answers on a new device");
            }
            then(&card, answer);
        });
        if let Err(error) = started {
            tracing::warn!(%error, "GPU stall probe not started");
        }
    }
    /// The card is well, whatever became of the open query. A stream that still runs keeps being
    /// watched; for one that has ended nobody is left to ask.
    fn answered_anew(&self, now: u64) {
        if self.over.load(Ordering::Acquire) {
            self.gone.store(true, Ordering::Release);
        }
        self.picture.fetch_max(now, Ordering::AcqRel);
        self.silent_ms.store(0, Ordering::Release);
        self.asked_anew.store(0, Ordering::Release);
    }
}

/// A probe's thread between two looks at its query.
struct Asking<'a, Q> {
    card: &'a Card,
    query: Q,
    reported: bool,
}
impl<Q: Query> Asking<'_, Q> {
    /// One look, and how long to wait for the next; none once nothing is left to ask.
    fn pass(&mut self, now: impl Fn() -> u64) -> Option<Duration> {
        let Card { stream, issued, .. } = self.card;
        if self.card.gone.load(Ordering::Acquire) {
            // Nobody needs the open query's answer any longer. While its stream is only over, the
            // next start does.
            issued.store(0, Ordering::Release);
            return None;
        }
        let mut since = issued.load(Ordering::Acquire);
        if since == 0 {
            if self.card.over.load(Ordering::Acquire) {
                return None;
            }
            // First, so that a card that keeps this thread in the call counts as silent.
            since = now();
            issued.store(since, Ordering::Release);
            self.reported = false;
            self.query.issue();
        }
        let answered = self.query.done();
        let waited = Duration::from_nanos(now().saturating_sub(since));
        match answered {
            Ok(false) => {
                if waited < CARD_SILENT {
                    return Some(LOOK_EVERY);
                }
                if !self.reported {
                    self.reported = true;
                    tracing::warn!(stream_id = %stream, waited_ms = waited.as_millis(), "the GPU has not finished a trivial query");
                }
                Some(LOOK_EVERY_SILENT)
            }
            Ok(true) => {
                self.card
                    .last_us
                    .store(waited.as_micros() as u64, Ordering::Relaxed);
                issued.store(0, Ordering::Release);
                if waited >= PROBE_LATE {
                    tracing::warn!(stream_id = %stream, gpu_query_ms = waited.as_millis(), "a trivial GPU query finished late");
                }
                Some(PROBE_EVERY)
            }
            Err(error) => {
                tracing::info!(error = %format!("{error:#}"), %stream, "GPU stall probe stopped");
                self.card.gone.store(true, Ordering::Release);
                issued.store(0, Ordering::Release);
                None
            }
        }
    }
}

/// The graphics cards this host's streams ask, including those that still owe a stream that
/// has ended an answer.
#[derive(Clone, Default)]
pub struct Cards(Arc<Mutex<Vec<Weak<Card>>>>);
impl Cards {
    fn add(&self, card: &Arc<Card>) {
        let mut cards = locked(&self.0);
        cards.retain(|card| card.strong_count() > 0);
        cards.push(Arc::downgrade(card));
    }
    fn silent(&self) -> Vec<Arc<Card>> {
        locked(&self.0)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|card| card.silent_for(CARD_HUNG))
            .collect()
    }
    /// Whether a card has been silent for [`CARD_HUNG`]. Over with the answer to its open query,
    /// or once Windows has reset the card. Asks nothing itself.
    pub fn hung(&self) -> bool {
        !self.silent().is_empty()
    }
    /// Whether nothing new should be started on a card, because it is [`Self::hung`] and a new
    /// device gets no answer either. Waits up to [`ANEW_WAIT`], and only for a card that is.
    pub fn answers_nothing(&self) -> bool {
        self.answers_nothing_on(None)
    }

    /// Linux knows the adapter before preparing the display. An unanswered
    /// query on another card should neither delay nor refuse this launch.
    pub(crate) fn answers_nothing_on(&self, selected: Option<Gpu>) -> bool {
        let matches = |card: &Arc<Card>| selected.is_none_or(|gpu| card.gpu == gpu);
        for card in self.silent().into_iter().filter(matches) {
            card.ask_anew(butterpollo_win_graphics::gpu_probe::Probe::new);
        }
        self.silent().iter().any(matches)
    }
    /// A card that has been silent for `length`, for tests without one, also to the question
    /// whether it still is. It answers when the returned value is dropped.
    #[cfg(any(test, feature = "test-support"))]
    pub fn silent_card(&self, length: Duration) -> SilentCard {
        let card = Arc::new(Card::new("fixture", (0, 0), Arc::new(|| ())));
        card.silent_ms
            .store(length.as_millis() as u64, Ordering::Release);
        card.asked_anew.store(now(), Ordering::Release);
        self.add(&card);
        SilentCard { _card: card }
    }
}
#[cfg(any(test, feature = "test-support"))]
pub struct SilentCard {
    _card: Arc<Card>,
}

/// A stream's queries to the card it captures and encodes on, until this is dropped.
pub struct GpuProbe {
    stream: String,
    cards: Cards,
    end: Arc<dyn Fn() + Send + Sync>,
    card: Mutex<Option<(Gpu, Arc<Card>)>>,
}
impl GpuProbe {
    /// Asks nothing before [`Self::follow`]. `end` ends the stream once its card has been silent
    /// for [`CARD_GIVE_UP`]; the stall watch calls it, so it must not wait.
    pub(crate) fn new(
        cards: &Cards,
        stream: &str,
        end: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            stream: stream.to_owned(),
            cards: cards.clone(),
            end: Arc::new(end),
            card: Mutex::new(None),
        })
    }
    /// The stream encodes on `gpu` from now on. Nothing changes while that card is asked already;
    /// after a reset, which ends the device the card was asked on, there is a new one.
    pub(super) fn follow(&self, gpu: Gpu) {
        let mut current = locked(&self.card);
        if let Some((on, card)) = &*current {
            if *on == gpu && !card.gone.load(Ordering::Acquire) {
                return;
            }
            card.over.store(true, Ordering::Release);
        }
        *current = None;
        let card = Arc::new(Card::new(&self.stream, gpu, self.end.clone()));
        let asked = card.clone();
        let started = thread::Builder::new().name("gpu probe".into()).spawn(move || {
            let query = match butterpollo_win_graphics::gpu_probe::Probe::new(gpu) {
                Ok(query) => query,
                Err(error) => {
                    tracing::info!(error = %format!("{error:#}"), stream_id = %asked.stream, "GPU stall probe unavailable");
                    asked.gone.store(true, Ordering::Release);
                    return;
                }
            };
            #[cfg(windows)]
            let follows = query.ends_a_count();
            #[cfg(not(windows))]
            let follows = false;
            let signals = Arc::downgrade(&asked.signals);
            if follows {
                let _ = asked.signals.follows.set(thread::current());
            }
            tracing::info!(stream_id = %asked.stream, follows_pictures = follows, "GPU stall probe opened");
            let mut asking = Asking {
                card: &asked,
                query,
                reported: false,
            };
            let mut wait = Some(PROBE_EVERY);
            let mut sent = 0;
            while let Some(until) = wait {
                // A new picture can advance the next query only between probes. While one
                // is outstanding, keep the same polling and hung-device handling as before.
                if follows && asked.issued.load(Ordering::Acquire) == 0 {
                    if Signals::wait(&signals, sent, now()).is_none() {
                        return;
                    }
                    sent = now();
                } else {
                    thread::sleep(until);
                }
                wait = asking.pass(now);
            }
        });
        if let Err(error) = started {
            tracing::warn!(%error, "GPU stall probe not started");
            return;
        }
        *current = Some((gpu, card.clone()));
        // The stall watch reads `card` while it holds its lists. Taking those with `card` still
        // held kept both threads waiting for each other, and every later stream without a picture.
        drop(current);
        self.cards.add(&card);
        super::look_at(&card);
    }
    /// Bind once per encoder. A replaced card cannot receive the new device's signals.
    pub(super) fn pictures(&self) -> Pictures {
        locked(&self.card)
            .as_ref()
            .map(|(_, card)| Pictures::new(card.signals.clone()))
            .unwrap_or_default()
    }

    /// Windows has reset the card and taken its devices away. The hang is over, also when the
    /// probe's thread is still kept in the driver.
    pub(super) fn lost(&self) {
        if let Some((_, card)) = &*locked(&self.card) {
            card.gone.store(true, Ordering::Release);
        }
    }
    pub(super) fn silent(&self) -> bool {
        locked(&self.card)
            .as_ref()
            .is_some_and(|(_, card)| card.silent_for(CARD_SILENT))
    }
    /// Windows composed a picture at `at` (`now()`).
    pub(super) fn picture(&self, at: u64) {
        if let Some((_, card)) = &*locked(&self.card) {
            card.picture.fetch_max(at, Ordering::AcqRel);
        }
    }
    /// Milliseconds the open query has waited, and the last one took.
    pub(super) fn state(&self) -> (Option<u64>, Option<u64>) {
        let current = locked(&self.card);
        let Some((_, card)) = &*current else {
            return (None, None);
        };
        let issued = card.issued.load(Ordering::Acquire);
        let last = card.last_us.load(Ordering::Relaxed);
        (
            (issued != 0).then(|| now().saturating_sub(issued) / 1_000_000),
            (last != 0).then_some(last / 1000),
        )
    }
}
impl Drop for GpuProbe {
    fn drop(&mut self) {
        if let Some((_, card)) = &*locked(&self.card) {
            card.over.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
