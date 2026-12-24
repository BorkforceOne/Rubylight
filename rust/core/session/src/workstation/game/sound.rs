//! A background game's sound on a thread of its own, inside the game's worker.
//!
//! Windows can take ten seconds until a fresh session captures anything, and a capture can
//! fail at any time. The picture's loop therefore only takes what is ready here. Slow, broken
//! or late sound is silence that ends by itself: it is opened again, and [`News`] tells the
//! host's log. Whether the sound may be heard at all is not decided here: the worker checks its
//! routes around every [`Sound::take_all`], and a route that is lost still ends the stream.

use super::audio::{EXPIRY, Packet};
use crate::workstation::supervisor::Refusal;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// A failed capture is opened again after this, then after twice as long, up to [`LAST_RETRY`].
const RETRY: Duration = Duration::from_millis(500);
const LAST_RETRY: Duration = Duration::from_secs(8);
/// How often an open capture is asked. A packet is 5 ms or longer.
const LOOK: Duration = Duration::from_millis(2);
/// Somebody who ends the sound during a pause waits no longer than this for the thread.
const NAP: Duration = Duration::from_millis(50);
/// The most packets that can still be fresh: 5 ms each. One answer to the host carries them all.
pub(in crate::workstation) const KEPT: usize = 10;

/// For the host's log only. It names no program, device or person.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, tag = "sound", rename_all = "snake_case")]
pub enum News {
    /// Windows captures the game now, `ms` after it was first asked to.
    Open { ms: u32 },
    /// This attempt ended after `ms`. The next one follows by itself.
    Failed { ms: u32, refusal: Refusal },
}

/// One open capture with its encoder. It stays on the thread that opened it.
pub trait Capture {
    /// The next packet, if a whole one is there.
    fn read(&mut self) -> Result<Option<Packet>, Refusal>;
}

/// Says when nobody wants the sound any more. An opening that waits asks it.
pub struct Ended(Arc<Shared>);

impl Ended {
    pub fn yes(&self) -> bool {
        self.0.ended.load(Ordering::Acquire)
    }

    /// Waits, but not past the end.
    pub fn nap(&self, time: Duration) {
        let until = Instant::now() + time;
        while !self.yes() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(NAP));
        }
    }
}

#[derive(Default)]
struct Shared {
    ended: AtomicBool,
    ready: Mutex<Ready>,
}

#[derive(Default)]
struct Ready {
    packets: VecDeque<Packet>,
    /// How old the oldest sound was that nobody took in time, until the next packet tells.
    skipped: Duration,
    news: Option<News>,
}

impl Ready {
    fn skip(&mut self, packet: &Packet) {
        let age = packet.captured.elapsed().max(packet.skipped);
        self.skipped = self.skipped.max(age);
    }
}

impl Shared {
    /// Held only to move a packet, never while Windows is asked for something.
    fn ready(&self) -> MutexGuard<'_, Ready> {
        self.ready.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Dropping it ends the sound without waiting for Windows. A thread that is still inside an
/// opening leaves as soon as Windows answers, and what it opened is never read.
pub struct Sound(Arc<Shared>);

impl Sound {
    /// `open` runs on the new thread and may take as long as Windows needs.
    pub fn start<C: Capture>(
        open: impl FnMut(&Ended) -> Result<C, Refusal> + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::<Shared>::default();
        let ended = Ended(shared.clone());
        std::thread::Builder::new()
            .name("background game sound".into())
            .spawn(move || run(&ended, open))?;
        Ok(Self(shared))
    }

    /// Every packet that is still fresh, the oldest first. Nothing yet is a normal answer.
    pub fn take_all(&self) -> Vec<Packet> {
        std::iter::from_fn(|| self.take()).take(KEPT).collect()
    }

    /// The oldest one, and how old what was left out before it was.
    fn take(&self) -> Option<Packet> {
        let mut ready = self.0.ready();
        while let Some(packet) = ready.packets.pop_front() {
            if !packet.late() {
                let skipped = std::mem::take(&mut ready.skipped).max(packet.skipped);
                return Some(packet.after(skipped));
            }
            ready.skip(&packet);
        }
        None
    }

