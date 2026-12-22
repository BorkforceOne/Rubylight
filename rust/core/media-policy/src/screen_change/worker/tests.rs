//! Whole changes with every event at every step: a newer request, a cancel, a device that
//! joins, a stream that ends, a Windows that fails and a picture that never comes.
use super::super::desktop::{Placed, Shown};
use super::super::*;
use super::*;
use crate::topology::Position;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::thread;

const COVER: Size = (1972, 1248);
const INNER: Size = (2448, 1848);

/// Where an event strikes: before that call of the worker, counted per change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Prepare,
    /// The n-th question whether the display is still the stream's.
    Ours(u32),
    PauseInput,
    Apply,
    Restore,
    /// The capture opened again and has no picture yet.
    Reopened,
    Keep,
    ResumeInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    None,
    Cancel,
    SameScreen,
    OtherScreen,
    CancelThenSame,
    Join,
    End,
}

/// What goes wrong by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Faults {
    prepare: Option<Reason>,
    /// `apply` fails, with the display changed or not.
    apply: Option<bool>,
    restore: bool,
    no_picture: bool,
    no_keyframe: bool,
    /// The streams never let go of the capture.
    never_parks: bool,
    /// Somebody changed the display since it was checked.
    touched: Option<Reason>,
    /// The user looks at another monitor from the mode change on.
    elsewhere: bool,
}

struct Rig {
    changes: Arc<ScreenChanges>,
    fence: Arc<Fence>,
    windows: Arc<Mutex<Size>>,
    strike: Arc<Mutex<Option<(Step, Event)>>>,
    stop: Arc<AtomicBool>,
    stream: Option<thread::JoinHandle<()>>,
}

fn encode(sequence: u32, panel: Panel) -> [u8; 12] {
    let (width, height) = [COVER, INNER][panel as usize];
    Request::Select {
        sequence,
        panel,
        width: width as u16,
        height: height as u16,
    }
    .encode()
}

/// Fires the event waiting for `step`, as the control thread or a joining device would.
fn strike(changes: &ScreenChanges, at: &Mutex<Option<(Step, Event)>>, step: Step) {
    let event = {
        let mut waiting = at.lock().unwrap();
        match *waiting {
            Some((when, event)) if when == step => {
                *waiting = None;
                event
            }
            _ => return,
        }
    };
    let now = Instant::now();
    let cancel = || changes.on_payload(now, &Request::Cancel { sequence: 2 }.encode());
    match event {
        Event::None => {}
        Event::Cancel => drop(cancel()),
        Event::SameScreen => drop(changes.on_payload(now, &encode(2, Panel::B))),
        Event::OtherScreen => drop(changes.on_payload(now, &encode(2, Panel::A))),
        Event::CancelThenSame => {
            cancel();
            changes.on_payload(now, &encode(3, Panel::B));
        }
        Event::Join => changes.close(Reason::OwnershipChanged),
        Event::End => changes.end(),
    }
}

