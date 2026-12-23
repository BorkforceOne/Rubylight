//! The lock a setup holds for its whole run (install, update, move, uninstall, repairs). Its name is
//! in a private namespace for administrators and SYSTEM. The name that setups up to 8.0.2 use is
//! held too, so that they and this one wait for each other.
use crate::log::line;
use std::io::{Error, Result};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SHARING_VIOLATION, HANDLE, HLOCAL, LocalFree,
            WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT, WIN32_ERROR,
        },
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
                SE_KERNEL_OBJECT,
            },
            CreateWellKnownSid, IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            PSID, SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, WinBuiltinAdministratorsSid,
            WinLocalSystemSid,
        },
        System::Threading::{
            AddSIDToBoundaryDescriptor, ClosePrivateNamespace, CreateBoundaryDescriptorW,
            CreateMutexW, CreatePrivateNamespaceW, DeleteBoundaryDescriptor, OpenPrivateNamespaceW,
            ReleaseMutex, WaitForSingleObject,
        },
    },
    core::{PCWSTR, w},
};

const NAMESPACE: PCWSTR = w!("RubylightSetup");
const LOCK: PCWSTR = w!("RubylightSetup\\Lock");
const EARLIER: PCWSTR = w!("Global\\RubylightSetup");

/// Whether `error` means another setup holds the setup-wide lock:
/// `ERROR_SHARING_VIOLATION` (32) from [`try_setup_lock`], or
/// `ERROR_LOCK_VIOLATION` (33).
pub fn setup_lock_contended(error: &Error) -> bool {
    matches!(error.raw_os_error(), Some(32 | 33))
}

/// Dropped in this order: the lock's name exists only while its namespace is open.
pub struct SetupLock {
    _earlier: Option<Held>,
    _own: Option<(Held, Namespace)>,
}

/// A mutex this thread holds.
struct Held(Mutex);
impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: `Mutex::hold` acquired it on this thread, and the handle is still open.
        let _ = unsafe { ReleaseMutex(self.0.0) };
    }
}
struct Mutex(HANDLE);
impl Drop for Mutex {
    fn drop(&mut self) {
        // SAFETY: this value owns the handle and closes it once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}
struct Namespace(HANDLE);
impl Drop for Namespace {
    fn drop(&mut self) {
        // SAFETY: this value owns the namespace handle and closes it once.
        let _ = unsafe { ClosePrivateNamespace(self.0, 0) };
    }
}
struct Boundary(HANDLE);
impl Drop for Boundary {
    fn drop(&mut self) {
        // SAFETY: this value owns the boundary descriptor and deletes it once.
        unsafe { DeleteBoundaryDescriptor(self.0) };
    }
}
/// The access list of what this makes: SYSTEM and administrators, owned by the latter.
struct Descriptor(PSECURITY_DESCRIPTOR);
impl Descriptor {
    fn new() -> Result<Self> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the text is static and NUL-terminated; the descriptor is freed once on drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("O:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)"),
                1,
                &mut descriptor,
                None,
            )?;
        }
        Ok(Self(descriptor))
    }
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }
}
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the conversion allocated the descriptor for its caller to free.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// Take the one setup at a time for a whole run. Held by `main` from dispatch
/// to exit, so two setups never stage, switch or remove under each other; the
/// service's unattended driver repair instead skips quietly when this is taken.
pub fn try_setup_lock() -> Result<SetupLock> {
    let descriptor = Descriptor::new()?;
    let own = hold_own(&descriptor);
    either(own, || hold_earlier(EARLIER, &descriptor))
}

fn hold_own(descriptor: &Descriptor) -> Result<(Held, Namespace)> {
    let namespace = Namespace::open(descriptor)?;
    Ok((Mutex::open(LOCK, descriptor)?.hold()?, namespace))
}

/// One of the two locks is enough, as every setup from now on tries both. Without either nothing
/// says whether another setup is changing the installation.
fn either(
    own: Result<(Held, Namespace)>,
    earlier: impl FnOnce() -> Result<Option<Held>>,
) -> Result<SetupLock> {
    let (own, failed) = match own {
        Err(error) if setup_lock_contended(&error) => return Err(error),
        Err(error) => (None, Some(error)),
        Ok(own) => (Some(own), None),
    };
    let earlier = earlier()?;
    if let Some(error) = failed {
        if earlier.is_none() {
            return Err(error);
        }
        line(format!(
            "note: only the lock that earlier setups use is held: {error}"
        ));
    }
    Ok(SetupLock {
        _earlier: earlier,
        _own: own,
    })
}

/// Holds `name`, the lock of earlier setups, if a setup made it or there is none yet. None if it
/// can't be used.
fn hold_earlier(name: PCWSTR, descriptor: &Descriptor) -> Result<Option<Held>> {
    let opened = Mutex::open(name, descriptor)
        .and_then(|mutex| Ok(mutex.made_by_administrators()?.then_some(mutex)));
    match opened {
        Ok(Some(mutex)) => return mutex.hold().map(Some),
        Ok(None) => line("note: the lock that earlier setups use is not a setup's"),
        Err(error) => line(format!(
            "note: the lock that earlier setups use could not be opened: {error}"
        )),
    }
    Ok(None)
}

