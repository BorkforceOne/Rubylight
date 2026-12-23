//! The pointer on Work's full desktop, where it also comes to what isn't the program in front: a
//! title bar, the taskbar or another window.

use super::super::{
    AccessUnit,
    tests::{Live, counting_stream, live},
};
use super::*;
use crate::workstation::presentation::feed::{
    Output, StreamFormat,
    input::{Error, Outcome, PEN_BUTTON_TIP},
};

const KEY: u16 = 4;
const SHIFT: u16 = 0xe1;
/// The program in front has everything to the left of this.
const EDGE: u32 = 100;
const INSIDE: u32 = 10;
const OUTSIDE: u32 = 900;

/// The desktop, as the worker's picture and as its input.
#[derive(Clone)]
struct Desktop(Arc<Mutex<State>>);

struct State {
    /// The picture shows the full desktop and not this window alone.
    full: bool,
    /// What is wrong with the program itself, wherever the pointer is.
    wrong: Option<InputStop>,
    /// It goes wrong because of this event.
    goes_wrong_with: Option<(Event, InputStop)>,
    /// Another window lies over the program.
    covered: bool,
    /// Why the last look at the target failed.
    lost: Option<InputStop>,
    got: Vec<[u8; 16]>,
    pen_releases: usize,
    pen_stays: bool,
    closed: usize,
}

impl Desktop {
    fn of(full: bool) -> Self {
        Self(Arc::new(Mutex::new(State {
            full,
            wrong: None,
            goes_wrong_with: None,
            covered: false,
            lost: None,
            got: vec![],
            pen_releases: 0,
            pen_stays: false,
            closed: 0,
        })))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn route(&self) -> Route {
        Route::new(9, Box::new(self.clone()))
    }

    /// One look, which also says why it failed, as the host's own does.
    fn look(&self, at: Option<InputTarget>) -> bool {
        let mut state = self.state();
        let beside = matches!(at, Some(InputTarget::Pointer { x, .. }) if x >= EDGE);
        state.lost = if state.wrong.is_some() {
            state.wrong
        } else if beside {
            Some(InputStop::PointerOutside)
        } else if state.covered && matches!(at, Some(InputTarget::Pointer { .. })) {
            Some(InputStop::PointerCovered)
        } else {
            None
        };
        state.lost.is_none()
    }

    fn got(&self) -> Vec<[u8; 16]> {
        std::mem::take(&mut self.state().got)
    }
}

impl Endpoint for Desktop {
    fn recheck_input(&mut self) -> Result<bool> {
        Ok(self.look(None))
    }

    fn deliver(&mut self, event: Event) -> Result<bool> {
        let mut state = self.state();
        state.got.extend(sent([event]));
        if let Some((_, stop)) = state.goes_wrong_with.filter(|(with, _)| *with == event) {
            state.wrong = Some(stop);
        }
        Ok(true)
    }

    fn release_pen(&mut self) -> Result<bool> {
        let mut state = self.state();
        state.pen_releases += 1;
        Ok(!state.pen_stays)
    }

