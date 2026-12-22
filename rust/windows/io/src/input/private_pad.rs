//! One Xbox 360 pad for one Windows session: the controller of a background
//! game. Rubylight's own driver keeps every other session's programs from
//! opening it, so a pad of any other driver can't take its place.

use super::{gamepad_backend, xinput_pad};
use butterpollo_session::workstation::game::{
    controllers::Owner,
    pad::{Maker, PrivatePad, Rumble, State},
    refusal::Refusal,
};
use rubylight_vgamepad_proto::xinput::{
    host::{IOCTL_PAD_INFO, PadIdentity},
    wire::INTERFACE_GUID,
};
use std::time::{Duration, Instant};
use windows::{
    Win32::Foundation::{ERROR_ACCESS_DENIED, GENERIC_READ},
    core::{GUID, HRESULT},
};

/// The class of device every XInput library looks for.
pub(crate) const XUSB: GUID = GUID::from_u128(INTERFACE_GUID);
/// How the paths of our own pads begin: the enumerator `xinput_pad` creates
/// its software devices under.
const OURS: &str = r"\\?\swd#rubylightxinput#";
/// Each game has the one pad of its own client.
const SLOT: u32 = 0;
/// Longer than `xinput_pad` lets a device take to start, so its reason comes first.
const STARTS_WITHIN: Duration = Duration::from_secs(12);

/// Makes the pads of background games with the installed gamepad driver.
pub struct PrivatePads;

impl Maker for PrivatePads {
    fn available(&self) -> Result<(), Refusal> {
        gamepad_backend::xinput_driver().map_err(|error| {
            tracing::info!(
                error = format!("{error:#}"),
                "no controller for background games"
            );
            Refusal::NoPrivatePad
        })
    }

    fn plug(&mut self, session: u32) -> Result<Box<dyn PrivatePad>, Refusal> {
        self.available()?;
        let client = xinput_pad::Client::open(Some(session));
        Ok(Box::new(Pad::start(client, STARTS_WITHIN)?))
    }
}

struct Pad(xinput_pad::Client);

impl Pad {
    fn start(mut client: xinput_pad::Client, within: Duration) -> Result<Self, Refusal> {
        let refused = |error: anyhow::Error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "the background game's controller did not start"
            );
            Refusal::Controllers
        };
        client.plug(SLOT).map_err(refused)?;
        let until = Instant::now() + within;
        loop {
            // Asking for the motors also takes in a start that has ended.
            client.feedback(SLOT).map_err(refused)?;
            if client.started(SLOT) {
                return Ok(Self(client));
            }
            if Instant::now() >= until {
                return Err(refused(anyhow::anyhow!("it took too long")));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl PrivatePad for Pad {
    fn set(&mut self, state: State) -> bool {
        let State {
            buttons,
            triggers: [left, right],
            sticks,
        } = state;
        self.0
            .submit(SLOT, buttons.into(), left, right, &sticks)
            .is_ok()
    }

    fn rumble(&mut self) -> Option<Rumble> {
        let (_, report) = self.0.feedback(SLOT).ok()??;
        let motor = |at: usize| Some(u16::from_le_bytes(report.get(at..at + 2)?.try_into().ok()?));
        Some(Rumble {
            low: motor(0)?,
            high: motor(2)?,
        })
    }
}

/// Whose pad the XInput device behind `path` is, asked from the calling
/// session. Only our own devices are opened. Everybody else's is foreign
/// without a question. `None` when a device of ours gave no clear answer.
pub(crate) fn owner(path: &[u16]) -> Option<Owner> {
    if !ours(path) {
        return Some(Owner::Foreign);
    }
    let handle = match xinput_pad::open(path, GENERIC_READ.0) {
        Ok(handle) => handle,
        Err(error) if error.code() == HRESULT::from_win32(ERROR_ACCESS_DENIED.0) => {
            return Some(Owner::Hidden);
        }
        Err(_) => return None,
    };
    let mut reply = [0; PadIdentity::LEN];
    let len = xinput_pad::control(&handle, IOCTL_PAD_INFO, &[], &mut reply).ok()?;
    answered(&reply[..len])
}

fn ours(path: &[u16]) -> bool {
    // Windows doesn't promise the case of a path.
    path.last() == Some(&0) && {
        let start = String::from_utf16_lossy(&path[..OURS.len().min(path.len())]);
        start.eq_ignore_ascii_case(OURS)
    }
}

fn answered(reply: &[u8]) -> Option<Owner> {
    Some(match PadIdentity::from_bytes(reply)?.session {
        Some(session) => Owner::Session(session),
        // One of a stream of the PC's own session, for every program.
        None => Owner::Foreign,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::xinput_pad::tests::{SOON, players_alone, recorded};
    use std::sync::{Arc, Mutex};

    fn path(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    #[test]
    fn a_game_gets_a_pad_that_was_asked_for_its_session_and_runs() {
        let _alone = players_alone();
        let (sent, asked) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let client = recorded(Some(7), sent.clone(), asked.clone());
        let mut pad = Pad::start(client, SOON).ok().unwrap();
        assert_eq!(*asked.lock().unwrap(), [Some(7)]);
        assert!(pad.set(State {
            buttons: 0x1000,
            triggers: [1, 2],
            sticks: [3, -4, 5, -6],
        }));
        let state = sent.lock().unwrap().last().unwrap().state;
        assert_eq!(state.buttons, 0x1000);
        assert_eq!((state.left_trigger, state.right_trigger), (1, 2));
        assert_eq!((state.left_x, state.left_y), (3, -4));
        assert_eq!((state.right_x, state.right_y), (5, -6));
        assert_eq!(pad.rumble(), None, "the motors never ran");
    }

    #[test]
    fn a_pad_that_does_not_start_in_time_is_refused() {
        let _alone = players_alone();
        let stuck = xinput_pad::tests::client(|_, cancelled| {
            while !cancelled.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            anyhow::bail!("cancelled")
        });
        let refused = Pad::start(stuck, Duration::from_millis(20)).err();
        assert_eq!(refused, Some(Refusal::Controllers));
        let broken = xinput_pad::tests::client(|_, _| anyhow::bail!("Code 52"));
        assert_eq!(
            Pad::start(broken, SOON).err(),
            Some(Refusal::Controllers),
            "a start that failed is no pad"
        );
    }

    #[test]
    fn only_our_own_devices_are_asked_whose_they_are() {
        for foreign in [
            r"\\?\usb#vid_045e&pid_028e#1#{ec87f1e3-c13b-4100-b5f7-8b84d54260cb}",
            r"\\?\swd#rubylightxinpu",
            r"\\?\root#system#0001#rubylightxinput#",
            "",
        ] {
            assert!(!ours(&path(foreign)), "{foreign}");
            assert_eq!(owner(&path(foreign)), Some(Owner::Foreign), "{foreign}");
        }
        let own = r"\\?\SWD#RubylightXInput#Pad0#{ec87f1e3-c13b-4100-b5f7-8b84d54260cb}";
        assert!(ours(&path(own)));
        assert!(!ours(&path(own)[..60]), "not terminated");
    }

    #[test]
    fn a_pad_that_every_session_can_read_is_foreign() {
        let says = |session| answered(&PadIdentity { player: 1, session }.to_bytes());
        assert_eq!(says(Some(3)), Some(Owner::Session(3)));
        assert_eq!(says(None), Some(Owner::Foreign));
        assert_eq!(answered(&[]), None);
    }
}
