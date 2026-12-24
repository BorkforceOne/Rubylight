//! The order and the pauses in which the virtual mouse, touchpad and keyboard go.
use super::*;

const MOUSE: usize = 0;
const TOUCHPAD: usize = 1;
const KEYBOARD: usize = 2;

/// What changes at a time in ms.
type Change = (u64, fn(&mut Connected, Instant));

/// Plays [`next`] on a clock of its own from `start` and returns what happened when, in ms.
/// `at` changes what is connected at a time.
fn play(mut connected: Connected, start: Instant, at: &[Change]) -> Vec<(u64, Next)> {
    let (mut now, mut happened, mut at) = (start, vec![], at.iter().peekable());
    for _ in 0..50 {
        let ms = |now: Instant| (now - start).as_millis() as u64;
        while let Some((_, change)) = at.next_if(|(due, _)| *due <= ms(now)) {
            change(&mut connected, now);
        }
        let step = next(now, &connected);
        match step {
            Next::Remove(device) => {
                happened.push((ms(now), step));
                connected.idle_since[device as usize] = None;
                connected.removed = Some(now);
            }
            Next::Survived => {
                happened.push((ms(now), step));
                connected.removed = None;
            }
            Next::Wait(time) => {
                assert!(!time.is_zero(), "a wait of nothing would spin");
                let due = now + time;
                let change = at
                    .peek()
                    .map(|(due, _)| start + Duration::from_millis(*due));
                now = change.map_or(due, |change| change.min(due));
            }
            Next::Done if at.peek().is_none() => {
                happened.push((ms(now), step));
                return happened;
            }
            Next::Done => now = start + Duration::from_millis(at.peek().unwrap().0),
        }
    }
    panic!("never done: {happened:?}");
}

fn idle(start: Instant, devices: &[usize]) -> Connected {
    let mut connected = Connected::default();
    for device in devices {
        connected.idle_since[*device] = Some(start);
    }
    connected
}

#[test]
fn after_the_last_stream_the_mouse_goes_first_and_the_keyboard_alone() {
    let start = Instant::now();
    assert_eq!(
        play(idle(start, &[MOUSE, KEYBOARD]), start, &[]),
        [
            (15_000, Next::Remove(VirtualDevice::Mouse)),
            (20_000, Next::Remove(VirtualDevice::Keyboard)),
            (30_000, Next::Survived),
            (30_000, Next::Done),
        ]
    );
    assert_eq!(
        play(idle(start, &[MOUSE, TOUCHPAD, KEYBOARD]), start, &[])
            .iter()
            .map(|(at, _)| *at)
            .collect::<Vec<_>>(),
        [15_000, 20_000, 25_000, 35_000, 35_000]
    );
}

#[test]
fn nothing_goes_while_a_stream_uses_them() {
    let start = Instant::now();
    assert_eq!(
        play(Connected::default(), start, &[]),
        [(0, Next::Done)],
        "used, or never connected"
    );
    // The mouse's user left first, the keyboard's 10 s later: the wait counts from the later one.
    assert_eq!(
        play(
            idle(start, &[MOUSE]),
            start,
            &[(10_000, |c, now| c.idle_since[KEYBOARD] = Some(now))]
        )[0],
        (25_000, Next::Remove(VirtualDevice::Mouse))
    );
}

#[test]
fn a_device_that_comes_back_in_time_keeps_what_is_still_connected() {
    let start = Instant::now();
    let back: fn(&mut Connected, Instant) = |c, _| c.idle_since = [None; 3];
    assert_eq!(
        play(idle(start, &[MOUSE, KEYBOARD]), start, &[(14_999, back)]),
        [(14_999, Next::Done)]
    );
    // Between the two: the keyboard stays, and the PC is still found to have come through.
    assert_eq!(
        play(idle(start, &[MOUSE, KEYBOARD]), start, &[(17_000, back)]),
        [
            (15_000, Next::Remove(VirtualDevice::Mouse)),
            (25_000, Next::Survived),
            (25_000, Next::Done),
        ]
    );
    // It leaves again at once: that is a new end, with the whole wait.
    assert_eq!(
        play(
            idle(start, &[MOUSE, KEYBOARD]),
            start,
            &[
                (17_000, back),
                (18_000, |c, now| {
                    c.idle_since[MOUSE] = Some(now);
                    c.idle_since[KEYBOARD] = Some(now);
                })
            ]
        ),
        [
            (15_000, Next::Remove(VirtualDevice::Mouse)),
            (25_000, Next::Survived),
            (33_000, Next::Remove(VirtualDevice::Mouse)),
            (38_000, Next::Remove(VirtualDevice::Keyboard)),
            (48_000, Next::Survived),
            (48_000, Next::Done),
        ]
    );
}

#[test]
fn the_hosts_end_waits_only_between_them_and_leaves_the_answer_to_the_next_start() {
    let start = Instant::now();
    let ends = Connected {
        host_ends: true,
        ..idle(start, &[MOUSE, KEYBOARD])
    };
    assert_eq!(
        play(ends, start, &[]),
        [
            (0, Next::Remove(VirtualDevice::Mouse)),
            (500, Next::Remove(VirtualDevice::Keyboard)),
            (500, Next::Done),
        ]
    );
    // It ends while they wait for their time.
    let end: fn(&mut Connected, Instant) = |c, _| c.host_ends = true;
    assert_eq!(
        play(idle(start, &[MOUSE, KEYBOARD]), start, &[(15_200, end)]),
        [
            (15_000, Next::Remove(VirtualDevice::Mouse)),
            (15_500, Next::Remove(VirtualDevice::Keyboard)),
            (15_500, Next::Done),
        ]
    );
}

#[test]
fn only_the_guest_additions_on_a_real_pc_keep_the_virtual_mouse_away() {
    let filters = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    let additions = filters(&["VBoxMouse", "mouclass"]);
    assert!(breaks_mouse_removal(&additions, Some("MS-7C56")));
    assert!(breaks_mouse_removal(&additions, None));
    assert!(breaks_mouse_removal(
        &filters(&["mouclass", "vboxmouse "]),
        None
    ));
    // Inside the virtual machine they are made for.
    assert!(!breaks_mouse_removal(&additions, Some("VirtualBox")));
    // VirtualBox itself, the program that runs virtual machines, is no reason.
    assert!(!breaks_mouse_removal(
        &filters(&["VBoxUSBMon", "mouclass"]),
        None
    ));
    assert!(!breaks_mouse_removal(&filters(&["mouclass"]), None));
    assert!(!breaks_mouse_removal(&[], None));
}
