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
// Even 10 ms per character should allow another player to use SEND_ORDER
// well before a quarter second passes.
const PART: usize = 16;

#[derive(Default)]
pub(super) struct Dropped {
    pub events: usize,
    pub characters: usize,
}

impl Dropped {
    fn record(&mut self, e: &Event) {
        self.events += 1;
        if let Event::Text(text) = e {
            self.characters += text.chars().count();
        }
    }
}

/// An old queue timestamp alone cannot distinguish a long paste from a hang.
/// Check service gaps, including time spent waiting for another injector.
#[derive(Default)]
pub(super) struct Progress {
    last: Option<Instant>,
    stalled_until: Option<Instant>,
}

impl Progress {
    pub fn opened() -> Self {
        Self {
            last: Some(Instant::now()),
            stalled_until: None,
        }
    }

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
    /// Keep motion on both sides of each release. The pointer must be at
    /// the drop target when the button goes up, even if it moved on later.
    pub fn retain_releases(&mut self, mut pad_buttons: u8) -> Dropped {
        let mut dropped = Dropped::default();
        self.events.retain_mut(|event| {
            let keep = match event {
                Event::Keyboard { down, .. } | Event::MouseButton { down, .. } => !*down,
                Event::Relative { .. } | Event::Absolute { .. } => true,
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
                    // A contact can lift while another finger holds the click.
                    // Accept releases only, never resurrect a stale press.
                    *buttons &= pad_buttons;
                    let released = *buttons != pad_buttons;
                    pad_buttons = *buttons;
                    count > 0 || released
                }
                _ => false,
            };
            if !keep {
                dropped.record(event);
            }
            keep
        });
        dropped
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
    dropped: Dropped,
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
        let single = |e: &Event| !matches!(e, Event::Text(s) if s.chars().nth(1).is_some());
        if input.events.len() <= PART
            && input.events.iter().all(single)
            && !matches!(self.commands.back(), Some(Work::Input(_)))
        {
            self.events += input.edges();
            self.commands.push_back(Work::Input(input));
            return;
        }
        for event in input.events {
            if let Event::Text(text) = &event
                && !single(&event)
            {
                // A wire packet can also contain several UTF-8 characters.
                for ch in text.chars() {
                    self.append_event(Event::Text(ch.to_string()), input.received, input.queued);
                }
            } else {
                self.append_event(event, input.received, input.queued);
            }
        }
    }

    fn append_event(&mut self, event: Event, received: Option<Instant>, queued: Instant) {
        if let Some(Work::Input(batch)) = self.commands.back_mut() {
            if batch.merge(&event) {
                return;
            }
            if batch.events.len() < PART {
                self.events += usize::from(!matches!(event, Event::Text(_)));
                batch.events.push(event);
                return;
            }
        }
        self.events += usize::from(!matches!(event, Event::Text(_)));
        self.commands.push_back(Work::Input(Input {
            events: vec![event],
            received,
            queued,
        }));
    }

    fn reset(&mut self) {
        for work in &self.commands {
            if let Work::Input(batch) = work {
                for event in &batch.events {
                    self.dropped.record(event);
                }
            }
        }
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
        use butterpollo_input_policy::input::required_permission;
        use butterpollo_session::multiclient::is_keyboard_mouse;
        let mut pending = self.pending.lock().unwrap();
        let mut remaining = 0;
        pending.commands.retain_mut(|work| {
            let Work::Input(batch) = work else {
                return true;
            };
            if keyboard {
                return false;
            }
            batch
                .events
                .retain(|event| !is_keyboard_mouse(required_permission(event)));
            remaining += batch.edges();
            !batch.events.is_empty()
        });
        pending.events = remaining;
        // The new holder waits for this release. A paste may take seconds.
        if pending.push(release) {
            pending.commands.rotate_right(1);
        }
        self.wake.notify_one();
    }

    pub fn close(&self) {
        let mut pending = self.pending.lock().unwrap();
        pending.closed = true;
        // Keep outstanding handoff notifications. The injector itself
        // releases any controls still held when the worker exits.
        pending
            .commands
            .retain(|work| matches!(work, Work::Update(_)));
        pending.events = 0;
        self.wake.notify_one();
    }

    pub fn record_drops(&self, dropped: Dropped) {
        if dropped.events != 0 {
            let mut pending = self.pending.lock().unwrap();
            pending.dropped.events += dropped.events;
            pending.dropped.characters += dropped.characters;
        }
    }

    pub fn refresh(&self, suspended: bool) -> (bool, Dropped) {
        let mut pending = self.pending.lock().unwrap();
        if pending.refresh.replace(suspended).is_none() {
            self.wake.notify_one();
        }
        let stalled = pending
            .active
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(1));
        (stalled, std::mem::take(&mut pending.dropped))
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
        assert!(!queue.refresh(false).0);
        queue.pending.lock().unwrap().active = Some(Instant::now() - Duration::from_secs(2));
        assert!(queue.refresh(false).0);
        assert!(matches!(queue.next(None), Some((None, Some(false)))));
        assert!(!queue.refresh(false).0);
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
    fn long_paste_advances_in_small_parts_while_a_slow_driver_makes_progress() {
        let start = Instant::now();
        let expected = "aBこんにちは🚀𝄞"
            .chars()
            .cycle()
            .take(5000)
            .collect::<String>();
        for (ms, size) in [(3, 1), (10, 1), (10, 17)] {
            let mut pending = Pending::default();
            let mut chars = expected.chars().peekable();
            while chars.peek().is_some() {
                let text = chars.by_ref().take(size).collect();
                assert!(pending.push(input(Event::Text(text), start)));
            }
            let mut delivered = String::new();
            let mut progress = Progress::default();
            let mut now = start;
            while let Some(Work::Input(batch)) = pending.next() {
                assert!(progress.current(batch.queued, now));
                let started = now;
                for event in batch.events {
                    let Event::Text(text) = event else { panic!() };
                    now += Duration::from_millis(ms * text.chars().count() as u64);
                    delivered.push_str(&text);
                }
                assert!(now - started <= Duration::from_millis(ms * 16));
                progress.finished(started, now);
            }
            assert_eq!(now - start, Duration::from_millis(5000 * ms));
            assert_eq!(delivered, expected);
        }
    }

    #[test]
    fn lifting_a_finger_keeps_the_touchpad_click_until_its_own_release() {
        use butterpollo_input_policy::virtual_hid::{Contact, MAX_CONTACTS};
        let pad = |buttons, event| Event::Touchpad {
            frame: false,
            buttons,
            width_mm: 120,
            height_mm: 90,
            contacts: [Contact {
                event,
                id: 2,
                x: 0.3,
                y: 0.5,
            }; MAX_CONTACTS],
            contacts_len: 1,
        };
        let mut batch = Input {
            events: vec![pad(1, 2), pad(0, 2), pad(1, 2), Event::Text("abc".into())],
            received: None,
            queued: Instant::now(),
        };
        let dropped = batch.retain_releases(1);
        assert_eq!(batch.events, [pad(1, 2), pad(0, 2), pad(0, 2)]);
        assert_eq!((dropped.events, dropped.characters), (1, 3));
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
        assert_eq!(queue.dropped.events, MAX_EVENTS + 1);
        assert!(matches!(queue.next(), Some(Work::Update(_))));
        let Some(Work::Input(batch)) = queue.next() else {
            panic!()
        };
        assert_eq!(batch.events, [Event::Relative { x: 1, y: 0 }]);
    }
}