    fn close(self: Box<Self>) -> Result<()> {
        self.state().closed += 1;
        Ok(())
    }
}

impl WindowSource for Desktop {
    type Image = ();
    type Encoded = Vec<u8>;
    fn stream_format(&self) -> Result<StreamFormat> {
        Ok(counting_stream(false))
    }
    fn recheck(&mut self) -> Result<()> {
        Ok(())
    }
    fn open_input(&mut self) -> Result<Option<Box<dyn Endpoint>>> {
        Ok(Some(Box::new(self.clone())))
    }
    fn shows_desktop(&self) -> bool {
        self.state().full
    }
    fn observe_target(&mut self, target: InputTarget) -> Result<TargetObservation> {
        Ok(if self.look(Some(target)) {
            TargetObservation::Matched
        } else {
            TargetObservation::Unconfirmed
        })
    }
    fn target_lost_by(&self) -> Option<InputStop> {
        self.state().lost
    }
    fn observe_and_pin_target(&mut self, target: InputTarget) -> Result<Option<TargetPin>> {
        let (desktop, full) = (self.clone(), self.state().full);
        // On the full desktop a pin is about the program alone.
        let pin = move |next: Option<InputTarget>| desktop.look(next.filter(|_| !full));
        Ok(self.look(Some(target)).then(|| Box::new(pin) as TargetPin))
    }
    fn acquire(&mut self) -> Result<Option<(Instant, ())>> {
        Ok(Some((Instant::now(), ())))
    }
    fn encode(&mut self, (): (), _: bool, _: u32) -> Result<Output<Vec<u8>>> {
        Ok(Output::Whole {
            data: vec![0, 0, 0, 1, 0x65],
            independent: true,
        })
    }
    fn poll(&mut self) -> Result<Output<Vec<u8>>> {
        unreachable!()
    }
}

/// Events can't be printed, as they are what somebody types.
fn sent<const N: usize>(events: [Event; N]) -> [[u8; 16]; N] {
    events.map(|event| event.encode().unwrap())
}

fn key(code: u16, down: bool) -> Event {
    Event::Key { code, down }
}

fn button(x: u32, down: bool) -> Event {
    let (y, button) = (20, 1);
    Event::Button { x, y, button, down }
}

fn to(x: u32) -> Event {
    Event::Move { x, y: 20 }
}

fn wheel(x: u32) -> Event {
    let (y, dx, dy) = (20, 0, 120);
    Event::Wheel { x, y, dx, dy }
}

fn pen(x: u32, buttons: u8) -> Event {
    Event::Pen {
        x,
        y: 20,
        pressure: 0,
        tilt_x: 0,
        tilt_y: 0,
        buttons,
        flags: PEN_FLAG_IN_RANGE,
    }
}

fn deliver(route: &mut Route, desktop: &mut Desktop, event: Event) -> Result<bool> {
    let [bytes] = sent([event]);
    route.deliver(9, desktop, bytes)
}

/// The event ends nothing. Returns why it did nothing, if somebody should know.
#[track_caller]
fn send(route: &mut Route, desktop: &mut Desktop, event: Event) -> Option<InputStop> {
    assert_eq!(deliver(route, desktop, event), Ok(true));
    assert_eq!(desktop.state().closed, 0);
    route.missed()
}

#[test]
fn beside_the_program_a_move_and_the_wheel_do_nothing_and_typing_goes_on() {
    let mut desktop = Desktop::of(true);
    let mut route = desktop.route();
    for event in [to(INSIDE), to(OUTSIDE), wheel(OUTSIDE), pen(OUTSIDE, 0)] {
        assert_eq!(send(&mut route, &mut desktop, event), None);
        assert_eq!(route.status(9), Ok(true));
    }
    let letter = [key(KEY, true), key(KEY, false)];
    for event in letter {
        assert_eq!(send(&mut route, &mut desktop, event), None);
    }
    let [press, release] = letter;
    assert!(desktop.got() == sent([to(INSIDE), press, release]));

    // Another window over the program counts the same.
    desktop.state().covered = true;
    for event in [to(INSIDE), wheel(INSIDE)] {
        assert_eq!(send(&mut route, &mut desktop, event), None);
    }
    desktop.state().covered = false;
    // The pointer comes back.
    assert_eq!(send(&mut route, &mut desktop, to(INSIDE)), None);
    assert!(desktop.got() == sent([to(INSIDE)]));
}

#[test]
fn a_move_ends_nothing_while_the_program_in_front_changes() {
    let mut desktop = Desktop::of(true);
    let mut route = desktop.route();
    // Before a move, and just while it arrives.
    desktop.state().wrong = Some(InputStop::NotInFront);
    assert_eq!(send(&mut route, &mut desktop, to(INSIDE)), None);
    assert!(desktop.got().is_empty());
    for event in [to(INSIDE), pen(INSIDE, 0)] {
        desktop.state().wrong = None;
        desktop.state().goes_wrong_with = Some((event, InputStop::NotInFront));
        assert_eq!(send(&mut route, &mut desktop, event), None);
        assert!(desktop.got() == sent([event]));
    }
    // What does something is still never sent where nobody meant it, and that ends the input.
    let (press, letter) = (button(INSIDE, true), key(KEY, true));
    for (event, stop) in [
        (press, InputStop::NotInFront),
        (letter, InputStop::NotInFront),
        // Another window has the mouse. That is nothing beside the program for a key.
        (letter, InputStop::PointerCovered),
    ] {
        let mut desktop = Desktop::of(true);
        let mut route = desktop.route();
        desktop.state().wrong = Some(stop);
        assert_eq!(deliver(&mut route, &mut desktop, event), Ok(false));
        assert_eq!(route.stopped_by(&desktop), Some(stop));
        assert!(desktop.got().is_empty());
    }
    // And if it arrived just then, nobody knows what came of it. The same goes for a move with a
    // button held.
    for (held, event, stop) in [
        (false, press, InputStop::NotInFront),
        (false, press, InputStop::PointerCovered),
        (true, to(INSIDE), InputStop::NotInFront),
    ] {
        let mut desktop = Desktop::of(true);
        let mut route = desktop.route();
        if held {
            send(&mut route, &mut desktop, press);
        }
        desktop.state().goes_wrong_with = Some((event, stop));
        assert!(deliver(&mut route, &mut desktop, event).is_err());
        assert_eq!(desktop.state().closed, 1);
    }
}

#[test]
fn a_click_beside_the_program_is_left_out_as_a_whole_and_says_why() {
    let mut desktop = Desktop::of(true);
    let mut route = desktop.route();
    for (covered, x, why) in [
        (false, OUTSIDE, InputStop::PointerOutside),
        (true, INSIDE, InputStop::PointerCovered),
    ] {
        desktop.state().covered = covered;
        assert_eq!(send(&mut route, &mut desktop, button(x, true)), Some(why));
        // The pointer goes on into the program. It pulls nothing along.
        desktop.state().covered = false;
        for event in [to(INSIDE), button(INSIDE, false)] {
            assert_eq!(send(&mut route, &mut desktop, event), None);
        }
        assert!(desktop.got() == sent([to(INSIDE)]));

        let click = [button(INSIDE, true), button(INSIDE, false)];
        for event in click {
            assert_eq!(send(&mut route, &mut desktop, event), None);
        }
        assert!(desktop.got() == sent(click));
    }
}

#[test]
fn a_held_key_stays_held_beside_the_program_as_long_as_that_is_in_front() {
    for event in [to(OUTSIDE), wheel(OUTSIDE), button(OUTSIDE, true)] {
        let mut desktop = Desktop::of(true);
        let mut route = desktop.route();
        send(&mut route, &mut desktop, key(SHIFT, true));
        send(&mut route, &mut desktop, event);
        send(&mut route, &mut desktop, key(SHIFT, false));
        assert!(desktop.got() == sent([key(SHIFT, true), key(SHIFT, false)]));

        // Somebody has to let go of it when another program comes to the front.
        send(&mut route, &mut desktop, key(SHIFT, true));
        desktop.state().wrong = Some(InputStop::NotInFront);
        assert_eq!(deliver(&mut route, &mut desktop, event), Ok(false));
        assert_eq!(route.stopped_by(&desktop), Some(InputStop::NotInFront));
    }
}

#[test]
fn with_a_button_held_the_pointer_may_leave_the_program_and_let_go_there() {
    for (press, release) in [
        (button(INSIDE, true), button(OUTSIDE, false)),
        (pen(INSIDE, PEN_BUTTON_TIP), pen(OUTSIDE, 0)),
    ] {
        let mut desktop = Desktop::of(true);
        let mut route = desktop.route();
        let pulls = match press {
            Event::Pen { .. } => pen(OUTSIDE, PEN_BUTTON_TIP),
            _ => to(OUTSIDE),
        };
        for event in [press, pulls, release] {
            assert_eq!(send(&mut route, &mut desktop, event), None);
            assert_eq!(route.status(9), Ok(true));
        }
        assert!(desktop.got() == sent([press, pulls, release]));

        // Once another program is in front, nothing that is held goes on.
        send(&mut route, &mut desktop, press);
        desktop.state().wrong = Some(InputStop::NotInFront);
        assert_eq!(deliver(&mut route, &mut desktop, pulls), Ok(false));
        assert_eq!(route.stopped_by(&desktop), Some(InputStop::NotInFront));
        assert!(desktop.got() == sent([press]));
    }
}

#[test]
fn a_pen_that_leaves_the_program_is_lifted_there_and_draws_only_after_a_new_start() {
    let mut desktop = Desktop::of(true);
    let mut route = desktop.route();
    send(&mut route, &mut desktop, pen(INSIDE, 0));
    assert_eq!(desktop.state().pen_releases, 0);
    send(&mut route, &mut desktop, pen(OUTSIDE, 0));
    assert_eq!(desktop.state().pen_releases, 1);
    assert!(!route.pen_active());

    // It touches down beside the program and is drawn into it.
    let down = pen(OUTSIDE, PEN_BUTTON_TIP);
    assert_eq!(
        send(&mut route, &mut desktop, down),
        Some(InputStop::PointerOutside)
    );
    let drawn = [pen(INSIDE, PEN_BUTTON_TIP), pen(INSIDE, 0)];
    let [line, lifted] = drawn;
    for event in drawn {
        assert_eq!(send(&mut route, &mut desktop, event), None);
    }
    assert!(desktop.got() == sent([pen(INSIDE, 0), lifted]));
    send(&mut route, &mut desktop, line);
    assert!(desktop.got() == sent([line]));

    // An endpoint that can't lift the pen alone has to let go of everything.
    let mut desktop = Desktop::of(true);
    let mut route = desktop.route();
    desktop.state().pen_stays = true;
    assert_eq!(
        deliver(&mut route, &mut desktop, pen(OUTSIDE, 0)),
        Ok(false)
    );
}

/// There the picture ends with the window, so nothing beside it can be meant.
#[test]
fn in_the_picture_of_a_window_everything_beside_it_still_ends_the_input() {
    for event in [
        to(OUTSIDE),
        wheel(OUTSIDE),
        button(OUTSIDE, true),
        pen(OUTSIDE, 0),
    ] {
        let mut desktop = Desktop::of(false);
        let mut route = desktop.route();
        assert_eq!(deliver(&mut route, &mut desktop, event), Ok(false));
        assert_eq!(route.stopped_by(&desktop), Some(InputStop::PointerOutside));
        assert_eq!(route.missed(), None);
        assert!(desktop.got().is_empty());
    }
    let mut desktop = Desktop::of(false);
    let mut route = desktop.route();
    send(&mut route, &mut desktop, button(INSIDE, true));
    assert_eq!(deliver(&mut route, &mut desktop, to(OUTSIDE)), Ok(false));
}

#[test]
fn the_log_says_why_a_click_did_nothing_but_not_for_each_click() {
    let (mut said, start) = (None, Instant::now());
    let clicks = [0, 200, 3000, 4999, 5000, 5200, 9999, 10_000];
    let says = clicks.map(|ms| says_again(&mut said, start + Duration::from_millis(ms)));
    assert_eq!(says, [true, false, false, false, true, false, false, true]);
}

/// The device pressed a button in the program and has moved out of it, all the way through the
/// PC's side and the worker. The button is still held.
#[track_caller]
fn held_beside() -> (Desktop, Live<impl WindowSource<Encoded = AccessUnit>>) {
    let desktop = Desktop::of(true);
    let mut live = live(desktop.clone(), &Arc::default());
    let events = [button(INSIDE, true), to(OUTSIDE)];
    for event in events {
        assert_eq!(live.send(event), Ok(Outcome::Delivered));
    }
    assert!(desktop.got() == sent(events));
    assert_eq!(desktop.state().closed, 0);
    (desktop, live)
}

#[test]
fn a_button_held_beside_the_program_comes_up_when_the_pc_is_locked() {
    let (desktop, mut live) = held_beside();
    live.host.on_local_lock().unwrap();
    assert_eq!(desktop.state().closed, 1);
    live.end();
    assert_eq!(desktop.state().closed, 1);
}

#[test]
fn a_button_held_beside_the_program_comes_up_when_the_stream_ends() {
    // The device leaves, or its picture ends.
    for leaves in [true, false] {
        let (desktop, mut live) = held_beside();
        if leaves {
            live.host.disconnect("dev-a").unwrap();
        } else {
            live.feed.retire();
        }
        assert_eq!(desktop.state().closed, 1, "{leaves}");
        live.end();
        assert_eq!(desktop.state().closed, 1, "{leaves}");
    }
}

#[test]
fn a_button_held_beside_the_program_comes_up_when_the_program_closes() {
    let (desktop, mut live) = held_beside();
    desktop.state().wrong = Some(InputStop::WindowChanged);
    // The device sends nothing more. The worker looks by itself.
    let since = Instant::now();
    while desktop.state().closed == 0 {
        assert!(since.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(live.send(to(OUTSIDE)), Err(Error::Denied));
    assert!(desktop.got().is_empty());
    live.end();
    assert_eq!(desktop.state().closed, 1);
}
