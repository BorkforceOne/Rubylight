//! Per-peer desktop work. Never hold the mailbox while calling a driver or
//! waiting for the global order of key and button changes.
use super::*;
use butterpollo_input_policy::input::Batch;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};

// After a quarter second without service avoid replaying old clicks.
const MAX_AGE: Duration = Duration::from_millis(250);
const MAX_EVENTS: usize = 1024;
const MAX_COMMANDS: usize = 256;
const PART: usize = 64;

/// An old queue timestamp alone cannot distinguish a long paste from a hang.
/// Check service gaps, including time spent waiting for another injector.
#[derive(Default)]
pub(super) struct Progress {
    last: Option<Instant>,
    stalled_until: Option<Instant>,
}

impl Progress {
    pub fn finished(&mut self, started: Instant, now: Instant) {
        if now.saturating_duration_since(started) >= MAX_AGE {
            self.stalled_until = Some(now);
        }
        self.last = Some(now);
    }

    pub fn current(&self, queued: Instant, now: Instant) -> bool {
        self.stalled_until.is_none_or(|until| queued >= until)
            && now.saturating_duration_since(self.last.map_or(queued, |last| last.max(queued)))
                < MAX_AGE
    }
}

pub(super) struct Input {
    pub events: Vec<Event>,
    pub received: Option<Instant>,
    pub queued: Instant,
}

impl Input {
    /// Do not replay an old press or wheel tick. A held key without an up
    /// stays held. Keep releases and the final pointer position.
    pub fn retain_releases(&mut self) {
        let mut final_position = self
            .events
            .iter()
            .rposition(|event| matches!(event, Event::Absolute { .. }));
        self.events.retain_mut(|event| {
            let at = final_position;
            final_position = final_position.and_then(|n| n.checked_sub(1));
            match event {
                Event::Keyboard { down, .. } | Event::MouseButton { down, .. } => !*down,
                Event::Relative { .. } => at.is_none(),
                Event::Absolute { .. } => at == Some(0),
                Event::Touch { event, .. } | Event::Pen { event, .. } => {
                    matches!(*event, 2 | 4 | 6 | 7)
                }
                Event::Touchpad {
                    buttons,
                    contacts,
                    contacts_len,
                    ..
                } => {
                    let mut count = 0;
                    for index in 0..usize::from(*contacts_len) {
                        if matches!(contacts[index].event, 2 | 4 | 6 | 7) {
                            contacts[count] = contacts[index];
                            count += 1;
                        }
                    }
                    *contacts_len = count as u8;
                    if count > 0 {
                        *buttons = 0;
                    }
                    *buttons == 0
                }
                _ => false,
            }
        });
    }

    fn merge(&mut self, event: &Event) -> bool {
        // Skip allows independent fingers in the same gesture to interleave.
        // Keys, button edges and contact transitions always stop this search.
        for prior in self.events.iter_mut().rev() {
            match prior.merge(event) {
                Batch::Merged => return true,
                Batch::Skip => continue,
                Batch::Stop => break,
            }
        }
        false
    }

    fn edges(&self) -> usize {
        self.events
            .iter()
            .filter(|e| !matches!(e, Event::Text(_)))
            .count()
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
    updates: usize,
    active: Option<Instant>,
    // These are periodic maintenance, not barriers between moves.
    refresh: Option<bool>,
    closed: bool,
}

impl Pending {
    fn push(&mut self, work: Work) -> bool {
        if self.closed {
            return false;
        }
        match work {
            Work::Input(input) => {
                // A paste may contain many thousands of packets. Let it drain
                // in small parts for as long as the driver is progressing.
                if self.commands.len() > MAX_EVENTS / PART + self.updates
                    && self
                        .active
                        .is_some_and(|at| input.queued.saturating_duration_since(at) >= MAX_AGE)
                {
                    self.reset();
                }
                self.append(input);
            }
            Work::Update(_) => {
                self.updates += 1;
                self.commands.push_back(work);
            }
        }
        if self.events > MAX_EVENTS || self.updates > MAX_COMMANDS {
            self.reset();
        }
        true
    }

    fn append(&mut self, input: Input) {
        // Keep the producer's allocation on an idle queue.
        if input.events.len() <= PART && !matches!(self.commands.back(), Some(Work::Input(_))) {
            self.events += input.edges();
            self.commands.push_back(Work::Input(input));
            return;
        }
        for event in input.events {
            if let Some(Work::Input(batch)) = self.commands.back_mut() {
                if batch.merge(&event) {
                    continue;
                }
                if batch.events.len() < PART {
                    self.events += usize::from(!matches!(event, Event::Text(_)));
                    batch.events.push(event);
                    continue;
                }
            }
            self.events += usize::from(!matches!(event, Event::Text(_)));
            self.commands.push_back(Work::Input(Input {
                events: vec![event],
                received: input.received,
                queued: input.queued,
            }));
        }
    }

