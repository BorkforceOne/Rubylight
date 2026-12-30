//! The Mac's sound devices as Core Audio lists them: which one plays, and whether it is muted.
use anyhow::{Context, Result, ensure};
use objc2_core_audio::{
    AudioObjectAddPropertyListener, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize,
    AudioObjectHasProperty, AudioObjectID, AudioObjectIsPropertySettable,
    AudioObjectPropertyAddress, AudioObjectSetPropertyData, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyMute, kAudioDevicePropertyStreams, kAudioDevicePropertyTransportType,
    kAudioDeviceTransportTypeBuiltIn, kAudioDeviceTransportTypeVirtual,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyManufacturer, kAudioObjectPropertyName,
    kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
};
use objc2_core_foundation::{CFRetained, CFString};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    ptr::{NonNull, null},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

/// One device that plays sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Output {
    /// Names the device across restarts and reconnects; its number does not.
    pub uid: String,
    pub name: String,
    pub maker: String,
    /// Made by a program: nobody in the room hears it.
    pub is_virtual: bool,
    /// The Mac's own speakers or headphone socket.
    pub built_in: bool,
    pub default: bool,
}

/// What routing needs from the sound system.
pub(crate) trait Outputs: Send + Sync {
    fn outputs(&self) -> Result<Vec<Output>>;
    /// None for a device without a mute control, which is most screens and TVs.
    fn muted(&self, uid: &str) -> Result<Option<bool>>;
    fn set_muted(&self, uid: &str, muted: bool) -> Result<()>;
    fn set_default(&self, uid: &str) -> Result<()>;
}

/// How long a new default output gets to show.
pub(crate) const DEFAULT_WAIT: Duration = Duration::from_millis(500);

