//! Exercise SDL's actual queue across both relative-mode flushes without
//! needing a window or a mouse. The input filter still owns all ordering marks.

use super::*;
use crate::stream::automatic_mouse::camera_switch;
use crate::stream::mouse_mode::{AutoMouse, CameraPress};
use nightjar_policy::cursor_mode::HostState;

fn right(down: bool) -> SDL_Event {
    let mut button = left(down);
    button.button.button = SDL_BUTTON_RIGHT as u8;
    button
}

fn motion(x: f32, delta: f32) -> SDL_Event {
    motion_event(SDL_MouseID(1), x, 20.0, delta, 0.0)
}

fn shortcut() -> SDL_Event {
    let mut key = event(SDL_EVENT_KEY_DOWN);
    key.key.down = true;
    key.key.scancode = SDL_SCANCODE_Z;
    key.key.r#mod = SDL_Keymod(SDL_KMOD_CTRL.0 | SDL_KMOD_ALT.0 | SDL_KMOD_SHIFT.0);
    key
}

/// All events can have the same timestamp. Dispatch them in queue order,
/// using SDL's own flush in place of the platform's capture operation.
fn batch(events: Vec<SDL_Event>, raw: bool, relative: &[(i16, i16)]) -> Vec<f32> {
    dispatch(events, raw, relative, false)
}

fn dispatch(
    mut events: Vec<SDL_Event>,
    raw: bool,
    relative: &[(i16, i16)],
    captured: bool,
) -> Vec<f32> {
    let _guard = crate::sdl::TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut auto = AutoMouse::new((1920, 1080), None);
    auto.policy.on_state(
        0,
        HostState {
            visible: true,
            composited: false,
            x_norm: 4096,
            y_norm: 9000,
            clip: None,
        },
        None,
        (1, 1),
    );
    if captured {
        auto.press_right(CameraPress {
            window: 7,
            origin: (100.0, 20.0),
        });
        auto.policy.set_buttons_held(1, true);
        assert!(auto.start_drag(2, (300.0, 0.0), || true).is_some());
    }
    let shared = test_shared(captured);
    shared.camera_drag.store(captured, Ordering::Release);
    let now = Instant::now();
    shared.raw.store(raw, Ordering::Release);
    lock(&shared.frozen).rules = Some(Rules {
        right_drag: true,
        ..pointing()
    });
    for e in &mut events {
        through(&shared, e);
        assert!(!sent(e));
    }
    let mut clicks = Vec::new();
    let mut movements = Vec::new();
    let mut x = 0.0;
    let mut owns = true;
    // SAFETY: this test owns the event subsystem and uses complete SDL
    // events. The buffer passed to SDL_ADDEVENT covers the entire batch.
    unsafe {
        assert!(SDL_InitSubSystem(SDL_INIT_EVENTS));
        let n = events.len() as i32;
        assert_eq!(
            SDL_PeepEvents(events.as_mut_ptr(), n, SDL_ADDEVENT, 0, 0),
            n
        );
        let mut e = SDL_Event::default();
        while SDL_PeepEvents(&mut e, 1, SDL_GETEVENT, SDL_EVENT_FIRST.0, SDL_EVENT_LAST.0) == 1 {
            if shared.pending_warps.consume_event_echo(&e, now) {
                continue;
            }
            match SDL_EventType(e.r#type) {
                SDL_EVENT_MOUSE_BUTTON_DOWN | SDL_EVENT_MOUSE_BUTTON_UP => {
                    let b = e.button;
                    if b.button == SDL_BUTTON_RIGHT as u8 {
                        if b.down {
                            auto.press_right(CameraPress {
                                window: b.windowID.0,
                                origin: (b.x, b.y),
                            });
                        } else if let Some(press) = auto.finish_drag(3) {
                            shared.active.store(false, Ordering::Release);
                            camera_switch(Some(press.origin), |target| {
                                let (x, y) = target.unwrap();
                                if captured {
                                    assert_eq!(
                                        (x, y),
                                        (105.0, 20.0),
                                        "the local pointer follows the same move"
                                    );
                                }
                                shared.pending_warps.record(x, y, now);
                                flush()
                            });
                            x = press.origin.0;
                        }
                        auto.policy.set_buttons_held(3, b.down);
                    } else if b.down {
                        clicks.push(x);
                    }
                }
                SDL_EVENT_MOUSE_MOTION if owns => {
                    let m = e.motion;
                    if let Some((dx, dy)) =
                        auto.start_drag(2, (m.xrel, m.yrel), || camera_switch(None, |_| flush()))
                    {
                        shared.pending_warps.clear();
                        shared.send(dx, dy, 1.0);
                        shared.active.store(true, Ordering::Release);
                    } else if shared.active.load(Ordering::Acquire) {
                        shared.send_queued(&m, 100);
                    } else {
                        x = m.x;
                    }
                }
                SDL_EVENT_KEY_DOWN => owns = false,
                _ => {}
            }
            // Drain at each step so the input queue cannot combine motion
            // from opposite sides of a button event and hide a reordering.
            movements.extend(drained(&shared));
            release(&shared.ordered, &shared.queued, &shared.queued_pads, &e);
        }
        SDL_QuitSubSystem(SDL_INIT_EVENTS);
    }
    let expected: Vec<_> = relative
        .iter()
        .flat_map(|delta| relative_packets(std::slice::from_ref(delta)))
        .collect();
    assert_eq!(movements, expected);
    clicks
}

