//! Power assertions for a stream and passive observations of the login session.

use anyhow::{Result, ensure};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::CGSessionCopyCurrentDictionary;

const LOCAL_ACTIVITY: u32 = 0;
const ASSERTION_ON: u32 = 255;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionDeclareUserActivity(name: &CFString, kind: u32, id: &mut u32) -> i32;
    fn IOPMAssertionCreateWithName(
        kind: &CFString,
        level: u32,
        name: &CFString,
        id: &mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub asleep: bool,
    pub locked: bool,
}

/// Reads the screen and login state without waking the screen.
pub fn state() -> State {
    let locked = CGSessionCopyCurrentDictionary().is_none_or(|session| {
        // SAFETY: CGSessionCopyCurrentDictionary returns a session dictionary with CFString
        // keys and CF objects as values. Boolean values are checked before use.
        let session =
            unsafe { CFRetained::cast_unchecked::<CFDictionary<CFString, CFType>>(session) };
        let flag = |name: &str| {
            let key = CFString::from_str(name);
            session
                .get(&key)
                .is_some_and(|value| match value.downcast::<CFBoolean>() {
                    Ok(value) => value.value(),
                    Err(value) => {
                        value
                            .downcast::<CFNumber>()
                            .ok()
                            .and_then(|value| value.as_i32())
                            == Some(1)
                    }
                })
        };
        flag("CGSSessionScreenIsLocked") || !flag("kCGSSessionOnConsoleKey")
    });
    State {
        asleep: !crate::cg::output_awake().unwrap_or(false),
        locked,
    }
}

struct Assertion(u32);

impl Drop for Assertion {
    fn drop(&mut self) {
        // SAFETY: The assertion ID was returned by IOKit and is owned by this value.
        unsafe { IOPMAssertionRelease(self.0) };
    }
}

/// Wakes the screen output when a stream starts and prevents idle display sleep until dropped.
pub struct Hold {
    _activity: Option<Assertion>,
    _idle: Assertion,
}

impl Hold {
    pub fn new() -> Result<Self> {
        let mut hold = Self::prevent_idle_sleep()?;
        let name = CFString::from_str("Rubylight stream");
        let mut id = 0;
        // SAFETY: The CFString and writable IOPMAssertionID live through this call. Local user
        // activity is used to turn on the screen output, even though the stream runs remotely.
        let result = unsafe { IOPMAssertionDeclareUserActivity(&name, LOCAL_ACTIVITY, &mut id) };
        ensure!(
            result == 0,
            "macOS could not wake the screen output ({result:#x})"
        );
        // The idle assertion keeps the screen awake after powerd handles the wake request.
        hold._activity = Some(Assertion(id));
        Ok(hold)
    }

    /// A display keeps this hold until its removal is observed. Taking it does not wake the screen.
    pub(crate) fn prevent_idle_sleep() -> Result<Self> {
        let kind = CFString::from_str("PreventUserIdleDisplaySleep");
        let name = CFString::from_str("Rubylight display");
        let mut id = 0;
        // SAFETY: The CFStrings and writable IOPMAssertionID live through this call.
        let result = unsafe { IOPMAssertionCreateWithName(&kind, ASSERTION_ON, &name, &mut id) };
        ensure!(
            result == 0,
            "macOS could not prevent idle display sleep ({result:#x})"
        );
        Ok(Self {
            _activity: None,
            _idle: Assertion(id),
        })
    }
}
