//! Counts what a bad network does to a player's input: one side plays a fixed pattern into the
//! client's PC, the other writes down what Windows gets on the host's PC.
//!
//! `input_loss_probe play <seconds> <out.csv> <client's process> [hold <from> <to>]` runs on the
//! client's PC beside a streaming client that has the focus, and ends as soon as it has not, or
//! once this program's standard input closes. It plugs one virtual Xbox controller in, with the
//! host's own code and driver, holds its left trigger about halfway, moves its left stick and taps
//! its buttons; between them it taps F13 to F20 and the two side buttons of the mouse. `hold` also
//! keeps F21 and the controller's Start pressed between those seconds, across an outage.
//!
//! `input_loss_probe watch <seconds> <out.csv> <host's process>` runs on the host's PC in the
//! user's session, for at most those seconds or until `<out.csv>.stop` appears. It polls XInput
//! every millisecond and swallows the keyboard and mouse of that PC, whatever they do, so that no
//! program there reacts to the test (see [`input_catch`]). The host ends with it.
//!
//! Each row is `unix_us,kind,code,down`: `key` with the virtual key, `mouse` with the side button,
//! `click` (left 1, right 2, middle 3), `wheel` and `move`, `pad` with the XInput button mask,
//! `trigger` with the left trigger's value and `pads` with the connected ones as a mask. `reached`
//! is a key or click that came through all the same, `front` another window in front. Every tap
//! uses the next key or button of its row, so a lost one shows as a hole in the order and
//! `tools/hw/input_loss_report.py` can name it.
use anyhow::{Context, Result, bail};
use butterpollo_input_policy::input::Input;
use butterpollo_win_io::input::Injector;
use input_catch::{Catch, row, unix_us};
use std::{
    io::{Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Media::{timeBeginPeriod, timeEndPeriod},
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

mod input_catch;

/// F13 to F20: on hardly any keyboard, and bound to nothing in Windows.
const KEYS: [u16; 8] = [0x7c, 0x7d, 0x7e, 0x7f, 0x80, 0x81, 0x82, 0x83];
/// F21, held across an outage.
const HELD_KEY: u16 = 0x84;
/// Moonlight's numbers of the mouse's side buttons.
const SIDE_BUTTONS: [u8; 2] = [4, 5];
/// A, B, X, Y and the shoulders, as XInput and Moonlight number them.
const PAD_BUTTONS: [u32; 6] = [0x1000, 0x2000, 0x4000, 0x8000, 0x0100, 0x0200];
/// Start, held across an outage.
const HELD_PAD_BUTTON: u32 = 0x0010;

/// When each kind of tap starts and how long it is held, in milliseconds. The periods share no
/// small factor, so every kind meets every other in all orders.
struct Taps {
    period: u64,
    held: u64,
}
const KEY_TAPS: Taps = Taps {
    period: 331,
    held: 47,
};
const MOUSE_TAPS: Taps = Taps {
    period: 509,
    held: 61,
};
const PAD_TAPS: Taps = Taps {
    period: 251,
    held: 53,
};

impl Taps {
    /// The number of the tap at `ms`, and whether it is down.
    fn at(&self, ms: u64) -> (usize, bool) {
        ((ms / self.period) as usize, ms % self.period < self.held)
    }
}

/// What the player holds at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    key: Option<u16>,
    mouse: Option<u8>,
    pad: u32,
    outage: bool,
}

/// The pattern `ms` after its start; nothing is held in the last half second.
fn held(ms: u64, end: u64, outage: Option<(u64, u64)>) -> Held {
    if ms + 500 >= end {
        return Held::default();
    }
    let tap = |taps: &Taps, count: usize| {
        let (number, down) = taps.at(ms);
        down.then_some(number % count)
    };
    let outage = outage.is_some_and(|(from, to)| (from..to).contains(&ms));
    Held {
        key: tap(&KEY_TAPS, KEYS.len()).map(|i| KEYS[i]),
        mouse: tap(&MOUSE_TAPS, SIDE_BUTTONS.len()).map(|i| SIDE_BUTTONS[i]),
        pad: tap(&PAD_TAPS, PAD_BUTTONS.len()).map_or(0, |i| PAD_BUTTONS[i])
            | if outage { HELD_PAD_BUTTON } else { 0 },
        outage,
    }
}

/// A finger resting on the trigger halfway: 124 to 132, never steady.
fn trigger(ms: u64) -> u8 {
    124 + ((ms / 90) * 5 % 9) as u8
}

fn stick(ms: u64) -> [i16; 4] {
    let angle = ms as f64 / 1000. * std::f64::consts::TAU / 3.;
    let axis = |v: f64| (v * 20_000.) as i16;
    [axis(angle.sin()), axis(angle.cos()), 0, 0]
}

fn header(path: &str) -> Result<std::io::BufWriter<std::fs::File>> {
    let mut out = std::io::BufWriter::new(
        std::fs::File::create(path).with_context(|| format!("creating {path}"))?,
    );
    writeln!(out, "unix_us,kind,code,down")?;
    Ok(out)
}

/// Whether the window in front belongs to `client`.
fn in_front(client: u32) -> bool {
    let mut owner = 0;
    // SAFETY: asks who owns the window in front.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut owner)) };
    owner == client
}

/// Plays into `client` only: ends at once when another window comes in front, or when whoever
/// started this closes its input, by intent or because it died.
fn play(seconds: u64, path: &str, client: u32, outage: Option<(u64, u64)>) -> Result<()> {
    let mut out = header(path)?;
    let left_alone = Arc::new(AtomicBool::new(false));
    std::thread::spawn({
        let left_alone = left_alone.clone();
        move || {
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
            left_alone.store(true, SeqCst);
        }
    });
    let mut injector = Injector::new("", "vhf_xbox")?;
    let pad = |buttons: u32, ms: u64| Input::Controller {
        id: 0,
        active: 1,
        buttons,
        left_trigger: trigger(ms),
        right_trigger: 0,
        sticks: stick(ms),
    };
    injector.apply(&Input::Arrival {
        id: 0,
        kind: 1,
        capabilities: 1,
        buttons: 0xf3ff,
    })?;
    injector.apply(&pad(0, 0))?;
    // Windows, the client and the host take a moment to see a new controller.
    std::thread::sleep(Duration::from_secs(3));
    println!("PLAYING for {seconds} s");
    let (start, end) = (Instant::now(), seconds * 1000);
    let mut before = Held::default();
    let key = |key: u16, down: bool| Input::Keyboard {
        key,
        modifiers: 0,
        flags: 0,
        down,
    };
    let mut refused = 0u32;
    loop {
        let ms = start.elapsed().as_millis() as u64;
        if ms >= end {
            break;
        }
        let why = if left_alone.load(SeqCst) {
            Some("whoever started it is gone")
        } else if !in_front(client) {
            Some("the client is not in front")
        } else {
            None
        };
        if let Some(why) = why {
            injector.release_all();
            out.flush()?;
            bail!("stopped at {ms} ms: {why}");
        }
        let now = held(ms, end, outage);
        let mut events = Vec::new();
        let mut change = |kind: &str, code: u32, down: bool, event: Option<Input>| {
            events.extend(event);
            writeln!(out, "{},{kind},{code},{}", unix_us(), u8::from(down))
        };
        for (code, down) in [(before.key, false), (now.key, true)] {
            if let Some(code) = code.filter(|_| before.key != now.key) {
                change("key", code.into(), down, Some(key(code, down)))?;
            }
        }
        for (button, down) in [(before.mouse, false), (now.mouse, true)] {
            if let Some(button) = button.filter(|_| before.mouse != now.mouse) {
                let event = Input::MouseButton { button, down };
                change("mouse", u32::from(button) - 3, down, Some(event))?;
            }
        }
        if before.outage != now.outage {
            let event = key(HELD_KEY, now.outage);
            change("key", HELD_KEY.into(), now.outage, Some(event))?;
        }
        for button in PAD_BUTTONS.into_iter().chain([HELD_PAD_BUTTON]) {
            if (before.pad ^ now.pad) & button != 0 {
                change("pad", button, now.pad & button != 0, None)?;
            }
        }
        events.push(pad(now.pad, ms));
        refused += injector.apply_all(&events).len() as u32;
        if injector.refresh().is_err() {
            refused += 1;
        }
        before = now;
        std::thread::sleep(Duration::from_millis(4));
    }
    out.flush()?;
    println!("PLAYED refused={refused}");
    if refused != 0 {
        bail!("Windows refused {refused} events of the player");
    }
    Ok(())
}

type GetState = unsafe extern "system" fn(u32, *mut [u32; 4]) -> u32;

/// Polls XInput until `end`: a controller that was there when the watch began is not the player's.
fn poll_pads(end: Instant, over: &AtomicBool) -> Result<()> {
    let system = std::env::var("SystemRoot").context("SystemRoot is not set")?;
    // SAFETY: xinput1_4 from System32 has no loader requirements, the signature is
    // XInputGetState's (XINPUT_STATE is 16 bytes, 4-aligned), and the library outlives the pointer.
    let library = unsafe { libloading::Library::new(format!(r"{system}\System32\xinput1_4.dll"))? };
    // SAFETY: as above.
    let get = *unsafe { library.get::<GetState>(b"XInputGetState\0")? };
    let read = |index: u32| {
        let mut state = [0u32; 4];
        // SAFETY: `state` has XINPUT_STATE's size and alignment and outlives the call.
        (unsafe { get(index, &mut state) } == 0).then_some(state[1])
    };
    let others: Vec<bool> = (0..4).map(|i| read(i).is_some()).collect();
    let mut last = [None; 4];
    // XInput asks Windows for absent controllers every time, which takes long: only now and then.
    let mut looked = Instant::now() - Duration::from_secs(1);
    while Instant::now() < end && !over.load(SeqCst) {
        let look = looked.elapsed() >= Duration::from_millis(500);
        if look {
            looked = Instant::now();
        }
        for index in (0..4).filter(|&i| !others[i]) {
            if last[index].is_none() && !look {
                continue;
            }
            let state = read(index as u32);
            if state.is_some() != last[index].is_some() {
                row("pads", 1 << index, state.is_some());
            }
            let (old, new) = (last[index].unwrap_or(0), state.unwrap_or(0));
            for button in (0..16).map(|bit| 1u32 << bit) {
                if (old ^ new) & button != 0 {
                    row("pad", button, new & button != 0);
                }
            }
            let trigger = |state: u32| state >> 16 & 0xff;
            if trigger(old) != trigger(new) {
                row("trigger", trigger(new), trigger(new) != 0);
            }
            last[index] = state;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

/// Returns the process's exit code.
fn watch(seconds: u64, path: &str, host: u32) -> Result<i32> {
    let mut out = header(path)?;
    input_catch::last_resort(host, seconds + 15);
    let mut catch = Catch::start(host, seconds, path)?;
    let end = Instant::now() + Duration::from_secs(seconds);
    let over = Arc::new(AtomicBool::new(false));
    let pads = std::thread::spawn({
        let over = over.clone();
        move || poll_pads(end, &over)
    });
    println!("CATCHING for at most {seconds} s");
    let why = loop {
        let why = catch.turn();
        // Written as it goes: a run that is cut short keeps its rows.
        for row in input_catch::take_rows() {
            writeln!(out, "{row}")?;
        }
        out.flush()?;
        if let Some(why) = why {
            break why;
        }
    };
    catch.finish();
    over.store(true, SeqCst);
    pads.join().expect("the controller thread panicked")?;
    for row in input_catch::take_rows() {
        writeln!(out, "{row}")?;
    }
    out.flush()?;
    println!(
        "CAUGHT end={why:?} reached={} pointer_moved={}",
        catch.reached(),
        catch.pointer_moved
    );
    Ok(why.exit_code())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let ms = |text: &str| text.parse::<u64>().map(|s| s * 1000);
    // SAFETY: paired with timeEndPeriod below; the taps and polls need 1 ms sleeps.
    unsafe { timeBeginPeriod(1) };
    let result = match args[..] {
        ["play", seconds, path, client] => play(seconds.parse()?, path, client.parse()?, None),
        ["play", seconds, path, client, "hold", from, to] => play(
            seconds.parse()?,
            path,
            client.parse()?,
            Some((ms(from)?, ms(to)?)),
        ),
        ["watch", seconds, path, host] => {
            let code = watch(seconds.parse()?, path, host.parse()?)?;
            if code != 0 {
                std::process::exit(code);
            }
            Ok(())
        }
        _ => bail!(
            "usage: input_loss_probe play <seconds> <out.csv> <client's process> [hold <from> <to>] | watch <seconds> <out.csv> <host's process>"
        ),
    };
    // SAFETY: see timeBeginPeriod above.
    unsafe { timeEndPeriod(1) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tap_takes_the_next_key_and_ends_before_the_one_after_it() {
        let end = 60_000;
        let (mut presses, mut before) = (Vec::new(), None);
        for ms in 0..end {
            let key = held(ms, end, None).key;
            if key != before {
                assert!(
                    before.is_none() || key.is_none(),
                    "two keys meet at {ms} ms"
                );
                presses.extend(key);
            }
            before = key;
        }
        assert_eq!(before, None, "a key stays down at the end");
        assert_eq!(presses.len() as u64, (end - 500).div_ceil(KEY_TAPS.period));
        for (i, key) in presses.iter().enumerate() {
            assert_eq!(*key, KEYS[i % KEYS.len()], "press {i}");
        }
    }

    #[test]
    fn the_trigger_moves_but_is_never_let_go() {
        let values: std::collections::BTreeSet<u8> = (0..10_000).map(trigger).collect();
        assert!(values.len() > 1);
        assert!(values.iter().all(|v| (124..=132).contains(v)), "{values:?}");
    }

    #[test]
    fn an_outage_is_met_with_a_key_and_a_button_held() {
        let at = |ms| held(ms, 60_000, Some((10_000, 20_000)));
        assert!(!at(9_999).outage && at(10_000).outage && !at(20_000).outage);
        assert_eq!(at(15_000).pad & HELD_PAD_BUTTON, HELD_PAD_BUTTON);
        assert_eq!(at(25_000).pad & HELD_PAD_BUTTON, 0);
    }
}
