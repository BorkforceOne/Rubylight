//! A fake pad and a fake session that reads it.
use super::*;
use crate::workstation::game::play::Gate;

#[derive(Default)]
struct Pc {
    /// What the pad shows, while it is plugged.
    pad: Option<State>,
    session: u32,
    history: Vec<State>,
    /// Another controller the session reads instead of ours.
    other: Option<State>,
    watch: u64,
    refuse: Option<Refusal>,
    rumble: Option<Rumble>,
}

#[derive(Clone, Default)]
struct World(Arc<Mutex<Pc>>);

impl World {
    fn pc(&self) -> MutexGuard<'_, Pc> {
        self.0.lock().unwrap()
    }
}

struct FakePad(World);

impl PrivatePad for FakePad {
    fn set(&mut self, state: State) -> bool {
        let mut pc = self.0.pc();
        pc.history.push(state);
        pc.pad = Some(state);
        true
    }
    fn rumble(&mut self) -> Option<Rumble> {
        self.0.pc().rumble.take()
    }
}

impl Drop for FakePad {
    fn drop(&mut self) {
        self.0.pc().pad = None;
    }
}

impl Maker for World {
    fn plug(&mut self, session: u32) -> Result<Box<dyn PrivatePad>, Refusal> {
        let mut pc = self.pc();
        assert!(pc.pad.is_none(), "two pads");
        (pc.session, pc.pad) = (session, Some(State::default()));
        drop(pc);
        Ok(Box::new(FakePad(self.clone())))
    }
}

impl Witness for World {
    fn watch(&mut self, at: Stage) -> Result<u64, Refusal> {
        let pc = self.pc();
        assert_eq!(pc.session, at.session);
        pc.refuse.map_or(Ok(pc.watch), Err)
    }
    fn reads(&mut self, _: Stage, state: State) -> Result<bool, Refusal> {
        let pc = self.pc();
        Ok(pc.other.or(pc.pad) == Some(state))
    }
    fn unchanged(&mut self, watch: u64) -> bool {
        self.pc().watch == watch
    }
}

const AT: Stage = Stage {
    play: 1,
    session: 7,
};

fn seat() -> (World, Seat<World, World>) {
    let world = World::default();
    world.pc().watch = 5;
    (world.clone(), Seat::new(world.clone(), world))
}

fn event(id: u16, active: u16, buttons: u32) -> Input {
    Input::Controller {
        id,
        active,
        buttons,
        left_trigger: 9,
        right_trigger: 8,
        sticks: [1, 2, 3, 4],
    }
}

#[test]
fn a_pad_is_proven_by_what_its_session_reads_and_presses_nothing() {
    let (world, mut seat) = seat();
    seat.plug(AT).unwrap();
    let lease = seat.prove(AT).unwrap();
    assert!(lease == Lease::new(AT, 5) && seat.current(lease));
    let pc = world.pc();
    assert_eq!(pc.session, 7);
    assert_eq!(pc.history.len(), PATTERNS + 1);
    assert_eq!(pc.history.last(), Some(&State::default()));
    for state in &pc.history {
        assert_eq!((state.buttons, state.triggers), (0, [0; 2]));
        assert!(state.sticks.iter().all(|v| v.abs() <= NUDGE));
    }
    for state in &pc.history[..PATTERNS] {
        assert!(state.sticks.iter().all(|v| *v != 0));
    }
}

#[test]
fn another_controller_or_a_change_leaves_nothing_proven() {
    // It looks plausible and is not ours.
    for other in [State::default(), random()] {
        let (world, mut seat) = seat();
        seat.plug(AT).unwrap();
        world.pc().other = Some(other);
        assert_eq!(seat.prove(AT), Err(Refusal::Controllers));
        assert_eq!(world.pc().pad, Some(State::default()), "left neutral");
    }
    let (world, mut seat) = seat();
    seat.plug(AT).unwrap();
    world.pc().refuse = Some(Refusal::PcController);
    assert_eq!(seat.prove(AT), Err(Refusal::PcController));
    world.pc().refuse = None;
    let lease = seat.prove(AT).unwrap();
    world.pc().watch += 1;
    assert!(!seat.current(lease));
    let lease = seat.prove(AT).unwrap();
    seat.unplug();
    assert!(!seat.current(lease) && world.pc().pad.is_none());
    assert_eq!(seat.prove(AT), Err(Refusal::Controllers), "no pad");
}

