//! Limits a stream's game to the exact refresh rate of the device's display.
//!
//! `butterpollo_media_policy::client_refresh` measures the rate while the device streams. It is
//! kept with the paired device, so that its next stream starts with it.
#[cfg(target_os = "linux")]
use crate::state::{Session, Shared};
#[cfg(target_os = "linux")]
use butterpollo_config::config::Config;
use butterpollo_media_policy::{client_refresh::exact_rate, framegen::Rate, rtsp::Negotiated};
use butterpollo_session::state::Client;
#[cfg(target_os = "linux")]
use std::sync::atomic::Ordering;

/// The measured refresh in millihertz, in the paired device's entry.
const MEASURED: &str = "measured_refresh_mhz";
/// A smaller difference from the rate in use is the measurement's own.
#[cfg(target_os = "linux")]
const CHANGE_MHZ: u32 = 20;

fn measured(client: &Client) -> Option<Rate> {
    let mhz = client.extra.get(MEASURED)?.as_u64()?;
    u32::try_from(mhz).ok().filter(|mhz| *mhz > 0).map(Rate)
}

/// The rate to limit a game to and to derive the virtual display's refresh from: the stream's,
/// made exact for the device's display once that was measured. Linux only: RTSS and the
/// Windows display driver keep the nominal rate until it was tested with them.
pub fn game_rate(client: &Client, stream: &Negotiated) -> Rate {
    exact(
        measured(client).filter(|_| cfg!(target_os = "linux")),
        stream,
    )
}
fn exact(refresh: Option<Rate>, stream: &Negotiated) -> Rate {
    let nominal = Rate(stream.fps_millihz());
    refresh.map_or(nominal, |refresh| exact_rate(nominal, refresh))
}

/// What was measured in this stream, else in an earlier one.
#[cfg(target_os = "linux")]
fn known(s: &Session) -> Option<Rate> {
    match s.measured_refresh_mhz.load(Ordering::Relaxed) {
        0 => measured(&s.launch.client),
        mhz => Some(Rate(mhz)),
    }
}

/// Takes a finished measurement: keeps it with the device and moves the running limit to it.
#[cfg(target_os = "linux")]
pub(super) fn follow(h: &Shared, s: &Session, config: &Config, stream: &Negotiated) {
    let Some(refresh) = s.client_refresh.take() else {
        return;
    };
    let last = known(s);
    if last.is_some_and(|last| last.0.abs_diff(refresh.0) < CHANGE_MHZ) {
        return;
    }
    let (before, rate) = (exact(last, stream), exact(Some(refresh), stream));
    s.measured_refresh_mhz.store(refresh.0, Ordering::Relaxed);
    // The stream waits neither for the disk nor for whoever holds the devices.
    let (host, uuid) = (h.clone(), s.launch.client.uuid.clone());
    std::thread::spawn(move || {
        let mut paired = host.paired.write().unwrap();
        let Some(client) = paired.clients.iter_mut().find(|client| client.uuid == uuid) else {
            return;
        };
        client.extra.insert(MEASURED.into(), refresh.0.into());
        if let Err(error) = paired.save(&host.paired_path) {
            tracing::warn!(error = %format!("{error:#}"), "the device's measured refresh rate could not be saved");
        }
    });
    tracing::info!(
        client = %s.launch.client.name,
        refresh_mhz = refresh.0,
        stream_mhz = stream.fps_millihz(),
        game_mhz = rate.0,
        "measured the device's display refresh rate"
    );
    let policy = {
        let mut policy = s.launch.limiter_policy.lock().unwrap();
        // A limit the user chose, or an app's own, is not the stream's rate and stays.
        let Some(policy) = policy.as_mut().filter(|policy| policy.rate == before) else {
            return;
        };
        policy.rate = rate;
        policy.clone()
    };
    butterpollo_win_io::limiter::retarget_rate(config, &policy, || {});
}

/// Moves the running limit a little, so that the game's pictures are ready just before the
/// device's latch. Only from a measured rate: at the nominal one they pass the latch anyway.
#[cfg(target_os = "linux")]
pub(super) fn steer(s: &Session, stream: &Negotiated) {
    let now = std::time::Instant::now();
    // Ten times a second; nothing else is looked up between.
    if !s.limit_phase.lock().unwrap().due(now) {
        return;
    }
    let Some(refresh) = known(s) else { return };
    let rate = exact(Some(refresh), stream);
    let limited = s
        .launch
        .limiter_policy
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|policy| policy.enabled && policy.rate == rate);
    if !limited {
        return;
    }
    let steered = s.limit_phase.lock().unwrap().take(rate, now);
    if let Some(steered) = steered {
        butterpollo_win_io::limiter::steer(steered);
    }
}
