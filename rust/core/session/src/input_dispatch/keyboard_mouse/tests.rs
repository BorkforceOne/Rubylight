//! Set-1 scans, extended keys, modifier ownership, repeat, and release ordering.

use super::super::tests::{Injector, recording};
use super::*;

fn keyboard(key: u32, down: bool, flags: u8) -> Record {
    Injector::keyboard_input(key, down, flags, false, None)
}
fn scan_record(code: u16, extended: bool, down: bool) -> Record {
    Record::Key {
        code: Key::Scan(code),
        extended,
        down,
    }
}
#[test]
fn voidlink_media_commands_and_older_browser_keys_use_extended_scans() {
    for (key, scan) in [
        (0xad, 0x20),
        (0xae, 0x2e),
        (0xaf, 0x30),
        (0xb0, 0x19),
        (0xb1, 0x10),
        (0xb2, 0x24),
        (0xb3, 0x22),
        (0xa6, 0x6a),
        (0xa7, 0x69),
    ] {
        for modifiers in [0, MODIFIER_EXTENDED] {
            for down in [true, false] {
                let input = keyboard(keyboard_identity(key, modifiers), down, 0);
                assert_eq!(input, scan_record(scan, true, down));
            }
        }
    }
}
#[test]
fn print_screen_uses_e0_37_with_or_without_moonlights_extended_modifier() {
    for modifiers in [0, MODIFIER_EXTENDED] {
        for flags in [0, 1] {
            for down in [true, false] {
                assert_eq!(
                    Injector::keyboard_input(
                        keyboard_identity(0x2c, modifiers),
                        down,
                        flags,
                        true,
                        None
                    ),
                    scan_record(0x37, true, down)
                );
            }
        }
    }
    assert_eq!(
        keyboard_identity(0x2c, 0),
        keyboard_identity(0x2c, MODIFIER_EXTENDED)
    );
}
#[test]
fn moonlight_keypad_enter_retains_its_identity_for_press_repeat_and_release() {
    let enter = keyboard_identity(0x0d, 0);
    let keypad = keyboard_identity(0x0d, MODIFIER_EXTENDED);
    assert_ne!(enter, keypad);
    assert_eq!(
        keyboard_identity(0x0d, MODIFIER_EXTENDED | MODIFIER_SHIFT),
        keypad
    );
    for flags in [0, 1] {
        for down in [true, true, false] {
            let code = if flags == 0 {
                Key::Scan(0x1c)
            } else {
                Key::Virtual(0x0d)
            };
            assert_eq!(
                keyboard(enter, down, flags),
                Record::Key {
                    code,
                    extended: false,
                    down
                }
            );
            assert_eq!(
                keyboard(keypad, down, flags),
                Record::Key {
                    code,
                    extended: true,
                    down
                }
            );
        }
    }
}
#[test]
fn simultaneous_enter_keys_and_shared_clients_release_independently() {
    let enter = keyboard_identity(0x0d, 0);
    let keypad = keyboard_identity(0x0d, MODIFIER_EXTENDED);
    let mut held = BTreeMap::new();
    let mut sent = Vec::new();
    for (key, down, owned) in [
        (enter, true, false),
        (keypad, true, false),
        (keypad, true, true), // A repeated press is neither sent nor counted.
        (enter, true, false), // A second client also holds ordinary Enter.
        (enter, false, true), // First client must not release that key yet.
        (keypad, false, true),
        (enter, false, true),
    ] {
        Injector::update_held(
            &mut held,
            (true, key),
            down,
            owned,
            Injector::keyboard_input(key, down, 0, false, None),
            |inputs| {
                sent.extend_from_slice(inputs);
                Ok(())
            },
        )
        .unwrap();
    }
    assert!(held.is_empty());
    assert_eq!(
        sent,
        [
            scan_record(0x1c, false, true),
            scan_record(0x1c, true, true),
            scan_record(0x1c, true, false),
            scan_record(0x1c, false, false)
        ]
    );
}
#[test]
fn a_release_windows_refuses_still_forgets_the_key() {
    let key = (true, keyboard_identity(0x0d, 0));
    let mut held = BTreeMap::from([(key, 1)]);
    let refused = Injector::update_held(
        &mut held,
        key,
        false,
        true,
        Injector::keyboard_input(key.1, false, 0, false, None),
        |_| anyhow::bail!("the secure desktop refused input"),
    );
    assert!(refused.is_err());
    // Otherwise every later press of the key, in every later session, is
    // skipped as already held.
    assert!(held.is_empty());
}
#[test]
fn cleanup_retries_a_refused_final_mouse_release_once() {
    let identity = (false, 1);
    for recovered in [false, true] {
        let mut held = BTreeMap::from([(identity, 1)]);
        let mut attempts = 0;
        let result =
            Injector::release_held(&mut held, identity, Injector::button(1, false), |inputs| {
                assert_eq!(inputs.len(), 1);
                attempts += 1;
                if recovered && attempts == 2 {
                    Ok(())
                } else {
                    bail!("desktop refused release")
                }
            });
        assert_eq!(result.is_ok(), recovered);
        assert_eq!(attempts, 2);
        // Exhausted retries cannot poison ownership for future clients.
        assert!(held.is_empty());
    }
    let mut shared = BTreeMap::from([(identity, 2)]);
    Injector::release_held(&mut shared, identity, Injector::button(1, false), |_| {
        panic!("another client still holds this button")
    })
    .unwrap();
    assert_eq!(shared[&identity], 1);
}
#[test]
fn key_remapping_uses_the_destination_extension_and_legacy_vk_width() {
    let config =
        butterpollo_config::config::Config::parse("keybindings=[13,65,66,163,67,4660]\n").unwrap();
    let policy = butterpollo_input_policy::input_policy::Policy::resolve(&config).unwrap();
    assert_eq!(
        mapped_keyboard_identity(&policy, 0x0d, MODIFIER_EXTENDED),
        0x41
    );
    let right_ctrl = mapped_keyboard_identity(&policy, 0x42, 0);
    assert_eq!(keyboard(right_ctrl, true, 0), scan_record(0x1d, true, true));
    assert_eq!(
        mapped_keyboard_identity(&policy, 0x43, MODIFIER_EXTENDED),
        0x1234
    );
    assert_eq!(keyboard_identity(0x1234, MODIFIER_EXTENDED) as u16, 0x1234);
}
#[test]
fn modifier_tracking_ignores_the_internal_extension_bit() {
    let ctrl = keyboard_identity(0x11, MODIFIER_EXTENDED);
    assert!(is_modifier(ctrl));
    let alternatives = [0x11, 0xa2, 0xa3];
    let empty_keys = BTreeSet::new();
    let empty_held = BTreeMap::new();
    assert!(modifier_held(
        &BTreeSet::from([ctrl]),
        &empty_held,
        alternatives
    ));
    assert!(modifier_held(
        &empty_keys,
        &BTreeMap::from([((true, ctrl), 1)]),
        alternatives
    ));
    assert!(!modifier_held(
        &empty_keys,
        &BTreeMap::from([((false, ctrl), 1)]),
        alternatives
    ));
    assert!(!modifier_held(
        &BTreeSet::from([keyboard_identity(0x0d, MODIFIER_EXTENDED)]),
        &empty_held,
        alternatives
    ));
}
#[test]
fn a_key_repeat_does_not_release_a_shift_pressed_after_the_key() {
    let a = keyboard_identity(0x41, 0);
    let mut keys = BTreeSet::from([a]);
    let held = BTreeMap::from([((true, a), 1)]);
    // `a` went down with Moonlight's Shift flag and no Shift key held:
    // Shift is pressed around it.
    let modifiers = unheld_modifiers(a, MODIFIER_SHIFT, &keys, &held);
    assert_eq!(modifiers, MODIFIER_SHIFT);
    let shift = u16::from(SCANCODES[0x10]);
    let key = scan_record(u16::from(SCANCODES[0x41]), false, true);
    let repeat = |mods, keys: &BTreeSet<_>, held: &BTreeMap<_, _>| {
        Injector::repeat_inputs(a, 0, mods, keys, held, false, None)
    };
    assert_eq!(
        repeat(modifiers, &keys, &held),
        [
            scan_record(shift, false, true),
            key,
            scan_record(shift, false, false)
        ]
    );
    // No repeat can release a real Shift pressed by this client or another.
    keys.insert(0xa0);
    assert_eq!(repeat(modifiers, &keys, &held), [key]);
    let shared = BTreeMap::from([((true, a), 1), ((true, 0xa1), 1)]);
    assert_eq!(repeat(modifiers, &BTreeSet::from([a]), &shared), [key]);
    assert_eq!(repeat(0, &BTreeSet::from([a]), &held), [key]);
}
#[test]
fn new_extended_modifier_preserves_legacy_navigation_and_right_modifier_identity() {
    for key in [
        0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2c, 0x2d, 0x2e, 0xa3, 0xa5, 0x5b, 0x5c,
        0x5d, 0x6f,
    ] {
        let legacy = keyboard_identity(key, 0);
        assert_eq!(legacy, keyboard_identity(key, MODIFIER_EXTENDED));
        for down in [true, false] {
            assert!(matches!(
                keyboard(legacy, down, 0),
                Record::Key { extended: true, .. }
            ));
        }
    }
    for key in [0x0d, 0x41, 0xa0, 0xa1, 0xa2, 0xa4] {
        assert!(matches!(
            keyboard(keyboard_identity(key, 0), true, 0),
            Record::Key {
                extended: false,
                ..
            }
        ));
    }
}
fn held_is_unlocked() -> bool {
    for _ in 0..1000 {
        if HELD.try_lock().is_ok() {
            return true;
        }
        std::thread::yield_now();
    }
    false
}
#[test]
fn release_owned_locked_drops_held_before_send_and_retries_under_send_order() {
    thread_local! {
        static ATTEMPTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static SUCCEED_ON: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static HELD_UNLOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
        static ORDER_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    }
    fn probe_send(inputs: &[Record]) -> usize {
        let attempt = ATTEMPTS.get() + 1;
        ATTEMPTS.set(attempt);
        if !held_is_unlocked() {
            HELD_UNLOCKED.set(false);
        }
        if !matches!(
            SEND_ORDER.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ) {
            ORDER_HELD.set(false);
        }
        if SUCCEED_ON.get() == attempt {
            inputs.len()
        } else {
            0
        }
    }

    let key = keyboard_identity(0x7e, 0);
    let mut injector = recording();
    injector.0.inject = probe_send;

    for (succeed_on, expect_ok) in [(2, true), (0, false)] {
        ATTEMPTS.set(0);
        SUCCEED_ON.set(succeed_on);
        HELD_UNLOCKED.set(true);
        ORDER_HELD.set(true);
        let order = SEND_ORDER.lock().unwrap();
        HELD.lock().unwrap().insert((true, key), 1);
        let result = injector.release_owned_locked(
            &order,
            true,
            key,
            Injector::keyboard_input(key, false, 0, false, None),
        );
        drop(order);
        assert_eq!(result.is_ok(), expect_ok);
        assert_eq!(ATTEMPTS.get(), 2);
        assert!(
            HELD_UNLOCKED.get(),
            "HELD must not be locked during SendInput"
        );
        assert!(
            ORDER_HELD.get(),
            "SEND_ORDER must remain held across release and retry"
        );
        assert!(
            !HELD.lock().unwrap().contains_key(&(true, key)),
            "exhausted or succeeded release must leave the key unheld"
        );
    }
}
#[test]
fn due_repeat_acquires_send_order_and_drops_held_before_send() {
    thread_local! {
        static CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static ORDER_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static HELD_UNLOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    fn probe_repeat_send(inputs: &[Record]) -> usize {
        CALLS.set(CALLS.get() + 1);
        ORDER_HELD.set(matches!(
            SEND_ORDER.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        ));
        HELD_UNLOCKED.set(held_is_unlocked());
        inputs.len()
    }

    CALLS.set(0);
    ORDER_HELD.set(false);
    HELD_UNLOCKED.set(false);
    let mut injector = recording();
    injector.0.inject = probe_repeat_send;
    let key = keyboard_identity(0x41, 0);
    injector.repeat = Some((key, 0, 0, Instant::now() - Duration::from_millis(1)));
    injector.due().unwrap();
    assert_eq!(CALLS.get(), 1);
    assert!(
        ORDER_HELD.get(),
        "Injector::due() must hold SEND_ORDER across repeat SendInput"
    );
    assert!(
        HELD_UNLOCKED.get(),
        "Injector::due() must drop HELD before SendInput"
    );
}
#[test]
fn a_key_the_virtual_keyboard_refused_repeats_in_software() {
    // F24, which no other test holds.
    let (key, hid) = (keyboard_identity(0x87, 0), HidKey::Keyboard(0x73));
    for (taken, repeats) in [(true, false), (false, true)] {
        let mut injector = recording();
        HELD_KEY_ROUTES.lock().unwrap().insert(hid, taken);
        injector.hold(Press {
            keyboard: true,
            id: key,
            source: key,
            flags: 0,
            counted: true,
            repeat: Some(0),
            synthetic_modifiers: 0,
            virtual_key: Some(KeyboardRoute::Hid(hid)),
        });
        HELD_KEY_ROUTES.lock().unwrap().remove(&hid);
        assert_eq!(
            injector.repeat.is_some(),
            repeats,
            "taken by the virtual keyboard: {taken}"
        );
    }
}
#[test]
fn releasing_the_repeating_key_promotes_the_previously_held_one() {
    let mut injector = recording();
    let hold = |injector: &mut Injector, key: u32| {
        injector.hold(Press {
            keyboard: true,
            id: key,
            source: key,
            flags: 0,
            counted: true,
            repeat: Some(0),
            synthetic_modifiers: 0,
            virtual_key: None,
        });
    };
    let (a, b, c) = (
        keyboard_identity(0x41, 0),
        keyboard_identity(0x42, 0),
        keyboard_identity(0x43, 0),
    );
    hold(&mut injector, a);
    assert_eq!(injector.repeat.map(|(key, ..)| key), Some(a));
    hold(&mut injector, b);
    assert_eq!(injector.repeat.map(|(key, ..)| key), Some(b));
    hold(&mut injector, c);
    assert_eq!(injector.repeat.map(|(key, ..)| key), Some(c));
    // Releasing a key underneath the active repeater only forgets that key.
    injector.repeat_released(b);
    assert_eq!(injector.repeat.map(|(key, ..)| key), Some(c));
    injector.repeat_released(c);
    // A is still held and resumes repeating, due one period out.
    let (key, _, _, due) = injector.repeat.expect("a held key resumes repeating");
    assert_eq!(key, a);
    assert!(due > Instant::now(), "promoted repeat is due in the future");
    injector.repeat_released(a);
    assert!(injector.repeat.is_none() && injector.repeat_stack.is_empty());
}
#[test]
fn function_keys_f1_through_f24_map_to_expected_scancodes_and_vks() {
    let expected_scans: [(u16, u16); 24] = [
        (0x70, 0x3B),
        (0x71, 0x3C),
        (0x72, 0x3D),
        (0x73, 0x3E),
        (0x74, 0x3F),
        (0x75, 0x40),
        (0x76, 0x41),
        (0x77, 0x42),
        (0x78, 0x43),
        (0x79, 0x44),
        (0x7A, 0x57),
        (0x7B, 0x58),
        (0x7C, 0x64),
        (0x7D, 0x65),
        (0x7E, 0x66),
        (0x7F, 0x67),
        (0x80, 0x68),
        (0x81, 0x69),
        (0x82, 0x6A),
        (0x83, 0x6B),
        (0x84, 0x6C),
        (0x85, 0x6D),
        (0x86, 0x6E),
        (0x87, 0x76),
    ];
    for (vk, scan) in expected_scans {
        for down in [true, false] {
            assert_eq!(
                keyboard(keyboard_identity(vk, 0), down, 0),
                scan_record(scan, false, down)
            );
            assert_eq!(
                keyboard(keyboard_identity(vk, 0), down, 1),
                Record::Key {
                    code: Key::Virtual(vk),
                    extended: false,
                    down
                }
            );
        }
    }
}

/// #418: compare the input that goes to Windows injection with the physical
/// key the virtual keyboard gets. Num Lock is a separate key on the host.
#[test]
fn numpad_and_navigation_keep_distinct_scans_and_hid_usages() {
    use super::super::tests::Recorder;
    for (vk, modifiers, scan, extended, usage) in [
        (0x60, 0, 0x52, false, 0x62),
        (0x61, 0, 0x4f, false, 0x59),
        (0x62, 0, 0x50, false, 0x5a),
        (0x63, 0, 0x51, false, 0x5b),
        (0x64, 0, 0x4b, false, 0x5c),
        (0x65, 0, 0x4c, false, 0x5d),
        (0x66, 0, 0x4d, false, 0x5e),
        (0x67, 0, 0x47, false, 0x5f),
        (0x68, 0, 0x48, false, 0x60),
        (0x69, 0, 0x49, false, 0x61),
        (0x6a, 0, 0x37, false, 0x55),
        (0x6b, 0, 0x4e, false, 0x57),
        (0x6d, 0, 0x4a, false, 0x56),
        (0x6e, 0, 0x53, false, 0x63),
        (0x6f, 0, 0x35, true, 0x54),
        (0x6f, MODIFIER_EXTENDED, 0x35, true, 0x54),
        (0x0d, MODIFIER_EXTENDED, 0x1c, true, 0x58),
        (0x90, 0, 0x45, true, 0x53),
        (0x90, MODIFIER_EXTENDED, 0x45, true, 0x53),
        (0x26, 0, 0x48, true, 0x52), // Up shares keypad 8's scan.
        (0x2e, 0, 0x53, true, 0x4c), // Delete shares decimal's scan.
    ] {
        for down in [true, false] {
            for flags in [0, 1] {
                let input = keyboard(keyboard_identity(vk, modifiers), down, flags);
                if flags == 0 {
                    assert_eq!(input, scan_record(scan, extended, down));
                }
                assert!(
                    matches!(
                        Recorder::key_route(&input),
                        Some(KeyboardRoute::Hid(HidKey::Keyboard(key))) if key == usage
                    ),
                    "VK {vk:#x} produced {input:?}"
                );
            }
        }
    }
}
