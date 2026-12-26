//! Whether this login has the Mac's screen, and whether it is locked, from the window server's
//! session record. Reading it asks the user for no permission.
use anyhow::{Context, Result};
use std::{
    ffi::{CStr, c_void},
    sync::Mutex,
    time::{Duration, Instant},
};

type Ref = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(allocator: Ref, text: *const libc::c_char, encoding: u32) -> Ref;
    fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
    fn CFGetTypeID(value: Ref) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: Ref) -> u8;
    fn CFRelease(value: Ref);
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> Ref;
}
const UTF8: u32 = 0x0800_0100;

/// A Core Foundation object this module created.
struct Owned(Ref);
impl Owned {
    fn new(value: Ref) -> Option<Self> {
        // Lazily: an `Owned` made from null would release it.
        (!value.is_null()).then(|| Self(value))
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the object came from a create or copy call and is released once.
        unsafe { CFRelease(self.0) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Login {
    on_console: bool,
    locked: bool,
}
/// None without a graphical login, as in a host started over SSH.
fn login() -> Option<Login> {
    // SAFETY: the dictionary and key outlive their use, and only a boolean is read as one.
    unsafe {
        let session = Owned::new(CGSessionCopyCurrentDictionary())?;
        let flag = |name: &CStr| -> Option<bool> {
            let key = Owned::new(CFStringCreateWithCString(
                std::ptr::null(),
                name.as_ptr(),
                UTF8,
            ))?;
            let value = CFDictionaryGetValue(session.0, key.0);
            (!value.is_null() && CFGetTypeID(value) == CFBooleanGetTypeID())
                .then(|| CFBooleanGetValue(value) != 0)
        };
        Some(Login {
            on_console: flag(c"kCGSSessionOnConsoleKey").unwrap_or(false),
            // The key is only there while the screen is locked.
            locked: flag(c"CGSSessionScreenIsLocked").unwrap_or(false),
        })
    }
}

pub(super) fn locked() -> Result<bool> {
    Ok(login()
        .context("this process has no graphical login")?
        .locked)
}

/// The stream's workers ask on every turn, so an answer serves for a moment.
fn recent() -> Option<Login> {
    const FRESH: Duration = Duration::from_millis(500);
    static LAST: Mutex<Option<(Instant, Option<Login>)>> = Mutex::new(None);
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, login)) = *last
        && at.elapsed() < FRESH
    {
        return login;
    }
    let now = login();
    *last = Some((Instant::now(), now));
    now
}

/// Another user was switched to. A host without a graphical login has none to lose.
pub fn console_moved_on() -> bool {
    recent().is_some_and(|login| !login.on_console)
}
pub fn is_console_session_for_virtual_hid_quiet() -> bool {
    recent().is_some_and(|login| login.on_console)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_session_record_is_none_and_releases_nothing() {
        assert!(Owned::new(std::ptr::null()).is_none());
    }
}
