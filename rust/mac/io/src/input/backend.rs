//! Stateful translation from session `Record`s into macOS `PostedEvent`s.

use super::{
    keymap::{ModifierKey, ModifierState, key_extra_flags, mac_keycode},
    sink::{EventSink, MouseMoveKind, PostedEvent},
};
use anyhow::{Context, Result};
use butterpollo_session::input_dispatch::{Record, Rect};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// Maximum pointer movement in points between successive clicks to count as a multi-click.
const DOUBLE_CLICK_SLOP: f64 = 5.0;
/// Window during which an unchanged live cursor position is treated as asynchronous WindowServer
/// lag rather than a captured/disassociated cursor.
const CURSOR_LAG_WINDOW: Duration = Duration::from_millis(20);
/// Continuous smooth-scroll pixels per full mouse wheel notch (120 units = 3 lines * 10 px).
const PIXELS_PER_NOTCH: i32 = 30;
/// Discrete lines per full mouse wheel notch when `high_resolution_scrolling` is disabled.
const LINES_PER_NOTCH: i32 = 3;

/// Per-button state remembered from mouse-down through drag and mouse-up.
#[derive(Clone, Copy, Debug)]
struct HeldButton {
    click_state: i64,
    event_number: i64,
}

struct BackendState {
    sink: Box<dyn EventSink>,
    /// Whether `high_resolution_scrolling` emits continuous pixel scroll or discrete lines.
    high_res_scroll: bool,
    /// System double-click window.
    double_click_interval: Duration,
    /// Clock hook so tests advance time deterministically without sleeping.
    now: fn() -> Instant,
    /// Cached streamed display rectangle in CoreGraphics points.
    display: Option<Rect>,
    /// Cached virtual screen bounding rectangle in CoreGraphics points.
    screen: Option<Rect>,
    /// Tracked pointer position in CoreGraphics points.
    cursor: Option<(f64, f64)>,
    /// Live cursor position last read from the OS before posting a move.
    prev_live_cursor: Option<(f64, f64)>,
    /// When the last move was posted, to avoid losing deltas at 1000 Hz while WindowServer catches up.
    last_move_at: Option<Instant>,
    /// Active left/right modifier flags and Caps Lock toggle.
    modifiers: ModifierState,
    /// Non-modifier macOS keycodes currently held down, to mark repeated `KeyDown`s as autorepeat.
    held_keys: BTreeSet<u16>,
    /// Held Moonlight mouse buttons (1..=5) with their click state and event number.
    held_buttons: BTreeMap<u8, HeldButton>,
    /// Multi-click tracking across successive clicks.
    last_click_button: Option<u8>,
    last_click_at: Option<Instant>,
    last_click_pos: Option<(f64, f64)>,
    click_count: i64,
    next_event_number: i64,
    /// Sub-pixel continuous scroll remainders (vertical, horizontal) in 1/120th-pixel units.
    scroll_remainder: [i32; 2],
    /// High UTF-16 surrogates awaiting their low surrogate, tracked separately for down and up.
    surrogate_down: Option<u16>,
    surrogate_up: Option<u16>,
}

/// Thread-safe native delivery backend owned by [`super::Injector`].
pub(crate) struct Backend {
    state: Mutex<BackendState>,
}

impl Backend {
    pub(crate) fn new(
        sink: Box<dyn EventSink>,
        high_res_scroll: bool,
        double_click_interval: Duration,
        now: fn() -> Instant,
    ) -> Self {
        let caps_lock = sink.initial_caps_lock();
        Self {
            state: Mutex::new(BackendState {
                sink,
                high_res_scroll,
                double_click_interval,
                now,
                display: None,
                screen: None,
                cursor: None,
                prev_live_cursor: None,
                last_move_at: None,
                modifiers: ModifierState::with_caps_lock(caps_lock),
                held_keys: BTreeSet::new(),
                held_buttons: BTreeMap::new(),
                last_click_button: None,
                last_click_at: None,
                last_click_pos: None,
                click_count: 0,
                next_event_number: 1,
                scroll_remainder: [0; 2],
                surrogate_down: None,
                surrogate_up: None,
            }),
        }
    }

    /// Updates the cached streamed display and virtual screen rectangles (in CoreGraphics points).
    pub(crate) fn set_geometry(&self, display: Option<Rect>, screen: Option<Rect>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.display = display;
        state.screen = screen;
    }

    /// Reads the live OS cursor position and visibility from the sink.
    pub(crate) fn cursor_reading(&self) -> Option<(bool, (f64, f64))> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let pos = state.sink.cursor_location()?;
        Some((state.sink.cursor_visible(), pos))
    }

    /// Clears transient per-stream accumulators (sub-pixel scroll and partial UTF-16 surrogates).
    pub(crate) fn clear_transient(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.scroll_remainder = [0; 2];
        state.surrogate_down = None;
        state.surrogate_up = None;
    }

    /// Delivers `inputs` in order, returning how many succeeded and the first error if any failed.
    pub(crate) fn inject(&self, inputs: &[Record]) -> (usize, Result<()>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if inputs.iter().any(|r| {
            matches!(
                r,
                Record::Relative { .. } | Record::Button { .. } | Record::Absolute { .. }
            )
        }) {
            state.sync_cursor_before_batch();
        }
        for (index, &record) in inputs.iter().enumerate() {
            if let Err(error) = state.deliver(record) {
                return (index, Err(error));
            }
        }
        (inputs.len(), Ok(()))
    }
}

