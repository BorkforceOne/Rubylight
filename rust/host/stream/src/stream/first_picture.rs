//! The log line that says how long each step of a launch took, up to the stream's first picture.

use crate::state::Session;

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
