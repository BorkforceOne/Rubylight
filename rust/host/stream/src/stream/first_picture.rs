//! What brings a stream's first picture out sooner once its display stands, and the log line that
//! says how long each step of the launch took.

use crate::state::{Launch, Session, Shared};
use butterpollo_win_graphics::capture::prepared;

/// Makes the GPU devices the stream will capture and encode with, while the launch goes on to the
/// controllers and the game and the client negotiates. Call it once the display is in place
/// ([`prepared`] says why not before).
pub(crate) fn prepare_gpu(h: &Shared, launch: &Launch) {
    #[cfg(any(test, feature = "test-support"))]
    if h.reconnect_fixture().is_some() {
        return;
    }
    let Some(output) = launch
        .preparation
        .lock()
        .unwrap()
        .as_ref()
        .map(|ready| ready.prepared().display.output())
    else {
        return;
    };
    let Ok(config) = super::effective_config(h, launch) else {
        return;
    };
    let timeline = launch.timeline.clone();
    prepared::prepare(&output, &config, move |began, took| {
        timeline.took("gpu devices", began, took);
    });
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