impl BackendState {
    fn sync_cursor_before_batch(&mut self) {
        let Some(live) = self.sink.cursor_location() else {
            return;
        };
        let now = (self.now)();
        let recent_lag = self.prev_live_cursor == Some(live)
            && self
                .last_move_at
                .is_some_and(|at| now.saturating_duration_since(at) < CURSOR_LAG_WINDOW);
        if !recent_lag || self.cursor.is_none() {
            self.cursor = Some(live);
            self.prev_live_cursor = Some(live);
        }
    }

    fn current_cursor(&mut self) -> (f64, f64) {
        if let Some(pos) = self.cursor {
            return pos;
        }
        if let Some(live) = self.sink.cursor_location() {
            self.cursor = Some(live);
            self.prev_live_cursor = Some(live);
            return live;
        }
        if let Some(display) = self.display {
            let center = (
                f64::from(display.left) + f64::from((display.right - display.left).max(0)) * 0.5,
                f64::from(display.top) + f64::from((display.bottom - display.top).max(0)) * 0.5,
            );
            self.cursor = Some(center);
            return center;
        }
        (0.0, 0.0)
    }

    fn clamp_to_display(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let Some(display) = self.display else {
            return (x, y);
        };
        if display.right <= display.left || display.bottom <= display.top {
            return (x, y);
        }
        let min_x = f64::from(display.left);
        let max_x = f64::from(display.right - 1);
        let min_y = f64::from(display.top);
        let max_y = f64::from(display.bottom - 1);
        (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
    }

    fn active_drag(&self) -> (MouseMoveKind, u32, i64) {
        if let Some(left) = self.held_buttons.get(&1) {
            return (MouseMoveKind::LeftDragged, 0, left.click_state);
        }
        if let Some(right) = self.held_buttons.get(&3) {
            return (MouseMoveKind::RightDragged, 1, right.click_state);
        }
        if let Some((&button, held)) = self.held_buttons.iter().next() {
            return (
                MouseMoveKind::OtherDragged,
                moonlight_to_cg_button(button),
                held.click_state,
            );
        }
        (MouseMoveKind::Moved, 0, 0)
    }

    fn deliver(&mut self, record: Record) -> Result<()> {
        match record {
            Record::Relative { x, y } => self.deliver_relative(x, y),
            Record::Absolute { x, y } => self.deliver_absolute(x, y),
            Record::Button { button, down } => self.deliver_button(button, down),
            Record::Scroll { amount, horizontal } => self.deliver_scroll(amount, horizontal),
            Record::Key {
                code,
                extended,
                down,
            } => self.deliver_key(code, extended, down),
            Record::Unicode { unit, down } => self.deliver_unicode(unit, down),
        }
    }

    fn deliver_relative(&mut self, dx: i32, dy: i32) -> Result<()> {
        let current = self.current_cursor();
        let next = self.clamp_to_display((current.0 + f64::from(dx), current.1 + f64::from(dy)));
        let (kind, button, click_state) = self.active_drag();
        let event = PostedEvent::MouseMove {
            kind,
            button,
            position: next,
            delta: (dx, dy),
            click_state,
            flags: self.modifiers.flags(),
        };
        self.sink.post(&event)?;
        self.cursor = Some(next);
        self.last_move_at = Some((self.now)());
        Ok(())
    }

    fn deliver_absolute(&mut self, x: i32, y: i32) -> Result<()> {
        let screen = self.screen.or(self.display).unwrap_or(Rect {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1,
        });
        let span_x = f64::from((screen.right - screen.left - 1).max(0));
        let span_y = f64::from((screen.bottom - screen.top - 1).max(0));
        let gx = f64::from(screen.left) + (f64::from(x.clamp(0, 65535)) / 65535.0) * span_x;
        let gy = f64::from(screen.top) + (f64::from(y.clamp(0, 65535)) / 65535.0) * span_y;
        let next = self.clamp_to_display((gx.round(), gy.round()));
        let (kind, button, click_state) = self.active_drag();
        let event = PostedEvent::MouseMove {
            kind,
            button,
            position: next,
            delta: (0, 0),
            click_state,
            flags: self.modifiers.flags(),
        };
        self.sink.post(&event)?;
        self.cursor = Some(next);
        self.last_move_at = Some((self.now)());
        Ok(())
    }

    fn deliver_button(&mut self, button: u8, down: bool) -> Result<()> {
        let cg_button = moonlight_to_cg_button(button);
        let current = self.current_cursor();
        let pos = self.clamp_to_display(current);
        let (click_state, event_number) = if down {
            let now = (self.now)();
            let same_click_series = self.last_click_button == Some(button)
                && self.last_click_at.is_some_and(|at| {
                    now.saturating_duration_since(at) <= self.double_click_interval
                })
                && self.last_click_pos.is_some_and(|(lx, ly)| {
                    (pos.0 - lx).abs() <= DOUBLE_CLICK_SLOP
                        && (pos.1 - ly).abs() <= DOUBLE_CLICK_SLOP
                });
            let count = if same_click_series {
                self.click_count.saturating_add(1)
            } else {
                1
            };
            let number = self.next_event_number;
            self.next_event_number = self.next_event_number.saturating_add(1);
            self.last_click_button = Some(button);
            self.last_click_at = Some(now);
            self.last_click_pos = Some(pos);
            self.click_count = count;
            (count, number)
        } else {
            let held = self
                .held_buttons
                .get(&button)
                .copied()
                .unwrap_or(HeldButton {
                    click_state: 1,
                    event_number: 0,
                });
            (held.click_state, held.event_number)
        };
        let event = PostedEvent::MouseButton {
            button: cg_button,
            down,
            position: pos,
            click_state,
            event_number,
            flags: self.modifiers.flags(),
        };
        self.sink.post(&event)?;
        if down {
            self.held_buttons.insert(
                button,
                HeldButton {
                    click_state,
                    event_number,
                },
            );
        } else {
            self.held_buttons.remove(&button);
        }
        Ok(())
    }

    fn deliver_scroll(&mut self, amount: i32, horizontal: bool) -> Result<()> {
        if amount == 0 {
            return Ok(());
        }
        let (continuous, delta) = if self.high_res_scroll {
            let axis = usize::from(horizontal);
            let scaled =
                self.scroll_remainder[axis].saturating_add(amount.saturating_mul(PIXELS_PER_NOTCH));
            let pixels = scaled / 120;
            self.scroll_remainder[axis] = scaled - pixels * 120;
            if pixels == 0 {
                return Ok(());
            }
            (true, pixels)
        } else {
            let lines = (amount / 120).saturating_mul(LINES_PER_NOTCH);
            if lines == 0 {
                return Ok(());
            }
            (false, lines)
        };
        // Moonlight horizontal scroll follows Windows (`+` = right). CoreGraphics axis 2 uses
        // `+` = left and `-` = right, so horizontal deltas flip sign.
        let (vertical, horizontal_delta) = if horizontal {
            (0, delta.saturating_neg())
        } else {
            (delta, 0)
        };
        self.sink.post(&PostedEvent::Scroll {
            continuous,
            vertical,
            horizontal: horizontal_delta,
            flags: self.modifiers.flags(),
        })
    }

    fn deliver_key(
        &mut self,
        code: butterpollo_session::input_dispatch::Key,
        extended: bool,
        down: bool,
    ) -> Result<()> {
        let keycode = mac_keycode(code, extended).with_context(|| {
            format!("client key ({code:?}, extended={extended}) has no macOS mapping")
        })?;
        if let Some(modifier) = ModifierKey::from_keycode(keycode) {
            let mut next = self.modifiers;
            let flags = next.apply(modifier, down);
            self.sink
                .post(&PostedEvent::FlagsChanged { keycode, flags })?;
            self.modifiers = next;
            return Ok(());
        }
        let autorepeat = down && self.held_keys.contains(&keycode);
        let flags = self.modifiers.flags() | key_extra_flags(keycode);
        self.sink.post(&PostedEvent::Key {
            keycode,
            down,
            autorepeat,
            flags,
        })?;
        if down {
            self.held_keys.insert(keycode);
        } else {
            self.held_keys.remove(&keycode);
        }
        Ok(())
    }

    fn deliver_unicode(&mut self, unit: u16, down: bool) -> Result<()> {
        let slot = if down {
            &mut self.surrogate_down
        } else {
            &mut self.surrogate_up
        };
        if (0xD800..=0xDBFF).contains(&unit) {
            *slot = Some(unit);
            return Ok(());
        }
        let event = if (0xDC00..=0xDFFF).contains(&unit) {
            if let Some(high) = slot.take() {
                PostedEvent::Unicode {
                    units: [high, unit],
                    len: 2,
                    down,
                }
            } else {
                // Ignore a lone low surrogate with no preceding high surrogate.
                return Ok(());
            }
        } else {
            *slot = None;
            PostedEvent::Unicode {
                units: [unit, 0],
                len: 1,
                down,
            }
        };
        self.sink.post(&event)
    }
}

/// Converts Moonlight mouse button numbering (`1` left, `2` middle, `3` right, `4` back,
/// `5` forward) to CoreGraphics button indices (`0` left, `1` right, `2` middle, `3` back, `4` forward).
pub(crate) fn moonlight_to_cg_button(button: u8) -> u32 {
    match button {
        1 => 0,
        2 => 2,
        3 => 1,
        4 => 3,
        5 => 4,
        other => u32::from(other),
    }
}
