//! Pairing is managed from the web console.
use butterpollo_session::pairing_popup::PopupOutcome;
use std::time::Duration;
pub fn interactive_session() -> bool {
    false
}
pub fn dismiss(_request_id: Option<&str>) {}
pub fn show(
    _request_id: String,
    _device_name: String,
    _source: String,
    _timeout: Duration,
    on_done: impl FnOnce(PopupOutcome) + Send + 'static,
) {
    on_done(PopupOutcome::Cancelled)
}
pub fn supports_approval() -> bool {
    false
}
pub fn run_helper() -> i32 {
    1
}
