//! Windows' four XInput players, and the pad a further Xbox controller gets instead.
//!
//! The gamepad driver plugs in sixteen pads, but XInput hands out four player numbers per PC. A
//! fifth Xbox pad is there and stays invisible to every game that reads XInput. A DualShock 4 has
//! no part in XInput and reaches the many games that also read PlayStation controllers.
use crate::input_policy::{VHF_DS4, VHF_XBOX_ONE, VHF_XBOX_SERIES, XINPUT_X360};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicU32, Ordering},
};

/// How many Xbox controllers XInput shows (`XUSER_MAX_COUNT`).
pub const XINPUT_PLAYERS: u32 = 4;

/// Why a pad that only XInput games see is refused past the fourth.
pub const XINPUT_FULL: &str = "XInput games see four controllers at most, and four are connected";

/// The host's virtual Xbox pads that hold an XInput player, across all of its streams. Pads
/// plugged into the PC itself are not counted: the first four virtual ones stay what they are.
pub struct XinputPlayers(AtomicU32);

/// One Xbox pad's place, given back when dropped.
pub struct XinputPlayer(&'static XinputPlayers);

impl XinputPlayers {
    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }
    /// A place while one of the four is free.
    pub fn take_free(&'static self) -> Option<XinputPlayer> {
        self.0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |taken| {
                (taken < XINPUT_PLAYERS).then_some(taken + 1)
            })
            .is_ok()
            .then(|| XinputPlayer(self))
    }
    /// A place for a pad that stays an Xbox pad whatever the count.
    pub fn take(&'static self) -> XinputPlayer {
        self.0.fetch_add(1, Ordering::AcqRel);
        XinputPlayer(self)
    }
}

impl Default for XinputPlayers {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for XinputPlayer {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Whether `profile` is one of the gamepad driver's Xbox pads. ViGEmBus's Xbox 360 pad is left
/// out: it is chosen for a tool that needs exactly that device, so nothing stands in for it.
pub fn is_xbox(profile: u16) -> bool {
    matches!(profile, VHF_XBOX_ONE | VHF_XBOX_SERIES)
}

/// Whether `profile` holds an XInput player: the pad that works without focus does too, but
/// nothing stands in for it, since every other pad would stop with the focus (#224).
pub fn takes_player(profile: u16) -> bool {
    is_xbox(profile) || profile == XINPUT_X360
}

/// What plays in place of a further Xbox pad, when the driver (`available`) has it.
pub fn stand_in(available: u32) -> Option<u16> {
    (available & (1 << (VHF_DS4 - 1)) != 0).then_some(VHF_DS4)
}

/// What the stream says while `controllers` (numbered from 0, as on the wire) play on a stand-in.
pub fn stand_in_text(controllers: &BTreeSet<u16>) -> Option<String> {
    let numbers: Vec<String> = controllers.iter().map(|id| (id + 1).to_string()).collect();
    let (last, rest) = numbers.split_last()?;
    let who = if rest.is_empty() {
        format!("Controller {last} plays as a DualShock 4")
    } else {
        format!(
            "Controllers {} and {last} play as DualShock 4s",
            rest.join(", ")
        )
    };
    Some(format!(
        "{who}: Windows shows games at most four Xbox controllers, and the streams already have four. Many games also read a DualShock 4; one that only knows Xbox controllers won't see it. To keep Xbox controllers anyway, choose Xbox Series as the Virtual controller type of this device or game."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input_policy::{VHF_DUALSENSE, VHF_SWITCH, VIGEM_X360};

    fn players() -> &'static XinputPlayers {
        Box::leak(Box::new(XinputPlayers::new()))
    }

    #[test]
    fn four_places_and_a_freed_one_goes_to_the_next_pad() {
        let players = players();
        let mut held: Vec<_> = (0..4).map(|_| players.take_free().unwrap()).collect();
        assert!(players.take_free().is_none());
        held.pop();
        assert!(players.take_free().is_some(), "free again, and given back");
        held.push(players.take_free().unwrap());
        assert!(players.take_free().is_none());
    }

    #[test]
    fn a_pad_that_stays_xbox_counts_even_past_four() {
        let players = players();
        let held: Vec<_> = (0..5).map(|_| players.take()).collect();
        assert!(players.take_free().is_none());
        drop(held);
        assert_eq!(
            (0..9)
                .map_while(|_| players.take_free().map(std::mem::forget))
                .count(),
            4
        );
    }

    #[test]
    fn racing_streams_never_share_the_last_place() {
        let players = players();
        let got: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..16)
                .map(|_| scope.spawn(|| players.take_free()))
                .collect();
            threads
                .into_iter()
                .filter_map(|t| t.join().unwrap())
                .collect()
        });
        assert_eq!(got.len(), 4);
    }

    #[test]
    fn only_the_drivers_xbox_pads_have_a_stand_in() {
        assert!(is_xbox(VHF_XBOX_ONE) && is_xbox(VHF_XBOX_SERIES));
        for other in [VHF_DS4, VHF_DUALSENSE, VHF_SWITCH, VIGEM_X360] {
            assert!(!is_xbox(other) && !takes_player(other), "{other}");
        }
        assert!(takes_player(VHF_XBOX_SERIES) && takes_player(XINPUT_X360));
        assert!(!is_xbox(XINPUT_X360), "it is never replaced");
        assert_eq!(stand_in(!0), Some(VHF_DS4));
        assert_eq!(stand_in(1 << (VHF_XBOX_SERIES - 1)), None);
    }

    #[test]
    fn the_text_counts_controllers_from_one() {
        assert_eq!(stand_in_text(&BTreeSet::new()), None);
        let one = stand_in_text(&BTreeSet::from([4])).unwrap();
        assert!(
            one.starts_with("Controller 5 plays as a DualShock 4: "),
            "{one}"
        );
        let three = stand_in_text(&BTreeSet::from([4, 5, 7])).unwrap();
        assert!(
            three.starts_with("Controllers 5, 6 and 8 play as DualShock 4s: "),
            "{three}"
        );
    }
}
