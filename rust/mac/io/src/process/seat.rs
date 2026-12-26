//! Whether this login has the Mac's screen, and whether it is locked, from the window server's
//! session record. Reading it asks the user for no permission.
use anyhow::{Context, Result};
use std::{
    ffi::{CStr, c_void},
    sync::{Mutex, mpsc},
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

/// Tells when another user is switched to, until it is dropped. A locked screen is not one.
pub struct SeatWatch(Option<(mpsc::Sender<()>, std::thread::JoinHandle<()>)>);
impl SeatWatch {
    pub fn start(on_leave: impl Fn() + Send + 'static) -> Result<Self> {
        Self::watch(Duration::from_millis(500), console_moved_on, on_leave)
    }
    fn watch(
        every: Duration,
        away: impl Fn() -> bool + Send + 'static,
        on_leave: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let (stop, stopped) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("login-seat".into())
            .spawn(move || {
                let mut was_away = away();
                while stopped.recv_timeout(every) == Err(mpsc::RecvTimeoutError::Timeout) {
                    let now_away = away();
                    if now_away && !was_away {
                        on_leave();
                    }
                    was_away = now_away;
                }
            })?;
        Ok(Self(Some((stop, thread))))
    }
}
impl Drop for SeatWatch {
    fn drop(&mut self) {
        if let Some((stop, thread)) = self.0.take() {
            drop(stop);
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    #[test]
    fn each_switch_to_another_user_is_told_once() {
        const TICK: Duration = Duration::from_millis(5);
        let away = Arc::new(AtomicBool::new(false));
        let (told, left) = mpsc::channel();
        let reads = away.clone();
        let watch = SeatWatch::watch(
            TICK,
            move || reads.load(Ordering::Acquire),
            move || told.send(()).unwrap(),
        )
        .unwrap();
        for _ in 0..2 {
            assert!(left.recv_timeout(TICK * 10).is_err());
            away.store(true, Ordering::Release);
            left.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(left.recv_timeout(TICK * 10).is_err());
            away.store(false, Ordering::Release);
        }
        drop(watch);
        assert_eq!(left.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn a_missing_session_record_is_none_and_releases_nothing() {
        assert!(Owned::new(std::ptr::null()).is_none());
    }
}