fn flush() -> bool {
    // SAFETY: the calling test owns the event subsystem.
    unsafe { SDL_FlushEvent(SDL_EVENT_MOUSE_MOTION.0) };
    true
}

#[test]
fn camera_drag_motion_cannot_pass_a_capture_shortcut() {
    batch(
        vec![
            right(true),
            motion(4.0, 4.0),
            shortcut(),
            motion(94.0, 90.0),
        ],
        false,
        &[(4, 0)],
    );
}

#[test]
fn camera_drag_keeps_two_drags_and_the_absolute_move_before_a_click() {
    let clicks = batch(
        vec![
            right(true),
            motion(4.0, 4.0),
            right(false),
            right(true),
            motion(10.0, 6.0),
            right(false),
            motion(84.0, 74.0),
            left(true),
        ],
        false,
        &[(4, 0), (6, 0)],
    );
    assert_eq!(clicks, [84.0]);
}

#[test]
fn camera_drag_raw_activation_keeps_sdl_deltas_on_both_sides_of_a_click() {
    batch(
        vec![
            right(true),
            motion(4.0, 4.0),
            left(true),
            motion(12.0, 8.0),
            right(false),
        ],
        true,
        &[(4, 0), (8, 0)],
    );
}

#[test]
fn camera_drag_motion_waits_for_a_shortcut_even_in_a_later_batch() {
    let shared = test_shared(true);
    shared.camera_drag.store(true, Ordering::Release);
    lock(&shared.frozen).rules = Some(Rules {
        right_drag: true,
        ..PRESENTING
    });
    let mut key = shortcut();
    through(&shared, &mut key);
    let mut moved = motion(90.0, 90.0);
    // SAFETY: this is a complete SDL mouse movement.
    let kept = unsafe { route_with_now(&shared, &mut moved, Instant::now) };
    assert!(
        kept && !sent(&moved),
        "the shortcut takes input before the move"
    );
    assert!(drained(&shared).is_empty());
    release(&shared.ordered, &shared.queued, &shared.queued_pads, &key);
    assert_eq!(shared.ordered.load(Ordering::Acquire), 0);
    assert_eq!(shared.queued.load(Ordering::Acquire), 0);
}

#[test]
fn camera_drag_release_in_the_next_batch_rebases_the_move_before_a_click() {
    // At right-up SDL still counts relative movement from the drag's end
    // at 400. The desktop pointer returns to 100 and moves five from there.
    let clicks = dispatch(
        vec![right(false), motion(405.0, 5.0), left(true)],
        false,
        &[],
        true,
    );
    assert_eq!(clicks, [105.0]);
}

#[test]
fn camera_drag_a_return_over_the_origin_is_earlier_than_the_warp() {
    let press = |x| {
        let mut e = right(true);
        e.button.x = x;
        e.button.y = 20.0;
        e
    };
    batch(
        vec![
            press(100.0),
            motion(104.0, 4.0),
            right(false),
            press(104.0),
            motion(100.0, -4.0),
            right(false),
        ],
        false,
        &[(4, 0), (-4, 0)],
    );
}

#[test]
fn camera_drag_only_queued_motion_can_pass_the_warp_guard() {
    let warps = PendingWarps::default();
    let now = Instant::now();
    warps.record(100.0, 20.0, now);
    let mut earlier = motion(100.0, -4.0);
    earlier.common.reserved = PRESERVED_MOTION;
    assert!(!warps.consume_event_echo(&earlier, now));
    assert!(warps.consume_event_echo(&motion(100.0, 0.0), now));
    assert!(!warps.consume_event_echo(&motion(100.0, 0.0), now));
}
