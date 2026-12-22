// Copyright (c) 2026 RamazanKara (https://github.com/RamazanKara/Rubylight)
// SPDX-License-Identifier: MIT

//! Who opens the pad: whether it is SYSTEM or an administrator, and in which Windows session.
//!
//! WUDFHost runs as LocalService and may not look into other users' processes, so it asks the
//! caller's own token, which WDF lends it for the length of one callback. A program that
//! forbids that when it opens the device has no identity here, and gets nothing that needs one.

use core::ffi::c_void;
use core::mem::size_of;

use wdk_sys::{PVOID, WDFREQUEST, call_unsafe_wdf_function_binding};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    GetTokenInformation, IsWellKnownSid, PSID, SID_AND_ATTRIBUTES, TOKEN_GROUPS,
    TOKEN_INFORMATION_CLASS, TOKEN_USER, TokenGroups, TokenSessionId, TokenUser,
    WELL_KNOWN_SID_TYPE, WinBuiltinAdministratorsSid, WinLocalSystemSid,
};

use crate::nt_success;

/// `GetCurrentThreadToken()`. It needs no access to the token, unlike opening it, and names none
/// at all when nothing is borrowed, so WUDFHost's own token never passes for the caller's.
const BORROWED: HANDLE = HANDLE(-5isize as *mut c_void);
/// `SE_GROUP_ENABLED`. Missing on the administrators' group of a program that isn't elevated.
const GROUP_ENABLED: u32 = 4;
/// No token's groups take more: 1024 of them at most, with their SIDs.
const MAX_TOKEN_INFORMATION: u32 = 128 * 1024;

#[derive(Clone, Copy)]
pub struct Caller {
    pub privileged: bool,
    pub session: u32,
}

/// The program behind `request`; `None` when Windows doesn't let us know.
pub fn identify(request: WDFREQUEST) -> Option<Caller> {
    let mut caller: Option<Caller> = None;
    // SAFETY: `request` is the live create request; WDF runs the callback before it returns, so
    // `caller` outlives every use of the pointer.
    let status = unsafe {
        call_unsafe_wdf_function_binding!(
            WdfRequestImpersonate,
            request,
            wdk_sys::_SECURITY_IMPERSONATION_LEVEL::SecurityIdentification,
            Some(evt_impersonate),
            (&raw mut caller).cast()
        )
    };
    if nt_success(status) { caller } else { None }
}

unsafe extern "C" fn evt_impersonate(_request: WDFREQUEST, context: PVOID) {
    // SAFETY: `identify` passes a valid `Option<Caller>` that nothing else touches meanwhile.
    unsafe { *context.cast::<Option<Caller>>() = current() };
}

/// The identity this thread has borrowed.
fn current() -> Option<Caller> {
    let mut session = 0u32;
    let mut len = 0u32;
    // SAFETY: `session` has the size passed for `TokenSessionId`, one u32.
    unsafe {
        GetTokenInformation(
            BORROWED,
            TokenSessionId,
            Some((&raw mut session).cast::<c_void>()),
            size_of::<u32>() as u32,
            &mut len,
        )
    }
    .ok()?;
    let user = query(TokenUser)?;
    // SAFETY: Windows filled the buffer with a `TOKEN_USER`, whose SID is in it too.
    let user = unsafe { &*user.as_ptr().cast::<TOKEN_USER>() };
    Some(Caller {
        privileged: is(user.User.Sid, WinLocalSystemSid) || is_administrator()?,
        session,
    })
}

fn is_administrator() -> Option<bool> {
    let groups = query(TokenGroups)?;
    let first = groups.as_ptr().cast::<TOKEN_GROUPS>();
    // SAFETY: Windows filled the buffer with a `TOKEN_GROUPS`: a count, then that many entries,
    // whose SIDs are in the buffer too.
    let groups = unsafe {
        core::slice::from_raw_parts(
            (&raw const (*first).Groups).cast::<SID_AND_ATTRIBUTES>(),
            (*first).GroupCount as usize,
        )
    };
    Some(groups.iter().any(|group| {
        group.Attributes & GROUP_ENABLED != 0 && is(group.Sid, WinBuiltinAdministratorsSid)
    }))
}

fn is(sid: PSID, known: WELL_KNOWN_SID_TYPE) -> bool {
    // SAFETY: `sid` points to a SID Windows wrote into a buffer that is still alive.
    unsafe { IsWellKnownSid(sid, known) }.as_bool()
}

/// One list out of the borrowed token, aligned for any of its structures.
fn query(class: TOKEN_INFORMATION_CLASS) -> Option<Vec<u64>> {
    let mut len = 0u32;
    // SAFETY: without a buffer Windows only says how large it has to be.
    let _ = unsafe { GetTokenInformation(BORROWED, class, None, 0, &mut len) };
    if len == 0 || len > MAX_TOKEN_INFORMATION {
        return None;
    }
    let mut buffer = vec![0u64; (len as usize).div_ceil(size_of::<u64>())];
    // SAFETY: `buffer` has at least `len` bytes.
    unsafe {
        GetTokenInformation(
            BORROWED,
            class,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            len,
            &mut len,
        )
    }
    .ok()?;
    Some(buffer)
}
