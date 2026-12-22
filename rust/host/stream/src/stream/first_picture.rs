//! What brings a stream's first picture out sooner once its display stands, and the log line that
//! says how long each step of the launch took.

use crate::state::{Launch, Session, Shared};
use butterpollo_win_graphics::capture::prepared;

/// Makes the GPU devices the stream will capture and encode with, while the launch goes on to the
/// controllers and the game and the client negotiates. Call it once the display is in place
/// ([`prepared`] says why not before).
pub(crate) fn prepare_gpu(h: &Shared, launch: &Launch, hdr: bool) -> Option<prepared::Preparing> {
    #[cfg(any(test, feature = "test-support"))]
    if h.reconnect_fixture().is_some() {
        return None;
    }
    let output = launch
        .preparation
        .lock()
        .unwrap()
        .as_ref()
        .map(|ready| ready.prepared().display.output())?;
    let config = super::effective_config(h, launch).ok()?;
    let timeline = launch.timeline.clone();
    Some(prepared::prepare(
        &output,
        &config,
        hdr,
        move |began, took| {
            timeline.took("gpu devices", began, took);
        },
    ))
}

/// How long a launch is held for a slow colour conversion. The slowest one recorded took 16 s;
/// clients wait two minutes for the answer to a launch, but only ten seconds for a picture.
const CONVERSION: std::time::Duration = std::time::Duration::from_secs(25);

/// Holds the answer to a launch until the GPU can convert its first picture, where that can take
/// longer than the client waits for one: with Quick Sync, whose conversion runs on D3D11 (#257).
pub(crate) fn wait_for_conversion(
    h: &Shared,
    launch: &Launch,
    preparing: Option<&prepared::Preparing>,
) {
    if let Some(preparing) = preparing.filter(|_| holds_launch(*h.probed_encoder.lock().unwrap())) {
        launch.timeline.step("conversion", || {
            preparing.wait(CONVERSION, &|| h.launch_stopped())
        });
    }
}

/// Whether the encoder the startup check found converts on the device made during the launch.
fn holds_launch(encoder: &str) -> bool {
    encoder == "qsv"
}

/// Lets go of prepared devices when dropped: the stream has its own by then, or ended.
pub(crate) struct ReleaseGpu;
impl Drop for ReleaseGpu {
    fn drop(&mut self) {
        prepared::release();
    }
}

/// Call it when a stream's first picture has left the host: logs the launch's one timing line.
pub fn sent(session: &Session) {
    if let Some((total_ms, steps)) = session.launch.timeline.finish() {
        tracing::info!(
            client = %session.launch.client.name,
            total_ms,
            %steps,
            "first picture timing (ms from the launch request: step=start+duration)"
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_quick_sync_holds_a_launch_for_its_conversion() {
        assert!(super::holds_launch("qsv"));
        for encoder in ["amf", "nvenc", ""] {
            assert!(!super::holds_launch(encoder), "{encoder}");
        }
    }
}