impl Namespace {
    fn open(descriptor: &Descriptor) -> Result<Self> {
        let attributes = descriptor.attributes();
        let mut sid = [0u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
        let mut size = size_of_val(&sid) as u32;
        let administrators = PSID(sid.as_mut_ptr().cast());
        // SAFETY: the SID buffer is aligned and has the size passed with it. The boundary, the
        // names and the attributes outlive the calls that use them.
        unsafe {
            CreateWellKnownSid(
                WinBuiltinAdministratorsSid,
                None,
                Some(administrators),
                &mut size,
            )?;
            let mut boundary = Boundary(CreateBoundaryDescriptorW(NAMESPACE, 0));
            if boundary.0.is_invalid() {
                return Err(Error::last_os_error());
            }
            // Only who is an administrator can make or open the namespace.
            AddSIDToBoundaryDescriptor(&mut boundary.0, administrators)?;
            // It goes with the last setup that has it open, which may be between the two calls.
            for _ in 0..10 {
                let made = CreatePrivateNamespaceW(Some(&attributes), boundary.0.0, NAMESPACE);
                if !made.is_invalid() {
                    return Ok(Self(made));
                }
                let error = Error::last_os_error();
                if error.raw_os_error() != Some(ERROR_ALREADY_EXISTS.0 as i32) {
                    return Err(error);
                }
                let opened = OpenPrivateNamespaceW(boundary.0.0, NAMESPACE);
                if !opened.is_invalid() {
                    return Ok(Self(opened));
                }
            }
            Err(Error::last_os_error())
        }
    }
}

impl Mutex {
    fn open(name: PCWSTR, descriptor: &Descriptor) -> Result<Self> {
        let attributes = descriptor.attributes();
        // SAFETY: the name is static and NUL-terminated, and the attributes outlive the call, which
        // copies the descriptor.
        let made = unsafe { CreateMutexW(Some(&attributes), false, name) };
        // The plain Windows error, which `try_setup_lock` looks at, not its HRESULT.
        made.map(Self).map_err(|error| {
            WIN32_ERROR::from_error(&error).map_or_else(
                || error.into(),
                |code| Error::from_raw_os_error(code.0 as i32),
            )
        })
    }
    fn hold(self) -> Result<Held> {
        // SAFETY: the handle is open.
        match unsafe { WaitForSingleObject(self.0, 0) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Held(self)),
            WAIT_TIMEOUT => Err(Error::from_raw_os_error(ERROR_SHARING_VIOLATION.0 as i32)),
            _ => Err(Error::last_os_error()),
        }
    }
    fn made_by_administrators(&self) -> Result<bool> {
        let mut owner = PSID::default();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the handle is open with all access; `owner` points into `descriptor`, which is
        // freed once after its last use.
        unsafe {
            GetSecurityInfo(
                self.0,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                None,
                Some(&mut descriptor),
            )
            .ok()?;
            let trusted = [WinBuiltinAdministratorsSid, WinLocalSystemSid]
                .into_iter()
                .any(|account| IsWellKnownSid(owner, account).as_bool());
            let _ = LocalFree(Some(HLOCAL(descriptor.0)));
            Ok(trusted)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On another thread, as another setup: the thread that holds a mutex may take it again.
    fn another_setup() -> Result<()> {
        std::thread::spawn(|| try_setup_lock().map(drop))
            .join()
            .unwrap()
    }

    /// With a name of its own, which needs no rights.
    #[test]
    fn another_object_with_the_earlier_name_does_not_stop_setup() -> anyhow::Result<()> {
        use windows::{Win32::System::Threading::CreateEventW, core::HSTRING};
        let name = HSTRING::from(format!("Local\\RubylightSetupTest-{}", std::process::id()));
        let name = PCWSTR(name.as_ptr());
        // SAFETY: the name is NUL-terminated and outlives the call.
        let _event = Mutex(unsafe { CreateEventW(None, false, false, name)? });
        let descriptor = Descriptor::new()?;
        assert!(Mutex::open(name, &descriptor).is_err());
        assert!(hold_earlier(name, &descriptor)?.is_none());
        Ok(())
    }

    /// With names of its own, which need no rights.
    #[test]
    fn one_of_the_two_locks_is_enough() -> anyhow::Result<()> {
        use windows::core::HSTRING;
        let name = HSTRING::from(format!("Local\\RubylightSetupOne-{}", std::process::id()));
        // SAFETY: the name is NUL-terminated and outlives the call.
        let hold = || Mutex(unsafe { CreateMutexW(None, false, &name)? }).hold();
        let error = Error::from_raw_os_error;
        assert!(either(Err(error(5)), || hold().map(Some)).is_ok());
        let none = either(Err(error(5)), || Ok(None)).map(drop).unwrap_err();
        assert_eq!(none.raw_os_error(), Some(5));
        // Another setup runs.
        let busy = either(Err(error(32)), || hold().map(Some)).map(drop);
        assert!(setup_lock_contended(&busy.unwrap_err()));
        let busy = either(Err(error(5)), || Err(error(32))).map(drop);
        assert!(setup_lock_contended(&busy.unwrap_err()));
        Ok(())
    }

    #[test]
    fn one_setup_at_a_time_also_beside_an_earlier_version() -> anyhow::Result<()> {
        if !crate::system::elevated() {
            return Ok(());
        }
        let held = match try_setup_lock() {
            // A real setup runs on this PC.
            Err(error) if setup_lock_contended(&error) => {
                eprintln!("not checked: a setup runs");
                return Ok(());
            }
            held => held?,
        };
        assert!(setup_lock_contended(&another_setup().unwrap_err()));
        drop(held);
        another_setup()?;
        // An earlier version holds only its own name.
        let earlier = Mutex::open(EARLIER, &Descriptor::new()?)?;
        assert!(earlier.made_by_administrators()?);
        let earlier = earlier.hold()?;
        assert!(setup_lock_contended(&another_setup().unwrap_err()));
        drop(earlier);
        another_setup()?;
        Ok(())
    }
}
