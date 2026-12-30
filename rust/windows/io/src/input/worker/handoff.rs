//! The ENet control loop orders guest releases before admitting new input.
//! Carry that ordering across its workers without waiting on the control loop.
use super::*;
use std::cell::RefCell;
use std::sync::{Condvar, Mutex};

struct Release {
    deadline: Instant,
    done: Mutex<bool>,
    wake: Condvar,
}

// One control loop owns all its peers. Keep only outstanding releases, never
// the peer or its devices. A new peer can join in the middle of a handoff.
#[derive(Default)]
struct Transfers {
    generation: u64,
    waiting: Vec<Weak<Release>>,
}

thread_local! {
    static TRANSFERS: RefCell<Transfers> = RefCell::default();
}

impl Release {
    fn register() -> Arc<Self> {
        let release = Arc::new(Self {
            deadline: Instant::now() + Duration::from_millis(100),
            done: Mutex::new(false),
            wake: Condvar::new(),
        });
        TRANSFERS.with_borrow_mut(|list| {
            list.generation = list.generation.wrapping_add(1);
            list.waiting.retain(|entry| entry.strong_count() > 0);
            list.waiting.push(Arc::downgrade(&release));
        });
        release
    }

    fn finish(&self) {
        *self.done.lock().unwrap() = true;
        self.wake.notify_all();
    }

    fn wait(&self) -> bool {
        let left = self.deadline.saturating_duration_since(Instant::now());
        let (done, _) = self
            .wake
            .wait_timeout_while(self.done.lock().unwrap(), left, |done| !*done)
            .unwrap();
        *done
    }
}

impl Desktop {
    pub(super) fn follow_transfers(&mut self) {
        TRANSFERS.with_borrow(|list| {
            if self.generation == list.generation {
                return;
            }
            self.generation = list.generation;
            for release in list.waiting.iter().filter_map(Weak::upgrade) {
                self.update(move |_| {
                    if !release.wait() {
                        tracing::warn!("previous input holder did not release within 100 ms");
                    }
                });
            }
        });
    }
}

impl Injector {
    /// Called only when another player takes the pointer or a guest loses
    /// permission. Shared keyboard state survives a pointer-only transfer.
    pub fn release_for_handoff(&mut self, keyboard: bool) {
        let release = if keyboard {
            Self::release_keyboard_mouse
        } else {
            Self::release_mouse
        };
        let Some(worker) = &self.desktop else {
            release(self);
            return;
        };
        let Some(queue) = worker.queue.upgrade() else {
            return;
        };
        let notice = Release::register();
        queue.revoke(
            keyboard,
            Work::Update(Box::new(move |device| {
                release(device);
                notice.finish();
            })),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_release_has_one_deadline_for_all_waiters() {
        let release = Release {
            deadline: Instant::now(),
            done: Mutex::new(false),
            wake: Condvar::new(),
        };
        assert!(!release.wait());
        release.finish();
        assert!(release.wait());
    }
}
