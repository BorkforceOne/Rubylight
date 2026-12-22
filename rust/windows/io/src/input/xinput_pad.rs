//! The Xbox 360 pad that works without focus (`gamepad = xinput_x360`, #224).
//!
//! Each pad is a software device of its own, which Rubylight's gamepad driver answers XInput
//! for. It is there as long as this file holds its two handles: the driver hides the pad when
//! the first closes, and Windows removes the device with the second, also when the host dies.

use anyhow::{Context, Result, bail};
use rubylight_vgamepad_proto::xinput::{
    HARDWARE_ID, HOST_INTERFACE_GUID, MAX_PADS, container_id,
    host::{Feedback, IOCTL_FEEDBACK, IOCTL_PLUG, IOCTL_SUBMIT, PadIdentity, Submit},
    wire::{BUTTONS, Battery, GUIDE, PadState},
};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::*,
            Enumeration::Pnp::{
                HSWDEVICE, SW_DEVICE_CREATE_INFO, SWDeviceCapabilitiesDriverRequired,
                SWDeviceCapabilitiesRemovable, SWDeviceCapabilitiesSilentInstall, SwDeviceClose,
                SwDeviceCreate,
            },
        },
        Foundation::*,
        Storage::FileSystem::*,
        System::IO::DeviceIoControl,
    },
    core::{GUID, HRESULT, PCWSTR, w},
};

const HOST_INTERFACE: GUID = GUID::from_u128(HOST_INTERFACE_GUID);
/// How long Windows may take to start a pad's device. The first one on a PC waits for the
/// driver to be installed on it; the others take a fraction of a second.
const START_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a pad that would not start isn't tried again. Every input asks for a missing pad.
const RETRY_AFTER: Duration = Duration::from_secs(30);
/// Names a player's device may have. A game that still holds a pad that is gone keeps its name
/// taken, so the next pad moves on to another.
const NAMES: u8 = 4;

/// The players that have a pad, for the whole host: XInput has four numbers for all sessions.
static PLAYERS: Mutex<[bool; MAX_PADS as usize]> = Mutex::new([false; MAX_PADS as usize]);

