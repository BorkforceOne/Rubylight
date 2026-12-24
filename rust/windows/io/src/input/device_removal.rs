//! Removes the virtual mouse, touchpad and keyboard once nobody uses them, one after the other
//! and each with a line on the disk first: if the PC goes down with one (#362), the log says so.
//! When and in which order: [`butterpollo_input_policy::virtual_devices_end`].

use super::vhf_input::{VHF_KEYBOARD, VHF_MOUSE, VHF_TOUCHPAD};
use butterpollo_input_policy::virtual_devices_end::{Connected, Next, VirtualDevice, next};
use butterpollo_session::logfile::on_disk;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct State {
    /// The thread that removes them runs.
    running: bool,
    removed: Option<Instant>,
    host_ends: bool,
}
static STATE: Mutex<State> = Mutex::new(State {
    running: false,
    removed: None,
    host_ends: false,
});
static CHANGED: Condvar = Condvar::new();

fn connected(state: &State) -> Connected {
    Connected {
        idle_since: VirtualDevice::ORDER.map(|device| match device {
            VirtualDevice::Mouse => VHF_MOUSE.idle_since(state.host_ends),
            VirtualDevice::Touchpad => VHF_TOUCHPAD.idle_since(state.host_ends),
            VirtualDevice::Keyboard => VHF_KEYBOARD.idle_since(state.host_ends),
        }),
        removed: state.removed,
        host_ends: state.host_ends,
    }
}

/// The last user of a device has left. Never called with a device's lock held.
pub(super) fn device_left() {
    if cfg!(test) {
        return;
    }
    let mut state = STATE.lock().unwrap();
    start(&mut state);
    CHANGED.notify_all();
}

fn start(state: &mut MutexGuard<'_, State>) {
    if state.running {
        return;
    }
    match std::thread::Builder::new()
        .name("virtual input removal".into())
        .spawn(run)
    {
        Ok(_) => state.running = true,
        Err(error) => {
            tracing::warn!(%error, "the virtual mouse and keyboard stay connected until the next stream has ended")
        }
    }
}

fn run() {
    let mut state = STATE.lock().unwrap();
    loop {
        match next(Instant::now(), &connected(&state)) {
            Next::Remove(device) => {
                let host_ends = state.host_ends;
                drop(state);
                on_disk(&format!("removing the {}", device.name()));
                let removed = match device {
                    VirtualDevice::Mouse => VHF_MOUSE.remove(host_ends),
                    VirtualDevice::Touchpad => VHF_TOUCHPAD.remove(host_ends),
                    VirtualDevice::Keyboard => VHF_KEYBOARD.remove(host_ends),
                };
                state = STATE.lock().unwrap();
                if removed {
                    state.removed = Some(Instant::now());
                }
            }
            Next::Survived => {
                state.removed = None;
                tracing::info!("this PC still runs after its virtual input devices were removed");
            }
            Next::Wait(time) => state = CHANGED.wait_timeout(state, time).unwrap().0,
            Next::Done => {
                state.running = false;
                CHANGED.notify_all();
                return;
            }
        }
    }
}

/// The host ends: removes what is still connected, used or not, instead of letting it all go at
/// once with the process. Waits at most `wait`.
pub fn remove_virtual_devices_at_host_end(wait: Duration) {
    let deadline = Instant::now() + wait;
    let mut state = STATE.lock().unwrap();
    state.host_ends = true;
    if connected(&state).idle_since.iter().any(Option::is_some) {
        start(&mut state);
    }
    CHANGED.notify_all();
    while state.running {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            tracing::warn!("the virtual input devices were not removed in the host's last seconds");
            return;
        }
        state = CHANGED.wait_timeout(state, left).unwrap().0;
    }
}
