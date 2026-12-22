//! Keeps a very short controller press long enough for a game to see it.
//!
//! A game asks for the controller's state once a frame. When the network loses a press for longer
//! than the player holds the button, press and release reach the host together, and a state that
//! lasts no time is never seen. Here such a release waits until the press has lasted a frame, and
//! a second press until the release before it has. Sticks and a trigger's way between its ends
//! don't wait, and nothing that comes a millisecond or more after the last change is touched.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use rubylight_protocol::input_repeat::trigger_pulled;

use crate::input::Input;

/// A button that changes back within this came with the change before it, out of one datagram or
/// one burst after a gap. Controllers report every millisecond at most, so on a good connection
/// nothing is ever this quick.
const TOGETHER: Duration = Duration::from_millis(1);
/// How long a button stays as it is then: a frame at 60 fps.
pub const TAP_HOLD: Duration = Duration::from_millis(17);
/// States that may wait for one controller. A burst of more goes faster.
const MAX_WAITING: usize = 6;
const CONTROLLERS: usize = 16;

/// One controller's state, as [`Input::Controller`] without its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct State {
    /// Every controller the client has, as of the newest event: a waiting state must not go out
    /// with an old list, or the host unplugs the controllers that came since.
    active: u16,
    buttons: u32,
    triggers: [u8; 2],
    /// Which triggers count as pressed ([`trigger_pulled`]).
    pulled: [bool; 2],
    sticks: [i16; 4],
}

impl State {
    fn event(self, id: u16) -> Input {
        Input::Controller {
            id,
            active: self.active,
            buttons: self.buttons,
            left_trigger: self.triggers[0],
            right_trigger: self.triggers[1],
            sticks: self.sticks,
        }
    }

    /// What is pressed: the buttons, and the triggers above them.
    fn pressed(&self) -> u64 {
        u64::from(self.buttons)
            | (u64::from(self.pulled[0]) << 32)
            | (u64::from(self.pulled[1]) << 33)
    }

    /// The same is pressed, so only the newest sticks and triggers matter.
    fn same_buttons(&self, other: &Self) -> bool {
        self.pressed() == other.pressed()
    }

    /// Takes over what need not wait: the sticks, and a trigger that is pulled in both or in
    /// neither.
    fn follow(&mut self, newest: &Self) {
        self.sticks = newest.sticks;
        for side in 0..2 {
            if self.pulled[side] == newest.pulled[side] {
                self.triggers[side] = newest.triggers[side];
            }
        }
    }
}

#[derive(Default)]
struct Pad {
    /// What the game has.
    shown: Option<State>,
    /// The buttons that changed last, with those just before them, and when.
    changed: Option<(u64, Instant)>,
    /// States that wait, oldest first, and when the first may go.
    waiting: VecDeque<State>,
    due: Option<Instant>,
}

impl Pad {
    /// What the client sent last.
    fn newest(&self) -> Option<&State> {
        self.waiting.back().or(self.shown.as_ref())
    }

    /// Every state that can still go out.
    fn states(&mut self) -> impl Iterator<Item = &mut State> {
        self.shown.iter_mut().chain(&mut self.waiting)
    }

    fn show(&mut self, state: State, now: Instant) {
        let before = self.shown.map_or(0, |shown| shown.pressed());
        let changed = state.pressed() ^ before;
        if changed != 0 {
            // Several buttons can come in one burst, and all of them count.
            let recent = self
                .changed
                .filter(|(_, at)| now.saturating_duration_since(*at) < TOGETHER)
                .map_or(0, |(buttons, _)| buttons);
            self.changed = Some((changed | recent, now));
        }
        self.shown = Some(state);
    }

    /// Whether `state` changes a button back that just changed.
    fn is_too_soon(&self, state: &State, now: Instant) -> bool {
        let shown = self.shown.map_or(0, |shown| shown.pressed());
        self.changed.is_some_and(|(buttons, at)| {
            (state.pressed() ^ shown) & buttons != 0 && now.saturating_duration_since(at) < TOGETHER
        })
    }
}

/// The controllers of one client.
#[derive(Default)]
pub struct PadTaps {
    pads: [Pad; CONTROLLERS],
}