pub(crate) struct CoreAudio;
impl Outputs for CoreAudio {
    fn outputs(&self) -> Result<Vec<Output>> {
        let default = number(SYSTEM, global(kAudioHardwarePropertyDefaultOutputDevice)).ok();
        Ok(devices()?
            .into_iter()
            .filter(|&id| plays(id))
            // A device unplugged meanwhile has no name any more.
            .filter_map(|id| {
                let kind = number(id, global(kAudioDevicePropertyTransportType)).unwrap_or(0);
                Some(Output {
                    uid: text(id, kAudioDevicePropertyDeviceUID).ok()?,
                    name: text(id, kAudioObjectPropertyName).ok()?,
                    maker: text(id, kAudioObjectPropertyManufacturer).unwrap_or_default(),
                    is_virtual: kind == kAudioDeviceTransportTypeVirtual,
                    built_in: kind == kAudioDeviceTransportTypeBuiltIn,
                    default: default == Some(id),
                })
            })
            .collect())
    }
    fn muted(&self, uid: &str) -> Result<Option<bool>> {
        let id = find(uid)?;
        let mut address = output(kAudioDevicePropertyMute);
        let address_pointer = NonNull::from(&mut address);
        let mut settable = 0;
        // SAFETY: Both pointers are to live locals, and Core Audio only reads the address.
        let changeable = unsafe {
            AudioObjectHasProperty(id, address_pointer)
                && AudioObjectIsPropertySettable(id, address_pointer, NonNull::from(&mut settable))
                    == 0
                && settable != 0
        };
        if !changeable {
            return Ok(None);
        }
        Ok(Some(number(id, address)? != 0))
    }
    fn set_muted(&self, uid: &str, muted: bool) -> Result<()> {
        set(
            find(uid)?,
            output(kAudioDevicePropertyMute),
            u32::from(muted),
        )
    }
    fn set_default(&self, uid: &str) -> Result<()> {
        let id = find(uid)?;
        let default = || global(kAudioHardwarePropertyDefaultOutputDevice);
        set(SYSTEM, default(), id)?;
        // Core Audio answers before the change shows. The next look at the devices would take the
        // old default for one somebody chose.
        let deadline = Instant::now() + DEFAULT_WAIT;
        while number(SYSTEM, default()).ok() != Some(id) {
            ensure!(
                Instant::now() < deadline,
                "macOS did not change the sound output"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

/// Changes a property that is one number.
fn set(id: AudioObjectID, mut address: AudioObjectPropertyAddress, mut value: u32) -> Result<()> {
    // SAFETY: The callers name properties of four bytes, and the value lives until the call returns.
    let status = unsafe {
        AudioObjectSetPropertyData(
            id,
            NonNull::from(&mut address),
            0,
            null(),
            size_of::<u32>() as u32,
            NonNull::from(&mut value).cast(),
        )
    };
    ensure!(
        status == 0,
        "Core Audio did not take the change (error {status}, property {:#x})",
        address.mSelector
    );
    Ok(())
}

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}
fn global(selector: u32) -> AudioObjectPropertyAddress {
    address(selector, kAudioObjectPropertyScopeGlobal)
}
fn output(selector: u32) -> AudioObjectPropertyAddress {
    address(selector, kAudioObjectPropertyScopeOutput)
}

/// The bytes a property has now.
fn size(id: AudioObjectID, mut address: AudioObjectPropertyAddress) -> Result<u32> {
    let mut size = 0;
    // SAFETY: Both pointers are to live locals; no qualifier is given.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            id,
            NonNull::from(&mut address),
            0,
            null(),
            NonNull::from(&mut size),
        )
    };
    ensure!(
        status == 0,
        "Core Audio did not answer (error {status}, property {:#x})",
        address.mSelector
    );
    Ok(size)
}
/// Fills `room` with the property and answers how many bytes it had.
///
/// # Safety
/// `room` must be valid for writes of `bytes` bytes, for any value of the property.
unsafe fn get(
    id: AudioObjectID,
    mut address: AudioObjectPropertyAddress,
    room: NonNull<c_void>,
    bytes: u32,
) -> Result<u32> {
    let mut size = bytes;
    // SAFETY: The caller's room has `size` bytes, and the other pointers are to live locals.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            NonNull::from(&mut address),
            0,
            null(),
            NonNull::from(&mut size),
            room,
        )
    };
    ensure!(
        status == 0,
        "Core Audio did not answer (error {status}, property {:#x})",
        address.mSelector
    );
    Ok(size)
}
fn number(id: AudioObjectID, address: AudioObjectPropertyAddress) -> Result<u32> {
    let mut value = 0u32;
    // SAFETY: Four bytes, and any bit pattern is a u32.
    let size = unsafe { get(id, address, NonNull::from(&mut value).cast(), 4) }?;
    ensure!(
        size == 4,
        "Core Audio answered {size} bytes instead of a number"
    );
    Ok(value)
}
fn text(id: AudioObjectID, selector: u32) -> Result<String> {
    let mut value: *mut CFString = std::ptr::null_mut();
    let bytes = size_of::<*mut CFString>() as u32;
    // SAFETY: These properties are one CFString reference, and the room is one pointer.
    let size = unsafe {
        get(
            id,
            global(selector),
            NonNull::from(&mut value).cast(),
            bytes,
        )
    }?;
    ensure!(size == bytes, "Core Audio answered no text");
    let value = NonNull::new(value).context("Core Audio answered no text")?;
    // SAFETY: Core Audio hands the caller its own reference to the string.
    Ok(unsafe { CFRetained::from_raw(value) }.to_string())
}
fn devices() -> Result<Vec<AudioObjectID>> {
    let address = global(kAudioHardwarePropertyDevices);
    let each = size_of::<AudioObjectID>();
    let mut ids = vec![0; size(SYSTEM, address)? as usize / each];
    let Some(room) = NonNull::new(ids.as_mut_ptr()).filter(|_| !ids.is_empty()) else {
        return Ok(ids);
    };
    // SAFETY: The vector has exactly the bytes given. A list that grew meanwhile is cut there.
    let got = unsafe { get(SYSTEM, address, room.cast(), (ids.len() * each) as u32) }?;
    ids.truncate(got as usize / each);
    Ok(ids)
}
fn plays(id: AudioObjectID) -> bool {
    size(id, output(kAudioDevicePropertyStreams)).is_ok_and(|bytes| bytes > 0)
}
fn find(uid: &str) -> Result<AudioObjectID> {
    devices()?
        .into_iter()
        .find(|&id| {
            plays(id) && text(id, kAudioDevicePropertyDeviceUID).is_ok_and(|own| own == uid)
        })
        .context("the sound device is gone")
}

