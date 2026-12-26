//! Virtual display driver capability queries. CoreGraphics virtual display capabilities.

pub fn hardware_cursor_supported() -> bool {
    false
}

pub fn second_size_supported() -> bool {
    super::virtual_display_available()
}