impl PadTaps {
    /// Passes `event` on to `out`, now or from [`Self::due`] later.
    pub fn push(&mut self, event: Input, now: Instant, mut out: impl FnMut(Input)) {
        let (id, mut state) = match event {
            Input::Controller {
                id,
                active,
                buttons,
                left_trigger,
                right_trigger,
                sticks,
            } if usize::from(id) < CONTROLLERS => (
                id,
                State {
                    active,
                    buttons,
                    triggers: [left_trigger, right_trigger],
                    pulled: [false; 2],
                    sticks,
                },
            ),
            Input::Arrival { id, .. } if usize::from(id) < CONTROLLERS => {
                // Another controller: the old one's states come first, then nothing of it stays.
                let pad = std::mem::take(&mut self.pads[usize::from(id)]);
                for state in pad.waiting {
                    out(state.event(u16::from(id)));
                }
                for state in self.pads.iter_mut().flat_map(Pad::states) {
                    state.active |= 1 << id;
                }
                return out(event);
            }
            _ => return out(event),
        };
        for other in self.pads.iter_mut().flat_map(Pad::states) {
            other.active = state.active;
        }
        let pad = &mut self.pads[usize::from(id)];
        let before = pad.newest().map_or([false; 2], |newest| newest.pulled);
        state.pulled =
            std::array::from_fn(|side| trigger_pulled(state.triggers[side], before[side]));
        if state.active & (1 << id) == 0 {
            // It leaves: nothing of it waits, and the next one's presses are not measured by it.
            *pad = Pad {
                shown: Some(state),
                ..Pad::default()
            };
            return out(state.event(id));
        }
        if pad.waiting.is_empty() {
            if !pad.is_too_soon(&state, now) {
                pad.show(state, now);
                return out(state.event(id));
            }
            pad.due = pad.changed.map(|(_, at)| at + TAP_HOLD);
        }
        match pad.waiting.back_mut() {
            Some(last) if last.same_buttons(&state) => *last = state,
            _ => pad.waiting.push_back(state),
        }
        if pad.waiting.len() > MAX_WAITING
            && let Some(first) = pad.waiting.pop_front()
        {
            pad.show(first, now);
            pad.due = Some(now + TAP_HOLD);
        }
        if let Some(shown) = &mut pad.shown {
            shown.follow(&state);
            out(shown.event(id));
        }
    }

    /// Passes on what has waited long enough.
    pub fn due(&mut self, now: Instant, mut out: impl FnMut(Input)) {
        for (id, pad) in self.pads.iter_mut().enumerate() {
            if pad.due.is_none_or(|due| now < due) {
                continue;
            }
            let newest = pad.waiting.back().copied();
            let (Some(mut state), Some(newest)) = (pad.waiting.pop_front(), newest) else {
                pad.due = None;
                continue;
            };
            state.follow(&newest);
            pad.show(state, now);
            pad.due = (!pad.waiting.is_empty()).then(|| now + TAP_HOLD);
            out(state.event(id as u16));
        }
    }

    /// When to call [`Self::due`].
    pub fn next_due(&self) -> Option<Instant> {
        self.pads.iter().filter_map(|pad| pad.due).min()
    }

    /// Forgets everything, after all controllers were released.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(buttons: u32, trigger: u8, x: i16) -> Input {
        Input::Controller {
            id: 0,
            active: 1,
            buttons,
            left_trigger: 0,
            right_trigger: trigger,
            sticks: [x, 0, 0, 0],
        }
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// What comes out of `push` at `at`.
    fn push(taps: &mut PadTaps, at: Instant, event: Input) -> Vec<Input> {
        let mut out = Vec::new();
        taps.push(event, at, |event| out.push(event));
        out
    }

    fn due(taps: &mut PadTaps, at: Instant) -> Vec<Input> {
        let mut out = Vec::new();
        taps.due(at, |event| out.push(event));
        out
    }

