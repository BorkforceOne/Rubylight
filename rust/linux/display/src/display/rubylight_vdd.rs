//! What the host asks of the virtual display driver by name.
use rubylight_linux_vdisplay::{Driver, Features};

/// Whether the installed driver gives the cursor apart from the picture.
pub fn hardware_cursor_supported() -> bool {
    Driver::open().is_ok_and(|driver| driver.info().features.contains(Features::CURSOR))
}

/// Both the compositor and kernel backends can change an owned output's mode in place, except an
/// older KWin.
pub fn second_size_supported() -> bool {
    super::virtual_display_available() && super::virtual_display_only_refresh().is_none()
}
