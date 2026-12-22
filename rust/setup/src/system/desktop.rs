//! Whose desktop setup shows its windows on. A standard user starts setup with another account's
//! password: setup then runs as that administrator, whose files this desktop's user can't open.
use super::{security::account_name, token_user};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HANDLE},
        System::{
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            RemoteDesktop::{WTS_CURRENT_SESSION, WTS_INFO_CLASS, WTSDomainName, WTSUserName},
        },
    },
    core::{BOOL, PWSTR, s, w},
};

/// The account setup runs as, when someone else is signed in to the desktop it shows on. `None`
/// when they are the same, or when Windows does not say.
pub fn other_account() -> Option<String> {
    // SAFETY: `token_user` passes a valid SID for the duration of the call.
    let own = token_user(|sid| unsafe { account_name(sid) })?;
    let desktop = signed_in()?;
    differs(&own, &desktop).then_some(own)
}
/// Whether two `DOMAIN\name` accounts differ, as Windows compares names.
pub(super) fn differs(own: &str, desktop: &str) -> bool {
    own.to_lowercase() != desktop.to_lowercase()
}
/// `DOMAIN\name` of the user signed in to this process's session.
///
/// `wtsapi32.dll` is loaded from System32 at run time, as in `session_gone`: as an import, a copy
/// planted beside setup.exe would run as administrator.
fn signed_in() -> Option<String> {
    type Query =
        unsafe extern "system" fn(HANDLE, u32, WTS_INFO_CLASS, *mut PWSTR, *mut u32) -> BOOL;
    type FreeMemory = unsafe extern "system" fn(*mut std::ffi::c_void);
    // SAFETY: the signatures are those of wtsapi32.h; each string Windows allocates is copied,
    // then freed once, before the library is.
    unsafe {
        let wtsapi = LoadLibraryExW(w!("wtsapi32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let account = (|| {
            let query = std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(
                GetProcAddress(wtsapi, s!("WTSQuerySessionInformationW"))?,
            );
            let free = std::mem::transmute::<unsafe extern "system" fn() -> isize, FreeMemory>(
                GetProcAddress(wtsapi, s!("WTSFreeMemory"))?,
            );
            let read = |class| {
                let (mut text, mut bytes) = (PWSTR::null(), 0u32);
                if !query(
                    HANDLE::default(),
                    WTS_CURRENT_SESSION,
                    class,
                    &mut text,
                    &mut bytes,
                )
                .as_bool()
                    || text.is_null()
                {
                    return None;
                }
                let value = text.to_string().ok();
                free(text.0.cast());
                value.filter(|value| !value.is_empty())
            };
            let name = read(WTSUserName)?;
            Some(match read(WTSDomainName) {
                Some(domain) => format!("{domain}\\{name}"),
                None => name,
            })
        })();
        let _ = FreeLibrary(wtsapi);
        account
    }
}