    #[test]
    fn on_a_good_connection_nothing_waits() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        for (at, event) in [
            (0, pad(1, 0, 0)),
            (1, pad(1, 0, 500)),
            (2, pad(0, 0, 500)),
            (3, pad(1, 0, 500)),
            (4, pad(3, 0, 500)),
            (5, pad(0, 0, 0)),
        ] {
            assert_eq!(push(&mut taps, t0 + ms(at), event.clone()), [event]);
            assert_eq!(taps.next_due(), None);
        }
    }

    #[test]
    fn a_press_and_release_together_last_a_frame_and_the_stick_moves_on() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        assert_eq!(push(&mut taps, t0, pad(1, 0, 10)), [pad(1, 0, 10)]);
        assert_eq!(push(&mut taps, t0, pad(0, 0, 10)), [pad(1, 0, 10)]);
        assert_eq!(push(&mut taps, t0 + ms(4), pad(0, 0, 90)), [pad(1, 0, 90)]);
        assert_eq!(taps.next_due(), Some(t0 + TAP_HOLD));
        assert_eq!(due(&mut taps, t0 + ms(16)), []);
        assert_eq!(due(&mut taps, t0 + TAP_HOLD), [pad(0, 0, 90)]);
        assert_eq!(taps.next_due(), None);
        assert_eq!(push(&mut taps, t0 + ms(20), pad(0, 0, 0)), [pad(0, 0, 0)]);
    }

    #[test]
    fn a_trigger_is_a_button_too_and_two_taps_stay_two() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        push(&mut taps, t0, pad(0, 255, 0));
        push(&mut taps, t0, pad(0, 0, 0));
        push(&mut taps, t0, pad(0, 255, 0));
        push(&mut taps, t0, pad(0, 0, 0));
        let mut at = t0;
        for trigger in [0, 255, 0] {
            at += TAP_HOLD;
            assert_eq!(taps.next_due(), Some(at));
            assert_eq!(due(&mut taps, at), [pad(0, trigger, 0)]);
        }
        assert_eq!(taps.next_due(), None);
    }

    /// A throttle held near half pull jitters by a step or two, and other buttons must not wait
    /// for it, however fast the reports come.
    #[test]
    fn a_trigger_held_halfway_delays_no_button() {
        for spacing in [0, 1250, 4000] {
            let (mut taps, t0) = (PadTaps::default(), Instant::now());
            let mut at = t0;
            for n in 0..400_u32 {
                at += Duration::from_micros(spacing);
                // Held for a while, then swept slowly up and down, always one step unsteady.
                let sweep = if n < 200 {
                    128
                } else {
                    98 + n.abs_diff(300) as u8 % 61
                };
                let trigger = sweep - (n % 2) as u8;
                let button = u32::from(n % 10 >= 5);
                let event = pad(button, trigger, 0);
                if spacing == 0 {
                    // One burst: the button does wait there, the trigger never.
                    let out = push(&mut taps, at, pad(1, trigger, 0));
                    assert_eq!(out, [pad(1, trigger, 0)], "report {n}");
                } else {
                    assert_eq!(push(&mut taps, at, event.clone()), [event], "report {n}");
                }
                assert_eq!(taps.next_due(), None);
            }
        }
    }

    #[test]
    fn a_triggers_way_goes_on_while_a_tap_is_shown() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        push(&mut taps, t0, pad(1, 40, 0));
        assert_eq!(push(&mut taps, t0, pad(0, 40, 0)), [pad(1, 40, 0)]);
        assert_eq!(push(&mut taps, t0 + ms(4), pad(0, 60, 0)), [pad(1, 60, 0)]);
        // The pull itself keeps its place behind the release.
        assert_eq!(push(&mut taps, t0 + ms(8), pad(0, 200, 0)), [pad(1, 60, 0)]);
        assert_eq!(due(&mut taps, t0 + TAP_HOLD), [pad(0, 60, 0)]);
        assert_eq!(due(&mut taps, t0 + TAP_HOLD * 2), [pad(0, 200, 0)]);
        assert_eq!(taps.next_due(), None);
    }

    #[test]
    fn a_second_press_does_not_swallow_the_release_before_it() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        push(&mut taps, t0, pad(1, 0, 0));
        // Held for long. Then the release and the next press come together.
        let t1 = t0 + ms(300);
        assert_eq!(push(&mut taps, t1, pad(0, 0, 0)), [pad(0, 0, 0)]);
        assert_eq!(push(&mut taps, t1, pad(1, 0, 0)), [pad(0, 0, 0)]);
        // Another button is no reason to wait, but keeps its place behind it.
        assert_eq!(push(&mut taps, t1, pad(3, 0, 0)), [pad(0, 0, 0)]);
        assert_eq!(due(&mut taps, t1 + TAP_HOLD), [pad(1, 0, 0)]);
        assert_eq!(due(&mut taps, t1 + TAP_HOLD * 2), [pad(3, 0, 0)]);
        assert_eq!(taps.next_due(), None);
    }

    #[test]
    fn two_buttons_rolled_in_one_burst_are_both_seen() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        push(&mut taps, t0, pad(1, 0, 0));
        push(&mut taps, t0, pad(3, 0, 0));
        assert_eq!(push(&mut taps, t0, pad(2, 0, 0)), [pad(3, 0, 0)]);
        push(&mut taps, t0, pad(0, 0, 0));
        assert_eq!(due(&mut taps, t0 + TAP_HOLD), [pad(2, 0, 0)]);
        assert_eq!(due(&mut taps, t0 + TAP_HOLD * 2), [pad(0, 0, 0)]);
        assert_eq!(taps.next_due(), None);
    }

    #[test]
    fn a_long_burst_keeps_its_order_and_ends_released() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        let mut buttons = Vec::new();
        let mut note = |event: Input| {
            let Input::Controller { buttons: now, .. } = event else {
                panic!("{event:?}");
            };
            if buttons.last() != Some(&now) {
                buttons.push(now);
            }
        };
        for n in 0..20 {
            taps.push(pad(1 - n % 2, 0, 0), t0, &mut note);
            // As the couch menu and the injector see it: a pushed-out state is shown as well.
        }
        let mut at = t0;
        while let Some(next) = taps.next_due() {
            assert!(next > at || at == t0);
            at = next;
            taps.due(at, &mut note);
        }
        assert_eq!(buttons.len(), 20);
        assert_eq!(buttons.last(), Some(&0));
        assert!(at <= t0 + TAP_HOLD * (MAX_WAITING as u32 + 1));
    }

    /// The host unplugs every controller a state doesn't list.
    #[test]
    fn a_waiting_release_lists_the_controllers_of_now() {
        let of = |id: u16, active: u16, buttons: u32| Input::Controller {
            id,
            active,
            buttons,
            left_trigger: 0,
            right_trigger: 0,
            sticks: [0; 4],
        };
        let arrival = Input::Arrival {
            id: 1,
            kind: 1,
            capabilities: 0,
            buttons: 0,
        };
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        push(&mut taps, t0, of(0, 0b01, 1));
        assert_eq!(push(&mut taps, t0, of(0, 0b01, 0)), [of(0, 0b01, 1)]);
        // The second controller has arrived and sent nothing yet.
        assert_eq!(push(&mut taps, t0, arrival.clone()), [arrival]);
        assert_eq!(due(&mut taps, t0 + TAP_HOLD), [of(0, 0b11, 0)]);

        let t1 = t0 + ms(100);
        push(&mut taps, t1, of(0, 0b11, 1));
        push(&mut taps, t1, of(0, 0b11, 0));
        // A third one comes, and the second one leaves.
        push(&mut taps, t1, of(2, 0b111, 0));
        push(&mut taps, t1, of(1, 0b101, 0));
        assert_eq!(due(&mut taps, t1 + TAP_HOLD), [of(0, 0b101, 0)]);
    }

    #[test]
    fn a_controller_that_leaves_or_arrives_ends_the_wait() {
        let (mut taps, t0) = (PadTaps::default(), Instant::now());
        push(&mut taps, t0, pad(1, 0, 0));
        push(&mut taps, t0, pad(0, 0, 0));
        let gone = Input::Controller {
            id: 0,
            active: 0,
            buttons: 0,
            left_trigger: 0,
            right_trigger: 0,
            sticks: [0; 4],
        };
        assert_eq!(push(&mut taps, t0, gone.clone()), [gone]);
        assert_eq!(taps.next_due(), None);
        push(&mut taps, t0, pad(1, 0, 0));
        push(&mut taps, t0, pad(0, 0, 0));
        let arrival = Input::Arrival {
            id: 0,
            kind: 1,
            capabilities: 0,
            buttons: 0,
        };
        assert_eq!(
            push(&mut taps, t0, arrival.clone()),
            [pad(0, 0, 0), arrival]
        );
        assert_eq!(taps.next_due(), None);
        // Keys and the mouse have nothing to do with it.
        let click = Input::MouseButton {
            button: 1,
            down: true,
        };
        assert_eq!(push(&mut taps, t0, click.clone()), [click]);
    }
}