#[test]
fn only_the_bound_streams_first_controller_reaches_the_game() {
    let (world, mut seat) = seat();
    seat.plug(AT).unwrap();
    let port = seat.port();
    let press = event(0, 1, 0x1000);
    assert!(!port.input("one", &press), "no stream yet");
    let gate = Gate::default();
    port.bind("one", gate.begin());
    assert!(!port.input("two", &press));
    assert!(port.input("one", &press));
    assert_eq!(
        world.pc().pad,
        Some(State {
            buttons: 0x1000,
            triggers: [9, 8],
            sticks: [1, 2, 3, 4],
        })
    );
    for ignored in [
        event(1, 0b11, 0x2000),
        Input::Text("x".into()),
        Input::Relative { x: 5, y: 5 },
    ] {
        assert!(!port.input("one", &ignored));
        assert_eq!(world.pc().pad.unwrap().buttons, 0x1000);
    }
    // Paddles and the touchpad button don't fit this pad.
    assert!(port.input("one", &event(1, 0b10, 0x1_0000 | 0x4000)));
    assert_eq!(world.pc().pad.unwrap().buttons, 0x4000);
    // The controller that left says so once.
    assert!(port.input("one", &event(0, 0, 0x1000)));
    assert_eq!(world.pc().pad, Some(State::default()));
}

#[test]
fn nothing_is_pressed_after_the_stream_ends() {
    let (world, mut seat) = seat();
    seat.plug(AT).unwrap();
    let port = seat.port();
    let gate = Gate::default();
    let press = event(0, 1, 0x1000);
    type End = fn(&Gate, &mut Seat<World, World>);
    let ends: [End; 3] = [
        |_, seat| seat.release(),
        |gate, seat| {
            gate.stop();
            seat.release();
        },
        |_, seat| seat.unplug(),
    ];
    for end in ends {
        seat.plug(AT).unwrap();
        port.bind("one", gate.begin());
        assert!(port.input("one", &press));
        end(&gate, &mut seat);
        assert!(!port.input("one", &press), "a late event");
        assert!(world.pc().pad.is_none_or(|state| state == State::default()));
    }
}

#[test]
fn rumble_goes_only_to_the_stream_that_plays() {
    let (world, mut seat) = seat();
    seat.plug(AT).unwrap();
    let port = seat.port();
    let gate = Gate::default();
    let motors = Rumble { low: 7, high: 9 };
    world.pc().rumble = Some(motors);
    assert_eq!(port.rumble("one"), None);
    port.bind("one", gate.begin());
    assert_eq!(port.rumble("two"), None);
    assert_eq!(port.rumble("one"), Some((0, motors)));
    // Back to the controller that plays, whatever the device calls it.
    port.input("one", &event(2, 0b100, 0));
    world.pc().rumble = Some(motors);
    assert_eq!(port.rumble("one"), Some((2, motors)));
    world.pc().rumble = Some(motors);
    gate.stop();
    assert_eq!(port.rumble("one"), None);
}

#[test]
fn a_version_without_private_pads_refuses_before_anything_is_plugged() {
    let world = World::default();
    let mut seat = Seat::new(NoMaker, world.clone());
    assert_eq!(seat.available(), Err(Refusal::NoPrivatePad));
    assert_eq!(seat.plug(AT), Err(Refusal::NoPrivatePad));
    assert!(!seat.port().set(State::default()));
    assert!(world.pc().history.is_empty());
}
