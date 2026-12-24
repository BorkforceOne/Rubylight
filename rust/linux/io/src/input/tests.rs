//! Linux session delivery and desktop integration using a recording sink.
use super::*;
use std::time::Instant;

thread_local! {
    static CALLS: std::cell::RefCell<Vec<Vec<Record>>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn record(inputs: &[Record]) -> usize {
    CALLS.with_borrow_mut(|calls| calls.push(inputs.to_vec()));
    inputs.len()
}
fn calls() -> Vec<Vec<Record>> {
    CALLS.take()
}
fn recording() -> Injector {
    let mut injector = Injector::new("missing-test-output", "vhf").unwrap();
    injector.inject = record;
    injector
}
fn area(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}
fn absolute(x: i16, y: i16) -> Event {
    Event::Absolute {
        x,
        y,
        width: 100,
        height: 100,
    }
}
fn key(key: u16, down: bool, flags: u8) -> Event {
    Event::Keyboard {
        key,
        modifiers: 0,
        flags,
        down,
    }
}
fn click(button: u8, down: bool) -> Event {
    Event::MouseButton { button, down }
}
fn finger(event: u8, id: u32, x: f32) -> Event {
    Event::Touch {
        event,
        id,
        x,
        y: 0.5,
        pressure: 0.5,
        major: 0.,
        minor: 0.,
        rotation: u16::MAX,
    }
}

/// The text field watcher hears where a tap was (Rubylight#338), from the desktop's own corner
/// and not from the leftmost monitor's, and nothing of a scroll or of two fingers.
#[test]
fn a_tap_is_told_with_its_place_on_the_desktop() {
    thread_local!(static TAPS: std::cell::RefCell<Vec<[i32; 2]>> = const { std::cell::RefCell::new(Vec::new()) });
    let mut injector = recording();
    injector.input.tapped = |at| TAPS.with_borrow_mut(|taps| taps.push(at));
    injector.lookup = None;
    injector.rect = Some(area(-1000, 0, 0, 1001));
    injector.virtual_screen = Some(area(-1000, -200, 1920, 1080));
    injector.touch = touch_pen::Touch::recording(&injector.output);
    let mut pass = |events: &[Event]| {
        assert!(injector.apply_all(events).is_empty());
        TAPS.take()
    };
    let tap = pass(&[finger(1, 1, 0.5), finger(2, 1, 0.5)]);
    assert!(matches!(tap[..], [[-501..=-500, 500]]), "{tap:?}");
    let scroll = [finger(1, 1, 0.2), finger(3, 1, 0.6), finger(2, 1, 0.6)];
    assert!(pass(&scroll).is_empty());
    let pinch = [
        finger(1, 1, 0.2),
        finger(1, 2, 0.3),
        finger(2, 2, 0.3),
        finger(2, 1, 0.2),
    ];
    assert!(pass(&pinch).is_empty());
    pass(&[absolute(50, 50)]);
    assert!(pass(&[click(1, true)]).is_empty());
    assert_eq!(pass(&[click(1, false)]).len(), 1, "a click");
    assert!(pass(&[click(3, true), click(3, false)]).is_empty());
    assert!(pass(&[finger(1, 3, 0.5), finger(7, 3, 0.5)]).is_empty());
    assert!(
        !injector.input.tap.up([-500, 500], Instant::now(), 0),
        "every contact was taken back"
    );
    calls();
}

#[test]
fn switch_profiles_advertise_controller_motion_capability_bit_for_stock_moonlight() {
    for setting in [
        "gamepad=vhf",
        "gamepad=vhf_ds4",
        "gamepad=vhf_dualsense",
        "gamepad=vhf_switch",
        "gamepad=usbip_switch2",
        "gamepad=disabled",
        "controller=false",
    ] {
        let config = butterpollo_config::config::Config::parse(setting).unwrap();
        let enabled = !matches!(setting, "gamepad=disabled" | "controller=false");
        let motion = |supported| capabilities_with(&config, true, supported, supported) & 2 != 0;
        assert!(!motion(false), "evdev-only pads have no motion sensors");
        assert_eq!(motion(true), enabled, "{setting}");
    }
}

/// An injector for the first display, if this machine has one.
fn on_first_display() -> Option<(Injector, String)> {
    let name = rubylight_linux_desktop::outputs()
        .ok()?
        .into_iter()
        .next()?
        .name;
    let mut injector = Injector::new(&name, "vhf").unwrap();
    injector.inject = record;
    Some((injector, name))
}

#[test]
fn absolute_input_waits_for_the_display_lookup_it_needs() {
    let Some((mut injector, _)) = on_first_display() else {
        return;
    };
    // Created at once; the display is looked up on another thread.
    assert!(injector.rect.is_none());
    assert!(injector.lookup.as_ref().is_some_and(|l| l.thread.is_some()));
    let events = [absolute(0, 0)];
    assert!(injector.apply_all(&events).is_empty());
    assert!(injector.rect.is_some());
    assert_eq!(calls().len(), 1);
}

#[test]
fn returning_to_the_current_display_discards_an_obsolete_lookup() {
    let mut injector = recording();
    injector.settle_lookup(true);
    let output = injector.output.clone();
    let current = area(0, 0, 100, 100);
    injector.rect = Some(current);
    injector.lookup = Some(Lookup {
        output: "other-missing-test-output".into(),
        started: Instant::now(),
        thread: Some(std::thread::spawn(|| Ok(area(100, 0, 200, 100)))),
    });
    injector.set_output(&output);
    assert_eq!(injector.display(), Some(current));
    assert_eq!(injector.output, output);
}

#[test]
fn a_renamed_display_is_looked_up_without_holding_up_the_pass() {
    let Some((mut injector, first)) = on_first_display() else {
        return;
    };
    injector.settle_lookup(true);
    let rect = injector.rect.unwrap();
    // The session names a display that does not exist (yet): absolute
    // input keeps the display it has until the new one is found.
    injector.set_output("missing-test-output");
    let lookup = injector.lookup.as_ref().unwrap();
    assert!(lookup.thread.is_some() && lookup.output == "missing-test-output");
    assert_eq!(injector.output, first);
    let started = lookup.started;
    injector.settle_lookup(true);
    assert_eq!(
        (injector.rect, injector.output.as_str()),
        (Some(rect), &*first)
    );
    // A name not found is not looked up again on every pass.
    injector.set_output("missing-test-output");
    if started.elapsed() < RECT_INTERVAL {
        assert!(injector.lookup.as_ref().unwrap().thread.is_none());
    }
}

#[test]
fn input_starts_before_the_stream_display_exists_and_ignores_absolute_input() {
    let mut input = recording();
    assert!(input.rect.is_none());
    let step = |x| Event::Relative { x, y: 0 };
    let pen = Event::Pen {
        event: 1,
        tool: 1,
        buttons: 0,
        x: 0.5,
        y: 0.5,
        pressure: 0.5,
        rotation: u16::MAX,
        tilt: u8::MAX,
        roll: u16::MAX,
    };
    assert!(
        input
            .apply_all(&[
                step(1),
                finger(1, 7, 0.5),
                step(2),
                pen,
                step(3),
                absolute(10, 20)
            ])
            .is_empty()
    );
    assert_eq!(
        calls(),
        [1, 2, 3].map(|x| vec![Record::Relative { x, y: 0 }])
    );
    assert!(input.input.absolute);
    input.set_output("other-missing-test-output");
    assert!(input.rect.is_none());
    assert_eq!(input.output, "other-missing-test-output");
    assert_eq!(input.lookup.as_ref().unwrap().output, input.output);
}

#[test]
fn observed_cursor_is_read_onto_the_stream() {
    let Some((mut injector, _)) = on_first_display() else {
        return;
    };
    injector.lookup = None;
    assert_eq!(injector.os_cursor(), None);
    injector.resolve_rect();
    if injector.display().is_none() {
        return;
    }
    injector.set_stream_size(1280, 720);
    if let Some(reading) = injector.os_cursor() {
        assert_eq!(reading.clip, None);
        assert!(
            reading
                .position
                .is_none_or(|(x, y)| (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y))
        );
    }
}

#[test]
#[ignore = "reads this PC's cursor; timing"]
fn os_cursor_cost() {
    const READS: usize = 10_000;
    let (mut injector, name) = on_first_display().expect("a display");
    injector.set_stream_size(1920, 1080);
    injector.display().expect("the display's rectangle");
    injector.os_cursor().expect("capture cursor");
    let all = Instant::now();
    let mut took: Vec<Duration> = (0..READS)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(injector.os_cursor()).expect("capture cursor");
            start.elapsed()
        })
        .collect();
    let all = all.elapsed();
    took.sort_unstable();
    let micros = |d: Duration| d.as_secs_f64() * 1e6;
    println!(
        "os_cursor on {name}, {READS} reads: average {:.2} us (whole loop), min {:.2} us, median {:.2} us, p99 {:.2} us, max {:.2} us",
        micros(all) / READS as f64,
        micros(took[0]),
        micros(took[READS / 2]),
        micros(took[READS * 99 / 100]),
        micros(took[READS - 1]),
    );
}

