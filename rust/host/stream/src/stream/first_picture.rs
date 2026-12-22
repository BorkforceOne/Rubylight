//! What brings a stream's first picture out sooner once its display stands, and the log line that
//! says how long each step of the launch took.

use crate::state::{Launch, Session, Shared};
use butterpollo_win_graphics::capture::{ahead, prepared};
use std::time::Duration;

/// How long a launch waits for GPU devices older than the display it is about to make. They go as
/// soon as the driver comes back: at once in a normal start, after 16 s at the most in what users
/// recorded. With [`CONVERSION`] this stays below the minute the least patient client, Moonlight
/// on iPhone and iPad, gives a launch.
const OLDER_DEVICES: Duration = Duration::from_secs(20);

/// Waits until no GPU device made ahead of an earlier launch or by the encoder's rehearsal exists
/// ([`ahead`] says why). Call it before a display arrives, after telling those devices to go. It
/// costs nothing when there is none.
pub(crate) fn wait_for_older_devices(h: &Shared, launch: &Launch) {
    older_devices(launch, OLDER_DEVICES, &|| h.launch_stopped());
}

fn older_devices(launch: &Launch, limit: Duration, stop: &dyn Fn() -> bool) {
    let began = std::time::Instant::now();
    let waited = ahead::wait_gone(limit, stop);
    if waited.took.is_zero() && !waited.gave_up {
        return;
    }
    launch
        .timeline
        .took("older gpu devices", began, waited.took);
    let waited_ms = waited.took.as_millis() as u64;
    if waited.gave_up {
        tracing::warn!(
            waited_ms,
            "the graphics driver still holds a device older than this stream's display; the launch goes on, and Desktop Duplication may lose its first picture"
        );
    } else {
        tracing::info!(
            waited_ms,
            "waited for GPU devices older than this stream's display"
        );
    }
}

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

/// How long a launch is held for a slow colour conversion. The slowest one recorded took 16 s.
/// Clients wait a minute or longer for the answer to a launch, but only ten seconds for a picture.
const CONVERSION: Duration = Duration::from_secs(25);

/// Holds the answer to a launch until the GPU can convert its first picture, where that can take
/// longer than the client waits for one: with Quick Sync, whose conversion runs on D3D11 (#257).
pub(crate) fn wait_for_conversion(
    h: &Shared,
    launch: &Launch,
    preparing: Option<&prepared::Preparing>,
) {
    if let Some(preparing) = preparing.filter(|_| holds_launch(*h.probed_encoder.lock().unwrap())) {
        let ready = launch.timeline.step("conversion", || {
            preparing.wait(CONVERSION, &|| h.launch_stopped())
        });
        if !ready {
            tracing::warn!(
                limit_s = CONVERSION.as_secs(),
                "the graphics driver still prepares the colour conversion; the stream starts without waiting longer, and the device may give up before its first picture"
            );
        }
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
    use super::*;
    use crate::state::test_support::Fixture;
    use butterpollo_session::session::Role;

    #[test]
    fn a_launch_waits_for_older_devices_only_while_there_are_any() {
        let fixture = Fixture::new();
        let limit = Duration::from_millis(60);
        let steps = |stop: bool| {
            let launch = fixture.launch(fixture.client(u32::MAX), Role::Stream);
            older_devices(&launch, limit, &|| stop);
            launch.timeline.finish().unwrap().1
        };
        // A normal start neither waits nor mentions it.
        assert_eq!(steps(false), "");
        let _hangs = ahead::early();
        assert!(steps(true).contains("older gpu devices"));
        assert!(steps(false).contains("older gpu devices"));
        // The same driver call holds up no second launch.
        assert_eq!(steps(false), "");
    }

    #[test]
    fn both_waits_together_stay_within_the_least_patient_clients_minute() {
        assert!(OLDER_DEVICES + CONVERSION <= Duration::from_secs(50));
    }

    #[test]
    fn only_quick_sync_holds_a_launch_for_its_conversion() {
        assert!(super::holds_launch("qsv"));
        for encoder in ["amf", "nvenc", ""] {
            assert!(!super::holds_launch(encoder), "{encoder}");
        }
    }
}