    fn reset(&mut self) {
        // Keep layout and permission updates when discarding a flood of
        // presses. A flood of the updates themselves must also remain bounded.
        if self.updates >= MAX_COMMANDS {
            self.commands.clear();
            self.updates = 0;
        } else {
            self.commands.retain(|cmd| matches!(cmd, Work::Update(_)));
        }
        self.events = 0;
        self.commands
            .push_front(Work::Update(Box::new(Injector::release_keyboard_mouse)));
        self.updates += 1;
    }

    fn next(&mut self) -> Option<Work> {
        let work = self.commands.pop_front()?;
        match &work {
            Work::Input(input) => self.events -= input.edges(),
            Work::Update(_) => self.updates -= 1,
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
    pub fn opening() -> Self {
        let queue = Self::default();
        queue.pending.lock().unwrap().active = Some(Instant::now());
        queue
    }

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
                !(is_keyboard_mouse(need) || keyboard && need == KEYBOARD_PERMISSION)
            });
            remaining += batch.edges();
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

    pub fn refresh(&self, suspended: bool) -> bool {
        let mut pending = self.pending.lock().unwrap();
        if pending.refresh.replace(suspended).is_none() {
            self.wake.notify_one();
        }
        pending
            .active
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(1))
    }

    pub fn next(&self, due: Option<Instant>) -> Option<(Option<Work>, Option<bool>)> {
        let mut pending = self.pending.lock().unwrap();
        pending.active = None;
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
        pending.active = Some(Instant::now());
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
                    assert!(Progress::default().current(batch.queued, done));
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
    fn control_tick_detects_a_stall_even_with_no_new_packets() {
        let queue = Queue::opening();
        assert!(!queue.refresh(false));
        queue.pending.lock().unwrap().active = Some(Instant::now() - Duration::from_secs(2));
        assert!(queue.refresh(false));
        assert!(matches!(queue.next(None), Some((None, Some(false)))));
        assert!(!queue.refresh(false));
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
        assert!(!Progress::default().current(batch.queued, now + MAX_AGE));
    }
    #[test]
    fn long_paste_advances_in_small_parts_while_a_three_ms_driver_makes_progress() {
        let start = Instant::now();
        let mut pending = Pending::default();
        let expected = "aBこんにちは🚀𝄞"
            .chars()
            .cycle()
            .take(5000)
            .collect::<String>();
        for ch in expected.chars() {
            assert!(pending.push(input(Event::Text(ch.to_string()), start)));
        }
        let mut delivered = String::new();
        let mut progress = Progress::default();
        let mut now = start;
        while let Some(Work::Input(batch)) = pending.next() {
            assert!(batch.events.len() <= 64);
            assert!(progress.current(batch.queued, now));
            let started = now;
            for event in batch.events {
                let Event::Text(text) = event else { panic!() };
                delivered.push_str(&text);
                now += Duration::from_millis(3);
            }
            progress.finished(started, now);
        }
        assert_eq!(now - start, Duration::from_secs(15));
        assert_eq!(delivered, expected);
    }

    #[test]
    fn ten_fingers_during_three_seconds_of_stall_keep_the_latest_positions() {
        let start = Instant::now();
        let mut queue = Pending::default();
        for tick in 0..360 {
            for id in 0..10 {
                assert!(queue.push(input(
                    Event::Touch {
                        event: 3,
                        id,
                        x: tick as f32 / 360.,
                        y: 0.,
                        pressure: 0.,
                        major: 0.,
                        minor: 0.,
                        rotation: 0,
                    },
                    start + Duration::from_micros(tick * 1_000_000 / 120)
                )));
            }
        }
        let Some(Work::Input(batch)) = queue.next() else {
            panic!()
        };
        assert_eq!(batch.events.len(), 10);
        for (finger, event) in batch.events.iter().enumerate() {
            assert!(
                matches!(event,Event::Touch{id,x,..} if *id as usize == finger && *x == 359./360.)
            );
        }
        assert!(queue.next().is_none());
    }

    #[test]
    fn overflow_releases_and_accepts_fresh_input_without_reconnect() {
        let now = Instant::now();
        let mut queue = Pending::default();
        for _ in 0..=MAX_EVENTS {
            assert!(queue.push(input(
                Event::MouseButton {
                    button: 1,
                    down: true
                },
                now
            )));
        }
        assert!(queue.push(input(Event::Relative { x: 1, y: 0 }, now)));
        assert!(matches!(queue.next(), Some(Work::Update(_))));
        let Some(Work::Input(batch)) = queue.next() else {
            panic!()
        };
        assert_eq!(batch.events, [Event::Relative { x: 1, y: 0 }]);
    }
}