/// Sets the layout with this id and lets it take over if it can.
fn use_layout(injector: &mut Injector, klid: Option<u32>) {
    injector.set_keyboard_layout(klid.map(|klid| crate::keylayout::Layout::load(klid).unwrap()));
    injector.follow_keyboard_layout();
}

fn scan(code: u16, extended: bool, down: bool) -> Record {
    Record::Key {
        code: Key::Scan(code),
        extended,
        down,
    }
}

#[test]
fn non_normalized_keys_follow_the_device_layout_between_presses() {
    let mut i = recording();
    use_layout(&mut i, Some(0x0407));
    i.apply(&key(0x5a, true, 1)).unwrap();
    use_layout(&mut i, Some(0x040c));
    assert_eq!(i.input.layout().map(|l| l.klid()), Some(0x0407));
    i.apply(&key(0x5a, false, 1)).unwrap();
    i.follow_keyboard_layout();
    assert!(
        i.apply_all(&[
            key(0x5a, true, 1),
            key(0x5a, false, 1),
            key(0x5a, true, 0),
            key(0x5a, false, 0)
        ])
        .is_empty()
    );
    let expected = [0x15, 0x11, 0x2c]
        .map(|code| [scan(code, false, true), scan(code, false, false)])
        .concat();
    assert_eq!(calls().concat(), expected);
    i.input.policy.always_send_scancodes = false;
    assert!(
        i.apply_all(&[key(0xde, true, 1), key(0xde, false, 1)])
            .is_empty()
    );
    assert_eq!(
        calls().concat(),
        [true, false].map(|down| Record::virtual_key(0xde, down))
    );
    use_layout(&mut i, None);
    assert!(i.input.layout().is_none());
}

