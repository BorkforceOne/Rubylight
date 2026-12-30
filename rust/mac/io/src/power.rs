//! Sleep and the resume from it. macOS lets whoever is at the console put the Mac to sleep;
//! loginwindow handles normal restart and shutdown where macOS allows it.
mod login;
use crate::os_helpers::nanoseconds;
use anyhow::{Result, bail, ensure};
use butterpollo_session::power_action::SleepStates;
pub use login::{power_off, power_off_unavailable};
use std::{ffi::c_void, ptr::null_mut};

type Connection = u32;
const ALLOW_IDLE_SLEEP: u32 = 0xe000_0270;
const WILL_SLEEP: u32 = 0xe000_0280;
const IS_AWAKE: u32 = 0xe000_0300;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMSleepEnabled() -> u32;
    fn IOPMFindPowerManagement(main_port: u32) -> Connection;
    fn IOPMSleepSystem(connection: Connection) -> i32;
    fn IOServiceClose(connection: Connection) -> i32;
    fn IORegisterForSystemPower(
        context: *mut c_void,
        port: *mut *mut c_void,
        callback: extern "C" fn(*mut c_void, u32, u32, *mut c_void),
        notifier: *mut u32,
    ) -> Connection;
    fn IODeregisterForSystemPower(notifier: *mut u32) -> i32;
    fn IOAllowPowerChange(connection: Connection, change: isize) -> i32;
    fn IONotificationPortSetDispatchQueue(port: *mut c_void, queue: *mut c_void);
    fn IONotificationPortDestroy(port: *mut c_void);
}
unsafe extern "C" {
    fn dispatch_queue_create(label: *const libc::c_char, attributes: *const c_void) -> *mut c_void;
    fn dispatch_async_f(queue: *mut c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_release(object: *mut c_void);
}

/// The sleep a Mac has counts as S3: it can be asked for, and memory stays powered.
pub fn sleep_states() -> Result<SleepStates> {
    Ok(SleepStates {
        // SAFETY: the call has no preconditions.
        s3: unsafe { IOPMSleepEnabled() } != 0,
        ..Default::default()
    })
}
/// Milliseconds the Mac has slept since it started.
pub(crate) fn slept_ms() -> u64 {
    // Awake time first, so a sleep between the two reads is never negative.
    let awake = nanoseconds(libc::CLOCK_UPTIME_RAW);
    nanoseconds(libc::CLOCK_MONOTONIC_RAW).saturating_sub(awake) / 1_000_000
}
/// Puts the Mac to sleep; returns after it wakes.
pub fn suspend() -> Result<()> {
    let before = slept_ms();
    // SAFETY: the connection is checked, used and closed once.
    let result = unsafe {
        let connection = IOPMFindPowerManagement(0);
        ensure!(connection != 0, "macOS' power management is out of reach");
        let result = IOPMSleepSystem(connection);
        IOServiceClose(connection);
        result
    };
    ensure!(result == 0, "macOS refused to sleep: {result:#x}");
    for _ in 0..150 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if slept_ms() > before + 200 {
            return Ok(());
        }
    }
    bail!("the Mac did not go to sleep")
}
pub fn hibernate() -> Result<()> {
    bail!("Hibernating isn't available on macOS")
}
/// Use the system Lock Screen shortcut and verify the result. Prebuild both
/// events so allocation cannot fail after a key has been pressed.
pub fn lock_screen() -> Result<()> {
    use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventTapLocation};
    ensure!(
        crate::process::is_console_session_for_virtual_hid_quiet(),
        "Rubylight needs the active Mac login to lock the screen"
    );
    if crate::process::session_locked()? {
        return Ok(());
    }
    ensure!(
        crate::permission::post_events(),
        "{}",
        crate::permission::ACCESSIBILITY
    );
    let events = [true, false].map(|down| CGEvent::new_keyboard_event(None, 0x0c, down));
    let [Some(down), Some(up)] = events else {
        bail!("macOS could not create the Lock Screen shortcut")
    };
    for event in [down, up] {
        CGEvent::set_flags(
            Some(&event),
            CGEventFlags::MaskCommand | CGEventFlags::MaskControl,
        );
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    }
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if crate::process::session_locked()? {
            return Ok(());
        }
    }
    bail!("macOS did not lock the screen")
}

struct Watch {
    /// Set right after registering, on the thread that registers; calls come on the queue, which
    /// is connected only then.
    connection: Connection,
    on_resume: Box<dyn Fn() + Send + Sync>,
}
extern "C" fn changed(context: *mut c_void, _: u32, message: u32, change: *mut c_void) {
    // SAFETY: the context is freed on this same queue, after the last call.
    let watch = unsafe { &*context.cast::<Watch>() };
    match message {
        // Unanswered, these hold up the sleep for half a minute.
        ALLOW_IDLE_SLEEP | WILL_SLEEP => {
            // SAFETY: the connection is open for as long as calls come.
            unsafe { IOAllowPowerChange(watch.connection, change as isize) };
        }
        IS_AWAKE => (watch.on_resume)(),
        _ => {}
    }
}
extern "C" fn free(context: *mut c_void) {
    // SAFETY: the box was made by `on_resume`, and this is its only release.
    drop(unsafe { Box::from_raw(context.cast::<Watch>()) });
}

/// Runs a callback on each resume until dropped.
pub struct ResumeWatch {
    context: *mut c_void,
    port: *mut c_void,
    queue: *mut c_void,
    notifier: u32,
}
// SAFETY: the pointers are only used by `drop`, and those calls may come from any thread.
unsafe impl Send for ResumeWatch {}
// SAFETY: a shared reference reaches none of the pointers.
unsafe impl Sync for ResumeWatch {}

/// Runs `on_resume` on its own thread each time the PC resumes from sleep.
pub fn on_resume(on_resume: impl Fn() + Send + Sync + 'static) -> Result<ResumeWatch> {
    let context: *mut Watch = Box::into_raw(Box::new(Watch {
        connection: 0,
        on_resume: Box::new(on_resume),
    }));
    let (mut port, mut notifier) = (null_mut(), 0);
    // SAFETY: the out-pointers are live, and the context lives until `free`.
    unsafe {
        let connection =
            IORegisterForSystemPower(context.cast(), &mut port, changed, &mut notifier);
        if connection == 0 {
            free(context.cast());
            bail!("macOS doesn't tell about its sleep");
        }
        (*context).connection = connection;
        let queue = dispatch_queue_create(c"rubylight.resume".as_ptr(), std::ptr::null());
        IONotificationPortSetDispatchQueue(port, queue);
        Ok(ResumeWatch {
            context: context.cast(),
            port,
            queue,
            notifier,
        })
    }
}
impl ResumeWatch {
    pub fn is_active(&self) -> bool {
        true
    }
}
impl Drop for ResumeWatch {
    fn drop(&mut self) {
        // SAFETY: each is released once. The context goes last, on the queue its calls come on.
        unsafe {
            let connection = (*self.context.cast::<Watch>()).connection;
            IODeregisterForSystemPower(&mut self.notifier);
            IONotificationPortDestroy(self.port);
            IOServiceClose(connection);
            dispatch_async_f(self.queue, self.context, free);
            dispatch_release(self.queue);
        }
    }
}

#[test]
fn a_resume_watch_lets_go_of_its_callback() {
    let held = std::sync::Arc::new(());
    let watched = held.clone();
    let watch = on_resume(move || {
        let _ = &watched;
    })
    .unwrap();
    drop(watch);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::sync::Arc::strong_count(&held) > 1 {
        assert!(std::time::Instant::now() < end);
        std::thread::yield_now();
    }
}