    /// What happened since the last time, once.
    pub fn news(&self) -> Option<News> {
        self.0.ready().news.take()
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.0.ended.store(true, Ordering::Release);
        self.0.ready().packets.clear();
    }
}

fn run<C: Capture>(ended: &Ended, mut open: impl FnMut(&Ended) -> Result<C, Refusal>) {
    let ms = |since: Instant| u32::try_from(since.elapsed().as_millis()).unwrap_or(u32::MAX);
    let mut wanted = Instant::now();
    let mut pause = RETRY;
    let mut told = None;
    while !ended.yes() {
        let began = Instant::now();
        let refusal = match open(ended) {
            Err(refusal) => refusal,
            Ok(mut capture) => {
                if ended.yes() {
                    return;
                }
                let opened = Instant::now();
                ended.0.ready().news = Some(News::Open { ms: ms(wanted) });
                told = None;
                let refusal = loop {
                    if ended.yes() {
                        return;
                    }
                    match capture.read() {
                        Ok(Some(packet)) => keep(ended, packet),
                        Ok(None) => std::thread::sleep(LOOK),
                        Err(refusal) => break refusal,
                    }
                };
                // One that worked for a while has earned a quick new start.
                if opened.elapsed() >= LAST_RETRY {
                    pause = RETRY;
                }
                wanted = Instant::now();
                refusal
            }
        };
        if ended.yes() {
            return;
        }
        // The same refusal again and again is one line in the log.
        if told.replace(refusal) != Some(refusal) {
            ended.0.ready().news = Some(News::Failed {
                ms: ms(began),
                refusal,
            });
        }
        ended.nap(pause);
        pause = (pause * 2).min(LAST_RETRY);
    }
}

fn keep(ended: &Ended, packet: Packet) {
    let mut ready = ended.0.ready();
    if ended.yes() {
        return;
    }
    if ready.packets.len() == KEPT
        && let Some(oldest) = ready.packets.pop_front()
    {
        ready.skip(&oldest);
    }
    ready.packets.push_back(packet);
}

impl Packet {
    /// Too old to be heard with its picture.
    pub(in crate::workstation) fn late(&self) -> bool {
        self.captured.elapsed() >= EXPIRY
    }
}

#[cfg(test)]
mod tests {
    use super::super::audio::Format;
    use super::*;
    use crate::workstation::supervisor::{RefusalReason, RefusalStep};
    use std::sync::mpsc;

    const SOON: Duration = Duration::from_secs(10);

    fn refusal() -> Refusal {
        RefusalReason::Application.at(RefusalStep::FeedSound)
    }

    fn packet(captured: Instant) -> Packet {
        Packet {
            format: Format::new(5, false).unwrap(),
            captured,
            skipped: Duration::ZERO,
            bytes: zeroize::Zeroizing::new(vec![0xec, 1]),
        }
    }

    /// Gives a fresh packet at each look until it has given `lasts`.
    struct Fake {
        lasts: usize,
        dropped: Option<mpsc::Sender<()>>,
    }

    impl Capture for Fake {
        fn read(&mut self) -> Result<Option<Packet>, Refusal> {
            std::thread::sleep(Duration::from_millis(1));
            self.lasts = self.lasts.checked_sub(1).ok_or_else(refusal)?;
            Ok(Some(packet(Instant::now())))
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            if let Some(dropped) = &self.dropped {
                let _ = dropped.send(());
            }
        }
    }

    fn fake(lasts: usize) -> Fake {
        Fake {
            lasts,
            dropped: None,
        }
    }