#[test]
fn altgr_combinations_use_the_device_layout() {
    for (klid, vk, code) in [
        (0x0407, 0x4d, 0x32),
        (0x040c, 0x30, 0x0b),
        (0x0809, 0x34, 0x05),
    ] {
        let mut i = recording();
        use_layout(&mut i, Some(klid));
        assert!(
            i.apply_all(&[
                key(0xa5, true, 1),
                key(vk, true, 1),
                key(vk, false, 1),
                key(0xa5, false, 1)
            ])
            .is_empty()
        );
        assert_eq!(
            calls().concat(),
            [
                scan(0x38, true, true),
                scan(code, false, true),
                scan(code, false, false),
                scan(0x38, true, false)
            ]
        );
    }
}

#[test]
fn a_streamed_window_that_went_loses_its_rectangle_and_a_display_keeps_its_last() {
    let old = area(10, 20, 810, 620);
    let moved = area(0, 0, 800, 600);
    let window = "window:0x10010/1234@first";
    assert_eq!(
        reread_rect(window, Some(old), None),
        None,
        "absolute input waits"
    );
    assert_eq!(reread_rect(window, Some(old), Some(moved)), Some(moved));
    assert_eq!(reread_rect("first", Some(old), None), Some(old));
    assert_eq!(reread_rect("first", Some(old), Some(moved)), Some(moved));
}

#[test]
fn a_streamed_window_is_followed_more_often_than_a_display_and_a_closed_one_takes_no_input() {
    let window = "window:0x7fff0010/4@first";
    assert_eq!(rect_interval(window), WINDOW_RECT_INTERVAL);
    assert_eq!(rect_interval("first"), RECT_INTERVAL);
    assert!(WINDOW_RECT_INTERVAL < RECT_INTERVAL);
    // No such window: absolute input waits instead of landing on a display.
    assert!(display_rect(window).is_err());
    assert!(current_rect(window).is_none());
}

#[test]
fn display_does_not_block_on_rename_lookup_when_rect_is_known() {
    let mut injector = recording();
    let current = area(0, 0, 1920, 1080);
    injector.rect = Some(current);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    injector.lookup = Some(Lookup {
        output: "other-missing-test-output".into(),
        started: Instant::now(),
        thread: Some(std::thread::spawn(move || {
            let _ = rx.recv_timeout(Duration::from_secs(5));
            Ok(current)
        })),
    });
    let started = Instant::now();
    assert_eq!(injector.display(), Some(current));
    assert!(started.elapsed() < Duration::from_millis(100));
    assert!(injector.lookup.as_ref().unwrap().thread.is_some());
    drop(tx);
    let lookup = injector.lookup.take().unwrap();
    assert_eq!(lookup.thread.unwrap().join().unwrap().unwrap(), current);
}