struct Player(u8);
impl Player {
    fn reserve() -> Result<Self> {
        let mut players = PLAYERS.lock().unwrap();
        let free = players
            .iter()
            .position(|taken| !taken)
            .context(butterpollo_input_policy::xinput_players::XINPUT_FULL)?;
        players[free] = true;
        Ok(Self(free as u8))
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        PLAYERS.lock().unwrap()[usize::from(self.0)] = false;
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn device_name(player: u8, name: u8) -> String {
    match name {
        0 => format!("Pad{player}"),
        _ => format!("Pad{player}_{name}"),
    }
}

/// What Windows says about a software device it was asked for: its instance ID, or why not.
type Created = Mutex<Option<windows::core::Result<String>>>;

struct SoftwareDevice {
    device: HSWDEVICE,
    created: Arc<Created>,
}
// SAFETY: the handle names a device, not a thread's state, and only its owner closes it.
unsafe impl Send for SoftwareDevice {}

impl SoftwareDevice {
    fn create(name: &str, player: u8) -> Result<Self> {
        let name = wide(name);
        // A list of strings ends with an empty one.
        let hardware_ids = wide(&format!("{HARDWARE_ID}\0"));
        let container = GUID::from_u128(container_id(player));
        let info = SW_DEVICE_CREATE_INFO {
            cbSize: size_of::<SW_DEVICE_CREATE_INFO>() as u32,
            pszInstanceId: PCWSTR(name.as_ptr()),
            pszzHardwareIds: PCWSTR(hardware_ids.as_ptr()),
            pContainerId: &container,
            CapabilityFlags: (SWDeviceCapabilitiesRemovable.0
                | SWDeviceCapabilitiesSilentInstall.0
                | SWDeviceCapabilitiesDriverRequired.0) as u32,
            pszDeviceDescription: w!("Rubylight Xbox 360 Controller"),
            ..Default::default()
        };
        let created = Arc::new(Created::default());
        let context = Arc::into_raw(created.clone());
        // SAFETY: every pointer in `info` outlives the call. `context` is one reference to
        // `created`, which `on_created` takes back; if Windows never calls it, the reference
        // stays, so the callback can't meet freed memory however late it comes.
        let device = unsafe {
            SwDeviceCreate(
                w!("RubylightXInput"),
                w!("HTREE\\ROOT\\0"),
                &info,
                None,
                Some(on_created),
                Some(context.cast()),
            )
        };
        match device {
            Ok(device) => Ok(Self { device, created }),
            Err(error) => {
                // SAFETY: a refused call has no callback, so the reference is still ours.
                drop(unsafe { Arc::from_raw(context) });
                Err(error).context("Windows would not create the controller's device")
            }
        }
    }

    /// The instance ID, once Windows has made the device.
    fn instance(&self, until: Instant) -> Result<String> {
        wait_until(until, || self.created.lock().unwrap().take())
            .context("Windows did not create the controller's device in time")?
            .context("Windows could not create the controller's device")
    }
}
impl Drop for SoftwareDevice {
    fn drop(&mut self) {
        // SAFETY: `SwDeviceCreate` returned this handle, and it is closed once.
        unsafe { SwDeviceClose(self.device) };
    }
}

unsafe extern "system" fn on_created(
    _device: HSWDEVICE,
    result: HRESULT,
    context: *const c_void,
    instance: PCWSTR,
) {
    // SAFETY: `context` is the reference `SoftwareDevice::create` gave away, and Windows calls
    // back once per device.
    let created = unsafe { Arc::from_raw(context.cast::<Created>()) };
    // SAFETY: on success Windows passes a terminated string that lives through the callback.
    let instance = result
        .ok()
        .and_then(|()| Ok(unsafe { instance.to_string() }?));
    *created.lock().unwrap() = Some(instance);
}

/// Asks `check` every few milliseconds until it has something or the time is up.
fn wait_until<T>(until: Instant, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    loop {
        if let Some(found) = check() {
            return Some(found);
        }
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The path of the host's interface on a device, once the driver runs on it.
fn host_interface(instance: &[u16]) -> Option<Vec<u16>> {
    let instance = PCWSTR(instance.as_ptr());
    let mut len = 0;
    // SAFETY: `instance` is terminated and `len` receives the size in characters.
    let found = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &HOST_INTERFACE,
            instance,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    // An empty list is its terminator alone.
    if found != CR_SUCCESS || !(2..=4096).contains(&len) {
        return None;
    }
    let mut paths = vec![0u16; len as usize];
    // SAFETY: as above; `paths` has the size Windows asked for.
    let found = unsafe {
        CM_Get_Device_Interface_ListW(
            &HOST_INTERFACE,
            instance,
            &mut paths,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    (found == CR_SUCCESS && paths[0] != 0 && paths.ends_with(&[0])).then_some(paths)
}

/// The number Device Manager shows for a device that doesn't run ("Code 52").
fn problem(instance: &[u16]) -> Option<u32> {
    let mut node = 0;
    let mut state = CM_DEVNODE_STATUS_FLAGS::default();
    let mut problem = CM_PROB::default();
    // SAFETY: `instance` is terminated and the three locals receive the answers.
    let known = unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            PCWSTR(instance.as_ptr()),
            CM_LOCATE_DEVNODE_NORMAL,
        ) == CR_SUCCESS
            && CM_Get_DevNode_Status(&mut state, &mut problem, node, 0) == CR_SUCCESS
    };
    (known && problem.0 != 0).then_some(problem.0)
}

/// Creates the device and opens the host's side of it.
fn start(name: &str, player: u8, until: Instant) -> Result<(OwnedHandle, SoftwareDevice)> {
    let device = SoftwareDevice::create(name, player)?;
    let instance = wide(&device.instance(until)?);
    let Some(path) = wait_until(until, || host_interface(&instance)) else {
        match problem(&instance) {
            Some(code) => bail!("Windows did not start the controller's driver (Code {code})"),
            None => bail!("the controller's driver did not start in time"),
        }
    };
    // SAFETY: `path` is terminated, and the new handle goes to its only owner.
    let handle = unsafe {
        OwnedHandle::from_raw_handle(
            CreateFileW(
                PCWSTR(path.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .context("the gamepad driver did not let the host open the controller")?
            .0,
        )
    };
    Ok((handle, device))
}

/// One request to a pad's driver, and how many bytes it answered.
fn control(
    handle: &OwnedHandle,
    code: u32,
    input: &[u8],
    output: &mut [u8],
) -> windows::core::Result<usize> {
    let mut written = 0;
    // SAFETY: both buffers live through this synchronous call, with their own lengths.
    unsafe {
        DeviceIoControl(
            HANDLE(handle.as_raw_handle()),
            code,
            (!input.is_empty()).then_some(input.as_ptr().cast()),
            input.len() as u32,
            (!output.is_empty()).then_some(output.as_mut_ptr().cast()),
            output.len() as u32,
            Some(&mut written),
            None,
        )?;
    }
    Ok(written as usize)
}

/// A pad that no longer takes requests has lost its device: the host never sends one the driver
/// refuses. The pads create it again on this error, as after a sleep.
fn gone(error: windows::core::Error) -> anyhow::Error {
    anyhow::Error::new(windows::core::Error::from(ERROR_DEVICE_REMOVED))
        .context(format!("the controller's device is gone ({error})"))
}

fn state(buttons: u32, left: u8, right: u8, sticks: &[i16; 4]) -> PadState {
    // Moonlight's lower half is XInput's own order. Its Misc button (Share) has no place on an
    // Xbox 360 pad and is Guide here, as on the ViGEmBus one.
    let misc = if buttons & 0x20_0000 != 0 { GUIDE } else { 0 };
    PadState {
        buttons: (buttons as u16 & BUTTONS) | misc,
        left_trigger: left,
        right_trigger: right,
        left_x: sticks[0],
        left_y: sticks[1],
        right_x: sticks[2],
        right_y: sticks[3],
    }
}

/// Moonlight's battery (`LI_BATTERY_STATE_*`, percent or 255) in XInput's four steps. Only a
/// controller that runs on its battery has one here: XInput can't say that it is charging.
fn battery(state: u8, percent: u8) -> Battery {
    const DISCHARGING: u8 = 2;
    if state != DISCHARGING {
        return Battery::default();
    }
    let (kind, level) = match percent {
        0..10 => (Battery::NIMH, 0),
        10..40 => (Battery::NIMH, 1),
        40..70 => (Battery::NIMH, 2),
        70..=100 => (Battery::NIMH, Battery::FULL),
        _ => (Battery::UNKNOWN, Battery::FULL),
    };
    Battery { kind, level }
}

/// The motors as Moonlight's rumble report, when a game changed them since `seen`.
fn rumble(seen: &mut u32, feedback: Feedback) -> Option<(u16, Vec<u8>)> {
    if std::mem::replace(seen, feedback.sequence) == feedback.sequence {
        return None;
    }
    let mut report = vec![0; 8];
    report[..2].copy_from_slice(&(u16::from(feedback.large_motor) * 257).to_le_bytes());
    report[2..4].copy_from_slice(&(u16::from(feedback.small_motor) * 257).to_le_bytes());
    Some((4, report))
}

struct Pad {
    // In the order they go: the driver hides the pad, Windows removes the device, and only then
    // is the player free for another.
    handle: OwnedHandle,
    _device: SoftwareDevice,
    _player: Player,
    last: Submit,
    /// The last [`Feedback::sequence`] a game's motors were read at.
    rumble: u32,
}
impl Pad {
    fn plug(player: Player, session: Option<u32>) -> Result<Self> {
        let until = Instant::now() + START_TIMEOUT;
        let mut name = 0;
        let (handle, device) = loop {
            match start(&device_name(player.0, name), player.0, until) {
                Ok(started) => break started,
                Err(error) => {
                    name += 1;
                    if name == NAMES || Instant::now() >= until {
                        return Err(error);
                    }
                    tracing::debug!(
                        player = player.0,
                        error = format!("{error:#}"),
                        "an XInput pad's device did not start; trying its next name"
                    );
                }
            }
        };
        let identity = PadIdentity {
            player: player.0,
            session,
        };
        control(&handle, IOCTL_PLUG, &identity.to_bytes(), &mut [])
            .context("the gamepad driver refused the controller")?;
        Ok(Self {
            handle,
            _device: device,
            _player: player,
            last: Submit::default(),
            rumble: 0,
        })
    }
    fn submit(&mut self, next: Submit) -> Result<()> {
        control(&self.handle, IOCTL_SUBMIT, &next.to_bytes(), &mut []).map_err(gone)?;
        self.last = next;
        Ok(())
    }
}

/// One client's pads that work without focus.
pub(super) struct Client {
    pads: BTreeMap<u32, Pad>,
    /// The only Windows session whose games may read these pads; `None` lets all of them.
    session: Option<u32>,
    /// When a pad last would not start, and why.
    failed: Option<(Instant, String)>,
}
impl Client {
    pub(super) fn open(session: Option<u32>) -> Self {
        Self {
            pads: BTreeMap::new(),
            session,
            failed: None,
        }
    }
    fn pad(&mut self, slot: u32) -> Result<&mut Pad> {
        self.pads
            .get_mut(&slot)
            .with_context(|| format!("no XInput pad in slot {slot}"))
    }
    pub(super) fn plug(&mut self, slot: u32) -> Result<()> {
        // The old pad gives its player number back first.
        self.pads.remove(&slot);
        let player = Player::reserve()?;
        if let Some((when, why)) = &self.failed
            && when.elapsed() < RETRY_AFTER
        {
            bail!("{why}");
        }
        match Pad::plug(player, self.session) {
            Ok(pad) => {
                self.failed = None;
                self.pads.insert(slot, pad);
                Ok(())
            }
            Err(error) => {
                self.failed = Some((Instant::now(), format!("{error:#}")));
                Err(error)
            }
        }
    }
    pub(super) fn unplug(&mut self, slot: u32) -> Result<()> {
        self.pad(slot)?;
        self.pads.remove(&slot);
        Ok(())
    }
    pub(super) fn submit(
        &mut self,
        slot: u32,
        buttons: u32,
        left: u8,
        right: u8,
        sticks: &[i16; 4],
    ) -> Result<()> {
        let pad = self.pad(slot)?;
        pad.submit(Submit {
            state: state(buttons, left, right, sticks),
            ..pad.last
        })
    }
    pub(super) fn battery(&mut self, slot: u32, state: u8, percent: u8) -> Result<()> {
        let pad = self.pad(slot)?;
        pad.submit(Submit {
            battery: battery(state, percent),
            ..pad.last
        })
    }
    pub(super) fn feedback(&mut self, slot: u32) -> Result<Option<(u16, Vec<u8>)>> {
        let pad = self.pad(slot)?;
        let mut reply = [0; Feedback::LEN];
        let len = control(&pad.handle, IOCTL_FEEDBACK, &[], &mut reply).map_err(gone)?;
        let feedback = Feedback::from_bytes(&reply[..len])
            .context("the gamepad driver's rumble answer has another format")?;
        Ok(rumble(&mut pad.rumble, feedback))
    }
}

#[cfg(test)]
#[path = "xinput_pad_driver_tests.rs"]
mod driver_tests;
#[cfg(test)]
#[path = "xinput_pad_tests.rs"]
mod tests;
