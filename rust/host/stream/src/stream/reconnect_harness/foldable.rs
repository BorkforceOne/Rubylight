//! A foldable's virtual display for the loopback harness: the real requests, worker and fence,
//! with a number in place of Windows' display size.
use crate::state::Session;
use butterpollo_media_policy::screen_change::desktop::{Change, Placed, Prepared, Shown};
use butterpollo_media_policy::screen_change::fence::Fence;
use butterpollo_media_policy::screen_change::{Reason, ScreenChanges, Size, worker};
use butterpollo_media_policy::topology::Position;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub struct Foldable {
    pub screens: [Size; 2],
    /// What the display shows.
    pub size: Mutex<Size>,
    /// How often its size was set.
    pub sets: AtomicUsize,
    /// Windows refuses every new size.
    pub refuses: AtomicBool,
    fence: Fence,
}

impl Foldable {
    pub fn new(screens: [Size; 2]) -> Arc<Self> {
        Arc::new(Self {
            screens,
            size: Mutex::new(screens[0]),
            sets: AtomicUsize::new(0),
            refuses: AtomicBool::new(false),
            fence: Fence::default(),
        })
    }

    /// One pass of the stream's loop: the capture parks while the display changes, the picture
    /// has the size the client asked for last, and every picture is a keyframe.
    pub(super) fn feed(&self, s: &Session) {
        let changes = &s.screen_changes;
        self.fence
            .park(Instant::now() + Duration::from_secs(10), || s.stopping());
        if changes.asks_picture() {
            let mode = s.reconfigure.lock().unwrap().requested();
            changes.picture((mode.width, mode.height), true);
        }
        if changes.awaits_keyframe() {
            changes.submitted(*self.size.lock().unwrap());
            changes.keyframe();
        }
    }

    /// Follows the requests of `s` until the result is dropped.
    pub(super) fn follow(self: &Arc<Self>, s: &Session) -> Follower {
        let changes = s.screen_changes.clone();
        changes.open(self.screens, Arc::new(|| {}));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = thread::spawn({
            let (changes, stop, display) = (changes.clone(), stop.clone(), self.clone());
            move || {
                while !stop.load(Ordering::Acquire) {
                    worker::run(&changes, &display.fence, &mut Windows(&display));
                    thread::sleep(Duration::from_millis(5));
                }
            }
        });
        Follower {
            changes,
            stop,
            worker: Some(worker),
        }
    }

    fn set(&self, size: Size) {
        self.sets.fetch_add(1, Ordering::AcqRel);
        *self.size.lock().unwrap() = size;
    }
}

pub(super) struct Follower {
    changes: Arc<ScreenChanges>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.changes.end();
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Windows<'a>(&'a Foldable);

impl worker::Display for Windows<'_> {
    fn prepare(&mut self, to: Size) -> Result<Prepared, Reason> {
        let size = *self.0.size.lock().unwrap();
        if size == to {
            return Ok(Prepared::There);
        }
        let display = Placed {
            id: "foldable".into(),
            position: Position { x: 0, y: 0 },
            size,
            refresh: (60, 1),
            primary: true,
        };
        Ok(Prepared::Ready(Box::new(Change {
            from: Shown {
                display,
                active: size,
                hdr: false,
                scale: None,
                others: Vec::new(),
            },
            to,
        })))
    }
    fn is_ours(&mut self) -> Result<(), Reason> {
        Ok(())
    }
    fn untouched(&mut self, _: &Change) -> Result<(), Reason> {
        Ok(())
    }
    fn apply(&mut self, change: &Change) -> Result<(), Reason> {
        if self.0.refuses.load(Ordering::Acquire) {
            return Err(Reason::WindowsRefused);
        }
        self.0.set(change.to);
        Ok(())
    }
    fn restore(&mut self, change: &Change) -> Result<(), Reason> {
        let back = change.from.display.size;
        if *self.0.size.lock().unwrap() != back {
            self.0.set(back);
        }
        Ok(())
    }
    fn leave(&mut self, _: &Change, _: bool) {}
    fn keep(&mut self, _: &Change) {}
    fn give_up(&mut self, _: &Change) {}
    fn pause_input(&mut self) {}
    fn resume_input(&mut self) {}
    fn waiting(&self) -> bool {
        false
    }
}
