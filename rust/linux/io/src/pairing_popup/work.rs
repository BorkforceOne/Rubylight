//! One local Work question. The focused window and the physical keyboard
//! must independently see the same fresh F8 press and release.
use super::sdl::Screen;
use crate::local_input::{self, RawInputPacket};
use anyhow::{Context, Result, ensure};
use butterpollo_input_policy::couch_menu::font::{self, Type, Weight::*};
use butterpollo_session::couch_menu_model::{Canvas, theme::*};
use sdl3_sys::everything::*;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const SIZE: [i32; 2] = [1040, 760];
const WIDTH: f32 = 936.;

fn panel(question: &str, body: &str) -> Result<Canvas> {
    ensure!(question.len() <= 192 && body.len() <= 1536);
    let mut canvas = Canvas::panel(SIZE, 1.);
    let title = Type::new(Bold, 40.);
    ensure!(font::uncovered(question).is_none() && title.width(question) <= WIDTH);
    canvas.text(
        "Rubylight Work",
        Type::new(Semibold, 25.),
        [52., 63.],
        MUTED,
    );
    canvas.text(question, title, [52., 130.], INK);
    let style = Type::new(Regular, 26.);
    let mut y = 196.;
    for paragraph in body.lines() {
        ensure!(
            font::uncovered(paragraph).is_none(),
            "unsupported device label"
        );
        if paragraph.is_empty() {
            y += 17.;
            continue;
        }
        let lines = if style.width(paragraph) <= WIDTH {
            vec![paragraph.to_owned()]
        } else {
            style.wrap(paragraph, WIDTH, 12)
        };
        // A missing label or omitted permission must never be approvable.
        ensure!(lines.join(" ") == paragraph);
        for line in lines {
            ensure!(y <= 580.);
            canvas.text(&line, style, [52., y], INK_2);
            y += 36.;
        }
    }
    canvas.rounded([52., 628., 936., 80.], 16., KEYCAP);
    let action = Type::new(Semibold, 27.);
    canvas.text("Esc   Deny", action, [80., 677.], DANGER);
    canvas.text(
        "Press and release F8 to allow once",
        action,
        [514., 677.],
        INK,
    );
    Ok(canvas)
}

#[derive(Default, Clone, Copy)]
struct Press {
    down: Option<Instant>,
    up: Option<Instant>,
}

impl Press {
    fn record(&mut self, down: bool, now: Instant) -> bool {
        if self.up.is_some() || down != self.down.is_none() {
            return false;
        }
        if down {
            self.down = Some(now)
        } else {
            self.up = Some(now)
        }
        true
    }

    fn matches(self, other: Self, now: Instant) -> Result<bool> {
        // Either input queue can arrive first. Never reuse an unmatched
        // physical event, or approve one seen only by SDL (e.g. XTEST).
        for pair in [(self.down, other.down), (self.up, other.up)] {
            let distance = match pair {
                (Some(a), Some(b)) => a.max(b).duration_since(a.min(b)),
                (Some(at), None) | (None, Some(at)) => now.saturating_duration_since(at),
                (None, None) => Duration::ZERO,
            };
            ensure!(
                distance <= Duration::from_millis(180),
                "unmatched confirmation key"
            );
        }
        Ok(self.up.is_some() && other.up.is_some())
    }
}

pub(super) fn confirm(question: &str, body: &str) -> Result<bool> {
    let canvas = panel(question, body)?;
    let mut screen = Screen::open(c"Rubylight Work", SIZE)?;
    screen.draw(&canvas.rgba)?;
    let physical = Arc::new(Mutex::new(Some(Press::default())));
    let mut subscription = None;
    let mut focused = Press::default();
    loop {
        let (kind, event) = screen.next(50)?;
        match kind {
            SDL_EVENT_QUIT | SDL_EVENT_WINDOW_OCCLUDED | SDL_EVENT_WINDOW_HIDDEN => {
                return Ok(false);
            }
            SDL_EVENT_WINDOW_EXPOSED | SDL_EVENT_WINDOW_PIXEL_SIZE_CHANGED => {
                screen.draw(&canvas.rgba)?
            }
            _ => {}
        }
        if !screen.focused {
            continue;
        }
        if subscription.is_none() {
            let events = physical.clone();
            let lost = physical.clone();
            subscription = Some(local_input::subscribe_raw_input_monitored(
                move |packet| {
                    if let RawInputPacket::Keyboard {
                        has_device: true,
                        is_local_device: true,
                        vkey: 0x77,
                        flags,
                        ..
                    } = packet
                    {
                        let mut state = events.lock().unwrap();
                        if state
                            .as_mut()
                            .is_some_and(|press| !press.record(flags == 0, Instant::now()))
                        {
                            *state = None;
                        }
                    }
                },
                move || *lost.lock().unwrap() = None,
            )?);
            continue;
        }
        ensure!(subscription.as_ref().is_some_and(|s| s.has_f8()));
        if matches!(kind, SDL_EVENT_KEY_DOWN | SDL_EVENT_KEY_UP) {
            // SAFETY: this is a keyboard event, as checked above.
            let key = unsafe { event.key };
            if matches!(
                key.scancode,
                SDL_SCANCODE_ESCAPE | SDL_SCANCODE_RETURN | SDL_SCANCODE_KP_ENTER
            ) {
                return Ok(false);
            }
            if key.scancode == SDL_SCANCODE_F8 && !key.repeat {
                ensure!(
                    key.r#mod.0 & (SDL_KMOD_CTRL | SDL_KMOD_SHIFT | SDL_KMOD_ALT | SDL_KMOD_GUI).0
                        == 0
                );
                ensure!(focused.record(kind == SDL_EVENT_KEY_DOWN, Instant::now()));
            }
        }
        let raw = physical
            .lock()
            .unwrap()
            .context("local confirmation interrupted")?;
        if focused.matches(raw, Instant::now())? {
            return Ok(super::interactive_session()
                && screen.still_focused()
                && subscription.as_ref().is_some_and(|s| s.has_f8())
                && physical.lock().unwrap().is_some());
        }
    }
}

#[test]
fn confirmation_needs_both_edges_from_both_sources() {
    let now = Instant::now();
    let mut key = Press::default();
    let mut local = Press::default();
    assert!(key.record(true, now) && key.record(false, now));
    assert!(!key.matches(local, now).unwrap());
    assert!(key.matches(local, now + Duration::from_secs(1)).is_err());
    assert!(local.record(true, now));
    assert!(!key.matches(local, now).unwrap());
    assert!(local.record(false, now) && key.matches(local, now).unwrap());
    assert!(!local.record(true, now));
}
