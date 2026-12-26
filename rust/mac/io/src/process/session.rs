//! The user, account and login session the host streams.
use anyhow::Result;

#[path = "../../../../linux/io/src/process/session/user.rs"]
mod user;
pub use user::*;

const SYSTEM: &str = "macOS";

pub fn session_locked() -> Result<bool> {
    super::seat::locked()
}
/// [`current_session`] for a process of this user, 0 for any other user's.
pub fn process_session(pid: u32) -> Result<u32> {
    let owner =
        super::inspect::owner(pid).ok_or_else(|| std::io::Error::from_raw_os_error(libc::ESRCH))?;
    Ok(if owner == uid() { SESSION } else { 0 })
}
pub fn ensure_streaming_session() -> Result<()> {
    anyhow::ensure!(
        !super::console_moved_on(),
        "another user is using this Mac's screen"
    );
    // A launch is the one moment somebody waits for the picture, so this is where macOS may ask.
    // It asks once per program; afterwards the message has to lead to the setting.
    let screen = crate::permission::screen_recording();
    if !crate::permission::post_events() {
        crate::permission::request_post_events();
    }
    if !screen {
        crate::permission::request_screen_recording();
    }
    anyhow::ensure!(screen, "{}", crate::permission::SCREEN_RECORDING);
    Ok(())
}
