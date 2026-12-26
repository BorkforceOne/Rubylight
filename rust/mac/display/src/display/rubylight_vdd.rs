//! What CoreGraphics' virtual displays can do, asked as of the Windows display driver.

pub fn hardware_cursor_supported() -> bool {
    false
}

pub fn second_size_supported() -> bool {
    super::virtual_display_available()
}
