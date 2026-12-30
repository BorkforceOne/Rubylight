//! Per-peer desktop work. Never hold the mailbox while calling a driver or
//! waiting for the global order of key and button changes.
use super::*;
use butterpollo_input_policy::input::Batch;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};

// A quarter second without service is a stall. Release what the game saw
// instead of replaying old clicks after an unlock or a driver restart.
const MAX_AGE: Duration = Duration::from_millis(250);
const MAX_EVENTS: usize = 1024;
const MAX_COMMANDS: usize = 256;

pub(super) struct Input {
    pub events: Vec<Event>,
    pub received: Option<Instant>,
    pub queued: Instant,
}

impl Input {
    pub fn fresh(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.queued) < MAX_AGE
    }

    fn extend(&mut self, events: Vec<Event>) {
        for event in events {
            // Only neighbours can merge. Wire rules check delta overflow,
            // wheel axis, coordinate space and contact transitions.
            if !self
                .events
                .last_mut()
                .is_some_and(|last| last.merge(&event) == Batch::Merged)
            {
                self.events.push(event);
            }
        }
    }
}

pub(super) enum Work {
    Input(Input),
    Update(Box<dyn FnOnce(&mut Injector) + Send>),
}

#[derive(Default)]
struct Pending {
    commands: VecDeque<Work>,
    events: usize,
    // These are periodic maintenance, not barriers between moves.
    refresh: Option<bool>,
    closed: bool,
}

impl Pending {
    fn push(&mut self, work: Work) -> bool {
        if self.closed {
            return false;
        }
        if let Work::Input(input) = work {
            if let Some(Work::Input(batch)) = self.commands.back_mut() {
                self.events -= batch.events.len();
                batch.extend(input.events);
                self.events += batch.events.len();
            } else {
                self.events += input.events.len();
                self.commands.push_back(Work::Input(input));
            }
        } else {
            self.commands.push_back(work);
        }
        if self.events > MAX_EVENTS || self.commands.len() > MAX_COMMANDS {
            // Only a flood of unmergeable edges or state changes can reach
            // this bound. Close and let the injector release its held state.
            self.commands.clear();
            self.closed = true;
            return false;
        }
        true
    }

    fn next(&mut self) -> Option<Work> {
        let work = self.commands.pop_front()?;
        if let Work::Input(input) = &work {
            self.events -= input.events.len();
        }
        Some(work)
    }
}

#[derive(Default)]
pub(super) struct Queue {
    pending: Mutex<Pending>,
    wake: Condvar,
}

impl Queue {
    pub fn push(&self, work: Work) -> bool {
        let accepted = self.pending.lock().unwrap().push(work);
        self.wake.notify_one();
        accepted
    }

    pub fn revoke(&self, keyboard: bool, release: Work) {
        use butterpollo_input_policy::input::{KEYBOARD_PERMISSION, required_permission};
        use butterpollo_session::multiclient::is_keyboard_mouse;
        let mut pending = self.pending.lock().unwrap();
        let mut remaining = 0;
        pending.commands.retain_mut(|work| {
            let Work::Input(batch) = work else {
                return true;
            };
            batch.events.retain(|event| {
                let need = required_permission(event);
                !is_keyboard_mouse(need) && !(keyboard && need == KEYBOARD_PERMISSION)
            });
            remaining += batch.events.len();
            !batch.events.is_empty()
        });
        pending.events = remaining;
        pending.push(release);
        self.wake.notify_one();
    }

    pub fn close(&self) {
        self.pending.lock().unwrap().closed = true;
        self.wake.notify_one();
    }

    pub fn refresh(&self, suspended: bool) {
        let mut pending = self.pending.lock().unwrap();
        if pending.refresh.replace(suspended).is_none() {
            self.wake.notify_one();
        }
    }

    pub fn next(&self, due: Option<Instant>) -> Option<(Option<Work>, Option<bool>)> {
        let mut pending = self.pending.lock().unwrap();
        while !pending.closed && pending.commands.is_empty() && pending.refresh.is_none() {
            if let Some(due) = due {
                let left = due.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                pending = self.wake.wait_timeout(pending, left).unwrap().0;
            } else {
                pending = self.wake.wait(pending).unwrap();
            }
        }
        if pending.closed && pending.commands.is_empty() {
            return None;
        }
        Some((pending.next(), pending.refresh.take()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(event: Event, queued: Instant) -> Work {
        Work::Input(Input {
            events: vec![event],
            received: Some(queued),
            queued,
        })
    }

    #[test]
    fn slow_driver_does_not_accumulate_mouse_delay_or_cross_a_click() {
        let start = Instant::now();
        for delay in [2, 5, 20] {
            let mut queue = Pending::default();
            let mut sum = 0;
            let mut edges = Vec::new();
            for tick in 0..=1000 {
                let now = start + Duration::from_millis(tick);
                if tick < 1000 {
                    if matches!(tick, 317 | 743) {
                        assert!(queue.push(input(
                            Event::MouseButton {
                                button: 1,
                                down: tick == 317
                            },
                            now
                        )));
                    }
                    assert!(queue.push(input(Event::Relative { x: 1, y: 0 }, now)));
                }
                assert!(queue.commands.len() <= 1);
                if tick % delay == 0
                    && let Some(Work::Input(batch)) = queue.next()
                {
                    let done = now + Duration::from_millis(delay);
                    assert!(done - batch.received.unwrap() <= Duration::from_millis(2 * delay));
                    assert!(batch.fresh(done));
                    for event in batch.events {
                        match event {
                            Event::Relative { x, .. } => sum += i32::from(x),
                            Event::MouseButton { down, .. } => edges.push((sum, down)),
                            _ => unreachable!(),
                        }
                    }
                }
            }
            assert_eq!(sum, 1000);
            assert_eq!(edges, [(317, true), (743, false)]);
            assert!(queue.next().is_none());
        }
    }

    #[test]
    fn only_adjacent_motion_merges_and_refresh_is_not_a_barrier() {
        let queue = Queue::default();
        let now = Instant::now();
        let position = |x| Event::Absolute {
            x,
            y: 3,
            width: 160,
            height: 90,
        };
        let scroll = |amount| Event::Scroll {
            amount,
            horizontal: false,
        };
        let key = Event::Keyboard {
            key: 65,
            down: true,
            flags: 0,
            modifiers: 0,
        };
        for event in [
            position(1),
            position(2),
            scroll(3),
            scroll(4),
            key.clone(),
            scroll(5),
        ] {
            assert!(queue.push(input(event, now)));
            queue.refresh(false);
        }
        let (Some(Work::Input(batch)), tick) = queue.next(None).unwrap() else {
            panic!()
        };
        assert_eq!(batch.events, [position(2), scroll(7), key, scroll(5)]);
        assert_eq!(tick, Some(false));
        assert!(matches!(queue.next(Some(now)), Some((None, None))));
        assert!(!batch.fresh(now + MAX_AGE));
    }
}
