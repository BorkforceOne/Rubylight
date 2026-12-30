//! Ask loginwindow for a normal, cancellable restart or shutdown (Apple QA1134).
//! Never launch an administrator prompt, force quit an app or alter authorizations.
use anyhow::{Result, ensure};
use std::ffi::c_void;

#[repr(C, packed(2))]
#[derive(Default)]
struct Descriptor {
    kind: u32,
    data: *mut c_void,
}
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn AECreateDesc(kind: u32, data: *const c_void, size: isize, out: &mut Descriptor) -> i16;
    fn AEDisposeDesc(desc: &mut Descriptor) -> i16;
    fn AEDeterminePermissionToAutomateTarget(
        target: &Descriptor,
        class: u32,
        event: u32,
        ask: u8,
    ) -> i32;
    fn AECreateAppleEvent(
        class: u32,
        event: u32,
        target: &Descriptor,
        reply: i16,
        transaction: i32,
        out: &mut Descriptor,
    ) -> i16;
    fn AESendMessage(
        event: &Descriptor,
        reply: *mut Descriptor,
        mode: i32,
        timeout: libc::c_long,
    ) -> i32;
}
impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.data.is_null() {
            // SAFETY: this descriptor owns the storage Apple allocated.
            unsafe { AEDisposeDesc(self) };
        }
    }
}
const CORE: u32 = u32::from_be_bytes(*b"aevt");
const SYSTEM: [u32; 2] = [0, 1];
fn action(restart: bool) -> u32 {
    u32::from_be_bytes(if restart { *b"rest" } else { *b"shut" })
}

fn target(event: u32) -> Result<Descriptor, &'static str> {
    let mut address = Descriptor::default();
    // SAFETY: the two-word ProcessSerialNumber points at loginwindow. The query
    // uses askUserIfNeeded=false, including when a client only requests availability.
    unsafe {
        if AECreateDesc(
            u32::from_be_bytes(*b"psn "),
            SYSTEM.as_ptr().cast(),
            size_of_val(&SYSTEM) as isize,
            &mut address,
        ) != 0
        {
            return Err("The Mac's login service is unavailable");
        }
        if AEDeterminePermissionToAutomateTarget(&address, CORE, event, 0) != 0 {
            return Err(
                "macOS does not allow Rubylight to restart or shut down this Mac without confirmation",
            );
        }
    }
    Ok(address)
}
pub fn power_off_unavailable(restart: bool) -> Option<&'static str> {
    if !crate::process::is_console_session_for_virtual_hid_quiet() {
        return Some("Rubylight needs the active Mac login to restart or shut down");
    }
    target(action(restart)).err()
}
pub fn power_off(restart: bool) -> Result<()> {
    ensure!(
        crate::process::is_console_session_for_virtual_hid_quiet(),
        "Rubylight needs the active Mac login to restart or shut down"
    );
    let id = action(restart);
    let address = target(id).map_err(anyhow::Error::msg)?;
    let mut request = Descriptor::default();
    // SAFETY: both descriptors live through the synchronous send. No reply is
    // expected, so loginwindow can finish quitting this process in its own time.
    unsafe {
        let status = AECreateAppleEvent(CORE, id, &address, -1, 0, &mut request);
        ensure!(
            status == 0,
            "could not prepare Mac power request ({status})"
        );
        let status = AESendMessage(&request, std::ptr::null_mut(), 1 | 16, 60);
        ensure!(status == 0, "macOS refused the power request ({status})");
    }
    Ok(())
}

#[test]
fn loginwindow_events_are_normal_restart_and_shutdown() {
    assert_eq!(action(true), 0x72657374);
    assert_eq!(action(false), 0x73687574);
    assert_eq!(size_of::<Descriptor>(), 12);
}
