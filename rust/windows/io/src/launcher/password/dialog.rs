//! Native, keyboard-accessible password form in Start Rubylight.exe.
use anyhow::{Result, bail, ensure};
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{
                NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
                WTSUnRegisterSessionNotification,
            },
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, w},
};
use zeroize::Zeroizing;

// Field IDs in rust/host/password-reset.rc.
const USERNAME: i32 = 101;
const PASSWORD: i32 = 102;
const CONFIRM: i32 = 103;

pub(super) struct SignIn {
    pub username: String,
    pub password: Zeroizing<String>,
}

thread_local! {
    // One synchronous dialog on the launcher thread. No application pointer
    // or secret is passed to the dialog procedure through a window message.
    static INITIAL: Cell<String> = const { Cell::new(String::new()) };
    static SUBMITTED: Cell<Option<SignIn>> = const { Cell::new(None) };
}

pub(super) fn prompt(username: String) -> Result<Option<SignIn>> {
    INITIAL.set(username);
    // SAFETY: The template is a resource in our own module. DialogBoxParamW
    // runs the dialog procedure synchronously on this thread.
    let result = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        DialogBoxParamW(
            Some(GetModuleHandleW(None)?.into()),
            w!("PASSWORD_RESET"),
            None,
            Some(dialog_proc),
            LPARAM(0),
        )
    };
    let submitted = SUBMITTED.take();
    if result == IDCANCEL.0 as isize {
        return Ok(None);
    }
    ensure!(
        result == IDOK.0 as isize && submitted.is_some(),
        "The password window could not open. Try again on this PC."
    );
    Ok(submitted)
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> isize {
    match std::panic::catch_unwind(|| handle(hwnd, message, w, l)) {
        Ok(Ok(reply)) => reply,
        _ => {
            // SAFETY: Failure in our modal callback always dismisses the form.
            let _ = unsafe { EndDialog(hwnd, -1) };
            1
        }
    }
}

fn handle(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> Result<isize> {
    // SAFETY: All controls are children of this live modal dialog, on the
    // creating thread. Each string outlives its synchronous Win32 call.
    unsafe {
        match message {
            WM_INITDIALOG => {
                WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)?;
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                SetDlgItemTextW(hwnd, USERNAME, &HSTRING::from(INITIAL.take()))?;
                let _ = SetFocus(Some(GetDlgItem(Some(hwnd), PASSWORD)?));
                return Ok(0); // Keep the focus we set.
            }
            WM_COMMAND if w.0 == IDOK.0 as usize => {
                if GetForegroundWindow() != hwnd
                    || GetDlgItem(Some(hwnd), IDOK.0)?.0 as isize != l.0
                {
                    return Ok(1);
                }
                let username = read(hwnd, USERNAME)?;
                let password = read(hwnd, PASSWORD)?;
                let confirmation = read(hwnd, CONFIRM)?;
                if let Err((field, reason)) = validate(&username, &password, &confirmation) {
                    MessageBoxW(
                        Some(hwnd),
                        &HSTRING::from(reason),
                        w!("Reset Rubylight password"),
                        MB_OK | MB_ICONWARNING,
                    );
                    let _ = SetFocus(Some(GetDlgItem(Some(hwnd), field)?));
                } else {
                    SUBMITTED.set(Some(SignIn {
                        username: username.trim().to_owned(),
                        password,
                    }));
                    EndDialog(hwnd, IDOK.0 as isize)?;
                }
            }
            WM_COMMAND if w.0 == IDCANCEL.0 as usize => EndDialog(hwnd, IDCANCEL.0 as isize)?,
            WM_CLOSE | WM_WTSSESSION_CHANGE => EndDialog(hwnd, IDCANCEL.0 as isize)?,
            WM_DESTROY => {
                let _ = WTSUnRegisterSessionNotification(hwnd);
                return Ok(0);
            }
            _ => return Ok(0),
        }
    }
    Ok(1)
}

/// Read the whole field, rejecting truncation and ill-formed UTF-16. Both
/// the Win32 buffer and the converted Rust string are cleared when dropped.
fn read(hwnd: HWND, field: i32) -> Result<Zeroizing<String>> {
    // SAFETY: The edit is part of this form. GetDlgItemTextW receives a
    // writable slice including the extra code unit for the terminator.
    unsafe {
        let length = usize::try_from(GetWindowTextLengthW(GetDlgItem(Some(hwnd), field)?))?;
        if length > 32_767 {
            bail!("The entry is too long.");
        }
        let mut wide = Zeroizing::new(vec![0u16; length + 1]);
        let copied = GetDlgItemTextW(hwnd, field, &mut wide) as usize;
        ensure!(copied == length, "The entry could not be read.");
        Ok(Zeroizing::new(String::from_utf16(&wide[..copied])?))
    }
}

fn validate(user: &str, password: &str, confirmation: &str) -> Result<(), (i32, &'static str)> {
    if user.trim().is_empty() {
        return Err((USERNAME, "Enter a username."));
    }
    if user.trim().len() > 128 {
        return Err((USERNAME, "Use a shorter username."));
    }
    if password.chars().count() < 8 {
        return Err((PASSWORD, "Use at least 8 characters."));
    }
    if password != confirmation {
        return Err((CONFIRM, "The passwords do not match."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_valid_matching_sign_in_can_be_submitted() {
        let short = "🔒".repeat(7);
        let valid = "🔒".repeat(8);
        let field = |user: &str, password: &str, confirmation: &str| {
            validate(user, password, confirmation)
                .err()
                .map(|(field, _)| field)
        };
        assert_eq!(field(" ", &valid, &valid), Some(USERNAME));
        assert_eq!(field(&"a".repeat(129), &valid, &valid), Some(USERNAME));
        assert_eq!(field("user", &short, &short), Some(PASSWORD));
        assert_eq!(field("user", &valid, &short), Some(CONFIRM));
        assert_eq!(field("user", &valid, &valid), None);
    }
}