type Wake = Arc<dyn Fn() + Send + Sync>;
/// Who hears of a change. Core Audio may still be inside a call as a listener is removed, so one
/// listener per property stays for the host's life, and the watches come and go here.
static WATCHES: Mutex<BTreeMap<u64, Wake>> = Mutex::new(BTreeMap::new());
/// The properties that have their listener.
static LISTENING: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static NEXT_WATCH: AtomicU64 = AtomicU64::new(1);
const WATCHED: [u32; 2] = [
    kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyDevices,
];

/// Calls `wake` whenever a sound device comes or goes, or another one becomes the default.
pub(crate) struct Watch(u64);
impl Watch {
    pub(crate) fn new(wake: Wake) -> Result<Self> {
        let mut listening = LISTENING.lock().unwrap_or_else(PoisonError::into_inner);
        for selector in WATCHED {
            if listening.contains(&selector) {
                continue;
            }
            // SAFETY: The callback matches the type Core Audio calls, and uses no data.
            let status = unsafe {
                AudioObjectAddPropertyListener(
                    SYSTEM,
                    NonNull::from(&mut global(selector)),
                    Some(changed),
                    std::ptr::null_mut(),
                )
            };
            ensure!(
                status == 0,
                "Core Audio does not report device changes (error {status})"
            );
            listening.push(selector);
        }
        let watch = Self(NEXT_WATCH.fetch_add(1, Ordering::Relaxed));
        watches().insert(watch.0, wake);
        Ok(watch)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let wake = watches().remove(&self.0);
        // Not under the lock: it may own anything.
        drop(wake);
    }
}
fn watches() -> MutexGuard<'static, BTreeMap<u64, Wake>> {
    WATCHES.lock().unwrap_or_else(PoisonError::into_inner)
}
unsafe extern "C-unwind" fn changed(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    _data: *mut c_void,
) -> i32 {
    let wakes: Vec<Wake> = watches().values().cloned().collect();
    for wake in wakes {
        wake();
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_macs_devices_can_be_read_and_watched() {
        // A build machine may have none; what is there has a name and one default at most.
        let outputs = CoreAudio.outputs().unwrap();
        assert!(outputs.iter().filter(|output| output.default).count() <= 1);
        for output in outputs {
            assert!(!output.uid.is_empty() && !output.name.is_empty());
            CoreAudio.muted(&output.uid).unwrap();
        }
        assert!(CoreAudio.muted("no such device").is_err());
        let held = Arc::new(());
        let kept = held.clone();
        let wake = move || {
            let _ = &kept;
        };
        drop(Watch::new(Arc::new(wake)).unwrap());
        // A call under way may hold it for a moment.
        let until = Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&held) > 1 {
            assert!(Instant::now() < until, "an ended watch leaves nothing");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "mutes and unmutes the Mac's own speakers, and makes them the default for a moment"]
    fn live_output_is_muted_and_changed() {
        let before = CoreAudio.outputs().unwrap();
        let default = &before.iter().find(|output| output.default).unwrap().uid;
        let speakers = &before.iter().find(|output| output.built_in).unwrap().uid;
        let muted = CoreAudio.muted(speakers).unwrap().unwrap();
        let settles = |wanted: &dyn Fn() -> bool| {
            (0..40).any(|_| {
                std::thread::sleep(Duration::from_millis(25));
                wanted()
            })
        };
        CoreAudio.set_muted(speakers, true).unwrap();
        let quiet = settles(&|| CoreAudio.muted(speakers).unwrap() == Some(true));
        // Only once it is quiet, whatever plays now.
        let moved = quiet
            && CoreAudio.set_default(speakers).is_ok()
            && settles(&|| {
                let now = CoreAudio.outputs().unwrap();
                now.iter().any(|o| o.default && o.uid == *speakers)
            });
        CoreAudio.set_default(default).unwrap();
        assert!(settles(&|| CoreAudio.outputs().unwrap() == before));
        CoreAudio.set_muted(speakers, muted).unwrap();
        assert!(settles(
            &|| CoreAudio.muted(speakers).unwrap() == Some(muted)
        ));
        assert!(quiet && moved);
    }
}