    fn wait<T>(mut look: impl FnMut() -> Option<T>) -> T {
        let until = Instant::now() + SOON;
        loop {
            if let Some(found) = look() {
                return found;
            }
            assert!(Instant::now() < until, "nothing came");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The picture's loop asks between two pictures, so no answer may wait for Windows.
    fn quick<T>(ask: impl FnOnce() -> T) -> T {
        let asked = Instant::now();
        let answer = ask();
        assert!(asked.elapsed() < Duration::from_millis(500), "it waited");
        answer
    }

    #[test]
    fn an_opening_of_any_length_is_silence_and_then_sound() {
        let (answer, windows) = mpsc::channel::<()>();
        let (asks, asked) = mpsc::channel();
        let sound = Sound::start(move |_| {
            asks.send(()).unwrap();
            windows.recv().unwrap();
            Ok(fake(usize::MAX))
        })
        .unwrap();
        asked.recv().unwrap();
        // The time is Windows' own: here it lasts exactly until the test says so.
        for _ in 0..20 {
            assert!(quick(|| sound.take()).is_none());
            assert!(quick(|| sound.news()).is_none());
            std::thread::sleep(Duration::from_millis(5));
        }
        answer.send(()).unwrap();
        assert!(matches!(wait(|| sound.news()), News::Open { ms } if ms >= 100));
        assert!(!wait(|| sound.take()).late());
    }

    #[test]
    fn a_failed_opening_is_told_once_and_tried_again() {
        let mut tries = 0;
        let sound = Sound::start(move |_| {
            tries += 1;
            if tries < 3 {
                Err(refusal())
            } else {
                Ok(fake(usize::MAX))
            }
        })
        .unwrap();
        let mut news = Vec::new();
        wait(|| {
            news.extend(sound.news());
            quick(|| sound.take())
        });
        news.extend(sound.news());
        assert!(
            matches!(news[..], [News::Failed { refusal: why, .. }, News::Open { .. }] if why == refusal()),
            "{news:?}"
        );
    }

    #[test]
    fn a_capture_that_dies_is_opened_again() {
        let sound = Sound::start(|_| Ok(fake(3))).unwrap();
        let mut news = Vec::new();
        wait(|| {
            news.extend(sound.news());
            quick(|| sound.take());
            (news.len() >= 3).then_some(())
        });
        assert!(matches!(
            news[..3],
            [News::Failed { .. } | News::Open { .. }, ..]
        ));
        assert!(news.iter().any(|n| matches!(n, News::Open { .. })));
        assert!(news.iter().any(|n| matches!(n, News::Failed { .. })));
        wait(|| sound.take());
    }

    #[test]
    fn the_end_waits_for_no_opening_and_reads_nothing_it_brings() {
        let (answer, windows) = mpsc::channel::<()>();
        let (inside, opening) = mpsc::channel();
        let (dropped, closed) = mpsc::channel();
        let mut reads = Some(dropped);
        let sound = Sound::start(move |_| {
            inside.send(()).unwrap();
            windows.recv().unwrap();
            struct Unread(Option<mpsc::Sender<()>>);
            impl Capture for Unread {
                fn read(&mut self) -> Result<Option<Packet>, Refusal> {
                    panic!("read after the end")
                }
            }
            impl Drop for Unread {
                fn drop(&mut self) {
                    if !std::thread::panicking() {
                        let _ = self.0.take().unwrap().send(());
                    }
                }
            }
            Ok(Unread(reads.take()))
        })
        .unwrap();
        opening.recv_timeout(SOON).unwrap();
        quick(|| drop(sound));
        answer.send(()).unwrap();
        // Windows' late answer is closed again on its own thread.
        closed.recv_timeout(SOON).unwrap();
    }

    #[test]
    fn the_end_stops_an_open_capture_and_an_opening_that_asks() {
        let (dropped, closed) = mpsc::channel();
        let mut dropped = Some(dropped);
        let sound = Sound::start(move |_| {
            Ok(Fake {
                lasts: usize::MAX,
                dropped: dropped.take(),
            })
        })
        .unwrap();
        wait(|| sound.take());
        quick(|| drop(sound));
        closed.recv_timeout(SOON).unwrap();

        let (inside, opening) = mpsc::channel();
        let (left, gone) = mpsc::channel();
        let sound = Sound::start(move |ended: &Ended| -> Result<Fake, Refusal> {
            inside.send(()).unwrap();
            ended.nap(Duration::from_secs(3600));
            left.send(()).unwrap();
            Err(refusal())
        })
        .unwrap();
        opening.recv_timeout(SOON).unwrap();
        quick(|| drop(sound));
        gone.recv_timeout(SOON).unwrap();
    }

    #[test]
    fn old_packets_are_dropped_and_never_pile_up() {
        let ended = Ended(Arc::default());
        let sound = Sound(ended.0.clone());
        for _ in 0..KEPT * 3 {
            keep(&ended, packet(Instant::now() - EXPIRY));
        }
        assert_eq!(sound.0.ready().packets.len(), KEPT);
        assert!(sound.take().is_none());
        keep(&ended, packet(Instant::now()));
        // The host's log hears of it with the next packet, and once.
        let next = sound.take().unwrap();
        assert!(!next.late() && next.skipped >= EXPIRY);
        keep(&ended, packet(Instant::now()));
        assert_eq!(sound.take().unwrap().skipped, Duration::ZERO);
        assert!(sound.take().is_none());
    }

    #[test]
    fn all_that_is_ready_comes_at_once_and_what_was_dropped_with_the_first() {
        let ended = Ended(Arc::default());
        let sound = Sound(ended.0.clone());
        assert!(sound.take_all().is_empty());
        keep(&ended, packet(Instant::now() - EXPIRY));
        let start = Instant::now();
        for _ in 1..KEPT {
            keep(&ended, packet(Instant::now()));
        }
        let all = sound.take_all();
        assert_eq!(all.len(), KEPT - 1);
        assert!(all[0].skipped >= EXPIRY && all[0].captured >= start);
        assert!(all[1..].iter().all(|next| next.skipped.is_zero()));
        assert!(all.windows(2).all(|two| two[0].captured <= two[1].captured));
        assert!(sound.take_all().is_empty());
    }
}
