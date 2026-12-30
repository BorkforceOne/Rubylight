//! No Wi-Fi scan override on macOS.
pub struct WifiStreamingGuard(std::convert::Infallible);
pub fn enter_streaming_mode() -> Option<WifiStreamingGuard> {
    None
}