impl Rig {
    /// `picture` is what the client's video has, whatever the desktop shows.
    fn new(faults: Faults, event: (Step, Event)) -> Self {
        let changes = Arc::new(ScreenChanges::default());
        changes.open([COVER, INNER], Arc::new(|| {}));
        let fence = Arc::new(Fence::default());
        let windows = Arc::new(Mutex::new(COVER));
        let at = Arc::new(Mutex::new(Some(event)));
        let stop = Arc::new(AtomicBool::new(false));
        // The capture and the session loop in one: they park, reopen and encode.
        let stream = thread::spawn({
            let (changes, fence) = (changes.clone(), fence.clone());
            let (windows, at, stop) = (windows.clone(), at.clone(), stop.clone());
            move || {
                while !stop.load(Ordering::Acquire) {
                    if fence.is_closed() && !faults.never_parks {
                        let soon = Instant::now() + Duration::from_secs(20);
                        fence.park(soon, || stop.load(Ordering::Acquire));
                        strike(&changes, &at, Step::Reopened);
                    }
                    if changes.asks_picture() {
                        let wanted = changes.lock().as_ref().unwrap().waiting;
                        if let Some(wanted) = wanted {
                            changes.picture(wanted.picture, true);
                        }
                    }
                    let desktop = *windows.lock().unwrap();
                    // Back on the earlier size, pictures come again.
                    let hidden = faults.elsewhere || faults.no_picture && desktop == INNER;
                    if changes.awaits_keyframe() && !hidden {
                        changes.submitted(desktop);
                        if !(faults.no_keyframe && desktop == INNER) {
                            changes.keyframe();
                        }
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
        });
        Self {
            changes,
            fence,
            windows,
            strike: at,
            stop,
            stream: Some(stream),
        }
    }

    fn display(&self, faults: Faults) -> FakeDisplay {
        FakeDisplay {
            changes: self.changes.clone(),
            fence: self.fence.clone(),
            windows: self.windows.clone(),
            strike: self.strike.clone(),
            faults,
            asked: 0,
            log: Vec::new(),
            reserved: false,
            input_paused: false,
            counted: COVER,
        }
    }

    /// Runs until nothing is left to do.
    fn drain(&self, display: &mut FakeDisplay) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while run(&self.changes, &self.fence, display).is_some() {
            assert!(Instant::now() < deadline, "the worker never finishes");
            thread::sleep(Duration::from_millis(1));
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.stream.take().unwrap().join().unwrap();
    }
}

struct FakeDisplay {
    changes: Arc<ScreenChanges>,
    fence: Arc<Fence>,
    windows: Arc<Mutex<Size>>,
    strike: Arc<Mutex<Option<(Step, Event)>>>,
    faults: Faults,
    asked: u32,
    log: Vec<&'static str>,
    reserved: bool,
    input_paused: bool,
    /// The size resumes, layouts and later changes start from.
    counted: Size,
}

impl FakeDisplay {
    fn step(&mut self, name: &'static str, step: Step) {
        self.log.push(name);
        strike(&self.changes, &self.strike, step);
    }
    fn count(&self, name: &str) -> usize {
        self.log.iter().filter(|entry| **entry == name).count()
    }
}

fn shown(size: Size) -> Shown {
    Shown {
        display: Placed {
            id: "own".into(),
            position: Position { x: 0, y: 0 },
            size,
            refresh: (480, 1),
            primary: true,
        },
        active: size,
        hdr: false,
        scale: None,
        others: Vec::new(),
    }
}

impl Display for FakeDisplay {
    fn prepare(&mut self, to: Size) -> Result<Prepared, Reason> {
        self.asked = 0;
        self.step("prepare", Step::Prepare);
        assert!(!self.reserved, "one change at a time");
        if let Some(reason) = self.faults.prepare {
            return Err(reason);
        }
        let now = *self.windows.lock().unwrap();
        if now == to {
            return Ok(Prepared::There);
        }
        self.reserved = true;
        Ok(Prepared::Ready(Box::new(Change {
            from: shown(now),
            to,
        })))
    }
    fn is_ours(&mut self) -> Result<(), Reason> {
        self.asked += 1;
        self.step("ours", Step::Ours(self.asked));
        if self.faults.elsewhere && self.count("apply") > 0 {
            return Err(Reason::Ineligible);
        }
        Ok(())
    }
    fn untouched(&mut self, _: &Change) -> Result<(), Reason> {
        assert_eq!(
            self.count("apply"),
            self.count("keep") + self.count("restore")
        );
        self.faults.touched.map_or(Ok(()), Err)
    }
    fn apply(&mut self, change: &Change) -> Result<(), Reason> {
        self.step("apply", Step::Apply);
        assert!(self.reserved && self.input_paused);
        assert!(self.fence.is_closed(), "no capture meets the change");
        if self.faults.apply != Some(false) {
            *self.windows.lock().unwrap() = change.to;
        }
        match self.faults.apply {
            Some(_) => Err(Reason::WindowsRefused),
            None => Ok(()),
        }
    }
    fn restore(&mut self, change: &Change) -> Result<(), Reason> {
        self.step("restore", Step::Restore);
        assert!(self.reserved && self.input_paused);
        assert!(self.fence.is_closed());
        if self.faults.restore {
            return Err(Reason::RollbackUnverified);
        }
        *self.windows.lock().unwrap() = change.from.display.size;
        Ok(())
    }
    fn leave(&mut self, change: &Change, unused: bool) {
        self.log.push("leave");
        assert_eq!(unused, self.count("restore") == 0);
        assert_eq!(*self.windows.lock().unwrap(), change.from.display.size);
        self.reserved = false;
    }
    fn keep(&mut self, change: &Change) {
        self.step("keep", Step::Keep);
        assert_eq!(*self.windows.lock().unwrap(), change.to);
        self.counted = change.to;
        self.reserved = false;
    }
    fn give_up(&mut self, _: &Change) {
        self.log.push("give up");
        self.reserved = false;
    }
    fn pause_input(&mut self) {
        self.step("pause", Step::PauseInput);
        self.input_paused = true;
    }
    fn resume_input(&mut self) {
        self.step("resume", Step::ResumeInput);
        assert!(!self.fence.is_closed(), "the capture opens first");
        self.input_paused = false;
    }
    fn waiting(&self) -> bool {
        false
    }
}

/// Every answer sent, by sequence.
fn answers(changes: &ScreenChanges) -> BTreeMap<u32, Outcome> {
    let mut all = BTreeMap::new();
    while let Some(answer) = changes.take() {
        let earlier = all.insert(answer.sequence, answer);
        assert_eq!(earlier, None, "one answer for each request");
    }
    all
}

fn play(faults: Faults, event: (Step, Event)) -> (Rig, FakeDisplay, BTreeMap<u32, Outcome>) {
    let rig = Rig::new(faults, event);
    let mut display = rig.display(faults);
    rig.changes.on_payload(Instant::now(), &encode(1, Panel::B));
    rig.drain(&mut display);
    // What a request that came with the very last step still asks for.
    let answered = answers(&rig.changes);
    assert!(!display.reserved, "{:?}", display.log);
    assert!(!display.input_paused && !rig.fence.is_closed());
    (rig, display, answered)
}

const STEPS: [Step; 12] = [
    Step::Prepare,
    Step::Ours(1),
    Step::PauseInput,
    Step::Ours(2),
    Step::Apply,
    Step::Ours(3),
    Step::Reopened,
    Step::Ours(4),
    Step::Keep,
    Step::ResumeInput,
    Step::Restore,
    Step::Ours(5),
];

#[test]
fn a_change_without_trouble_is_one_mode_change() {
    let (rig, display, answered) = play(Faults::default(), (Step::Prepare, Event::None));
    assert_eq!(*rig.windows.lock().unwrap(), INNER);
    assert_eq!(display.counted, INNER);
    assert_eq!(
        display.log,
        [
            "prepare", "ours", "pause", "ours", "apply", "ours", "ours", "keep", "resume"
        ]
    );
    let answer = answered[&1];
    assert_eq!(answer.reason, Reason::Applied);
    assert_eq!(answer.display, Some((Panel::B, 2448, 1848)));
}

/// One change with one event, and everything that must hold afterwards.
fn the_last_word_wins(step: Step, event: Event) {
    let what = format!("{event:?} at {step:?}");
    let (rig, display, answered) = play(Faults::default(), (step, event));
    let struck = rig.strike.lock().unwrap().is_none();
    let windows = *rig.windows.lock().unwrap();
    assert_eq!(windows, display.counted, "{what}: {:?}", display.log);
    assert!(display.count("give up") == 0, "{what}");
    let expected: &[u32] = match event {
        _ if !struck => &[1],
        Event::Cancel | Event::SameScreen | Event::OtherScreen => &[1, 2],
        Event::CancelThenSame => &[1, 2, 3],
        Event::Join => &[1],
        // Answers from before the end may still be there.
        Event::End | Event::None => &[],
    };
    if event != Event::End || !struck {
        let sequences: Vec<u32> = answered.keys().copied().collect();
        assert_eq!(sequences, expected, "{what}: {:?}", display.log);
        let last = answered.values().next_back().unwrap();
        let size = last.display.map(|(_, w, h)| (u32::from(w), u32::from(h)));
        assert_eq!(size, Some(windows), "{what}: the last answer is the truth");
    }
    let wanted = match event {
        _ if !struck => INNER,
        Event::SameScreen | Event::CancelThenSame => INNER,
        Event::OtherScreen => COVER,
        // Done before the event came: it stays.
        Event::Cancel | Event::Join | Event::End
            if matches!(step, Step::Keep | Step::ResumeInput)
                && display.count("restore") == 0
                && display.count("apply") == 1 =>
        {
            INNER
        }
        _ => COVER,
    };
    assert_eq!(windows, wanted, "{what}: {:?}", display.log);
    // Forth and back at most, and forth again only when asked again.
    let most = if event == Event::CancelThenSame { 2 } else { 1 };
    let applied = display.count("apply");
    let back = usize::from(event == Event::OtherScreen && display.count("restore") == 0);
    assert!(applied <= most + back, "{what}: {:?}", display.log);
}

#[test]
fn whatever_comes_whenever_the_last_word_wins() {
    let events = [
        Event::Cancel,
        Event::SameScreen,
        Event::OtherScreen,
        Event::CancelThenSame,
        Event::Join,
        Event::End,
    ];
    // Each case mostly waits, on a rig of its own: all steps of an event run side by side.
    for event in events {
        thread::scope(|cases| {
            for step in STEPS {
                cases.spawn(move || the_last_word_wins(step, event));
            }
        });
    }
}

#[test]
fn before_the_display_changed_a_dropped_change_touches_nothing() {
    for step in [Step::Prepare, Step::Ours(1), Step::PauseInput] {
        for event in [Event::Cancel, Event::OtherScreen, Event::Join, Event::End] {
            let (_rig, display, _) = play(Faults::default(), (step, event));
            assert_eq!(
                (display.count("apply"), display.count("restore")),
                (0, 0),
                "{event:?} at {step:?}"
            );
        }
    }
}

#[test]
fn every_failure_leaves_the_stream_on_the_earlier_screen() {
    let cases = [
        (
            Faults {
                apply: Some(true),
                ..Default::default()
            },
            Reason::WindowsRefused,
        ),
        (
            Faults {
                apply: Some(false),
                ..Default::default()
            },
            Reason::WindowsRefused,
        ),
        (
            Faults {
                no_picture: true,
                ..Default::default()
            },
            Reason::CaptureTimeout,
        ),
        (
            Faults {
                no_keyframe: true,
                ..Default::default()
            },
            Reason::EncoderFailed,
        ),
        (
            Faults {
                never_parks: true,
                ..Default::default()
            },
            Reason::CaptureTimeout,
        ),
        (
            Faults {
                touched: Some(Reason::Drift),
                ..Default::default()
            },
            Reason::Drift,
        ),
        (
            Faults {
                elsewhere: true,
                ..Default::default()
            },
            Reason::Ineligible,
        ),
    ];
    for (faults, reason) in cases {
        let (rig, display, answered) = play(faults, (Step::Keep, Event::None));
        assert_eq!(*rig.windows.lock().unwrap(), COVER, "{faults:?}");
        assert_eq!(display.counted, COVER);
        assert_eq!(answered[&1].reason, reason, "{faults:?}");
        assert_eq!(answered[&1].display, Some((Panel::A, 1972, 1248)));
        assert!(display.count("apply") <= 1);
        // A display that never changed is not put back either.
        assert_eq!(display.count("restore"), display.count("apply"));
        // The next one is tried again.
        assert!(rig.changes.lock().as_ref().unwrap().closed.is_none());
    }
}

#[test]
fn a_refused_check_is_passed_on() {
    for reason in [
        Reason::Ineligible,
        Reason::Busy,
        Reason::UnavailableTiming,
        Reason::JournalFailure,
    ] {
        let faults = Faults {
            prepare: Some(reason),
            ..Default::default()
        };
        let (_rig, display, answered) = play(faults, (Step::Keep, Event::None));
        assert_eq!(display.log, ["prepare"]);
        assert_eq!((answered[&1].reason, answered[&1].display), (reason, None));
    }
}

#[test]
fn a_display_that_cannot_be_put_back_ends_the_changes() {
    let faults = Faults {
        no_picture: true,
        restore: true,
        ..Default::default()
    };
    for event in [Event::None, Event::SameScreen, Event::Cancel] {
        let (rig, display, answered) = play(faults, (Step::Restore, event));
        assert_eq!(display.count("give up"), 1);
        assert_eq!(answered[&1].reason, Reason::RollbackUnverified);
        assert!(answered.values().all(|answer| answer.display.is_none()));
        assert_eq!(answered.len(), if event == Event::None { 1 } else { 2 });
        // A later request is turned away at once.
        rig.changes.on_payload(Instant::now(), &encode(9, Panel::B));
        assert_eq!(answers(&rig.changes)[&9].reason, Reason::RollbackUnverified);
    }
}

#[test]
fn there_and_back_many_times() {
    let rig = Rig::new(Faults::default(), (Step::Keep, Event::None));
    let mut display = rig.display(Faults::default());
    for sequence in 1..=3u32 {
        let panel = if sequence % 2 == 1 {
            Panel::B
        } else {
            Panel::A
        };
        rig.changes
            .on_payload(Instant::now(), &encode(sequence, panel));
        rig.drain(&mut display);
        let answer = answers(&rig.changes)[&sequence];
        assert_eq!(answer.reason, Reason::Applied);
        assert_eq!(answer.display.unwrap().0, panel);
    }
    assert_eq!((display.count("apply"), display.count("restore")), (3, 0));
}

/// The client waits [`rubylight_protocol::screen_change::ANSWER_WITHIN_MS`] and then stops
/// following for the rest of the connection. The longest way to an answer has to fit.
#[test]
fn the_longest_way_to_an_answer_fits_the_clients_wait() {
    /// What Windows may take for one change of the mode.
    const WINDOWS: Duration = Duration::from_secs(2);
    let there = PARK + WINDOWS + PICTURE;
    let back = PARK + WINDOWS + PICTURE;
    // A newer request drops the running change at once. At worst Windows is just at it.
    let earlier = WINDOWS + back;
    let longest = earlier + PICTURE_WAIT.max(MIN_INTERVAL) + there + back;
    let wait = Duration::from_millis(rubylight_protocol::screen_change::ANSWER_WITHIN_MS.into());
    assert!(longest <= wait, "{longest:?}");
}
