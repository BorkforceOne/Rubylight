//! A graphics card on paper: it answers, hangs and is reset at given times, on a clock the test
//! turns. The probe and the stall watch look at it as they do at a real one.
use super::*;
use std::cell::Cell;

const MS: u64 = 1_000_000;

/// When the card answers nothing, and when Windows resets it, in milliseconds.
#[derive(Default)]
struct Script {
    hangs: Vec<std::ops::Range<u64>>,
    reset: Option<u64>,
}
impl Script {
    fn hung(&self, ms: u64) -> bool {
        self.hangs.iter().any(|hang| hang.contains(&ms))
    }
    fn reset(&self, ms: u64) -> bool {
        self.reset.is_some_and(|at| ms >= at)
    }
}

pub(crate) struct Paper {
    script: Script,
    now: Cell<u64>,
    pub(crate) issued: Cell<usize>,
}
impl Query for &Paper {
    fn issue(&self) {
        self.issued.set(self.issued.get() + 1);
    }
    fn done(&self) -> Result<bool> {
        let ms = self.now.get();
        anyhow::ensure!(!self.script.reset(ms), "DXGI_ERROR_DEVICE_REMOVED");
        Ok(!self.script.hung(ms))
    }
}

/// A stream's card and everything that looks at it, without a thread.
pub(crate) struct Rig {
    paper: Paper,
    pub(crate) cards: Cards,
    pub(crate) probe: Arc<GpuProbe>,
    pub(crate) card: Arc<Card>,
    silence: Silence,
    next: Cell<Option<u64>>,
    reported: Cell<bool>,
    look: u64,
    /// How often the card was asked on a new device before its stream ends, and whether the
    /// newest of these questions is still open.
    pub(crate) anew: usize,
    open: bool,
}
impl Rig {
    /// The card hangs in `hangs` and is reset at `reset`, all in milliseconds. `end` ends its
    /// stream.
    pub(crate) fn new(
        hangs: impl IntoIterator<Item = std::ops::Range<u64>>,
        reset: Option<u64>,
        end: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let cards = Cards::default();
        let probe = GpuProbe::new(&cards, "fixture", end);
        let card = Arc::new(Card::new("fixture", (1, 0), probe.end.clone()));
        cards.add(&card);
        *locked(&probe.card) = Some(((1, 0), card.clone()));
        Self {
            paper: Paper {
                script: Script {
                    hangs: hangs.into_iter().collect(),
                    reset,
                },
                now: Cell::new(0),
                issued: Cell::new(0),
            },
            cards,
            probe,
            card,
            silence: Silence::default(),
            next: Cell::new(Some(1)),
            reported: Cell::new(false),
            look: 0,
            anew: 0,
            open: false,
        }
    }
    /// The time in milliseconds.
    pub(crate) fn now(&self) -> u64 {
        self.paper.now.get()
    }
    pub(crate) fn issued(&self) -> usize {
        self.paper.issued.get()
    }
    /// Lets the probe's thread and the stall watch run up to `ms`.
    pub(crate) fn run_to(&mut self, ms: u64) {
        while self.now() < ms {
            self.paper.now.set(self.now() + 1);
            let at = self.now();
            if self.next.get().is_some_and(|next| at >= next) {
                let mut asking = Asking {
                    card: &self.card,
                    query: &self.paper,
                    reported: self.reported.get(),
                };
                let wait = asking.pass(|| at * MS);
                self.reported.set(asking.reported);
                self.next.set(wait.map(|wait| at + wait.as_millis() as u64));
            }
            if at >= self.look {
                self.look = at + super::super::TICK.as_millis() as u64;
                if self.card.look(&mut self.silence, at * MS) {
                    self.anew += 1;
                    self.open = true;
                }
            }
            if self.open && !self.paper.script.hung(at) {
                self.open = false;
                if !self.paper.script.reset(at) {
                    self.card.answered_anew(at * MS);
                }
            }
        }
    }
    /// The probe's thread is kept in the driver from now on.
    pub(crate) fn keep_probe(&self) {
        self.next.set(None);
    }
    /// Windows composed a picture just now.
    pub(crate) fn picture(&self) {
        self.probe.picture(self.now() * MS);
    }
}
