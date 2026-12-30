//! A quit can return before the outgoing video worker drops its final display lease.
//! Wait on the launch worker only, never on the owner thread that processes releases.
use std::time::{Duration, Instant};

/// A retained game still needs its display. Never take a lease away from a player.
#[cfg(target_os = "macos")]
pub(super) fn game_keeps(h: &crate::state::Shared, id: &str) -> bool {
    h.app_display
        .lock()
        .unwrap()
        .values()
        .any(|(lease, _)| lease.display_identity() == Some(id))
}

#[cfg(target_os = "macos")]
pub(super) fn before_create(
    h: &crate::state::Shared,
    id: &str,
    size: (u32, u32),
    stop: &super::Stop,
) -> anyhow::Result<()> {
    use butterpollo_win_display::display::joinable_mode;
    // Let the owner apply the normal sharing rules immediately, as for a matching mode.
    if game_keeps(h, id) {
        return Ok(());
    }
    let started = Instant::now();
    let waited = wait(
        size,
        || joinable_mode(id).map(|(w, h, _)| (w, h)),
        || stop() || h.stop.load(std::sync::atomic::Ordering::Acquire),
        Duration::from_secs(2),
    )?;
    if waited {
        tracing::info!(
            waited_ms = started.elapsed().as_millis() as u64,
            "waited for the previous virtual display lease"
        );
    }
    Ok(())
}

// The owner publishes the live mode after processing each lease change. No session,
// app or display lock spans a sleep. On timeout acquire() makes the final decision.
fn wait(
    size: (u32, u32),
    mut live: impl FnMut() -> Option<(u32, u32)>,
    stop: impl Fn() -> bool,
    budget: Duration,
) -> anyhow::Result<bool> {
    let deadline = Instant::now() + budget;
    let mut waited = false;
    loop {
        anyhow::ensure!(!stop(), crate::process::LAUNCH_STOPPED);
        if live().is_none_or(|current| current == size) || Instant::now() >= deadline {
            return Ok(waited);
        }
        waited = true;
        std::thread::sleep(
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(10)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SMALL: (u32, u32) = (1280, 720);
    const LARGE: (u32, u32) = (1920, 1080);

    #[test]
    fn only_a_conflicting_live_mode_waits_for_release() {
        for mode in [None, Some(LARGE)] {
            assert!(!wait(LARGE, || mode, || false, Duration::from_secs(2)).unwrap());
        }
        let mut old = Some(SMALL);
        assert!(wait(LARGE, || old.take(), || false, Duration::from_secs(2)).unwrap());
        assert!(old.is_none());
        assert!(!wait(LARGE, || Some(SMALL), || false, Duration::ZERO).unwrap());
    }

    #[test]
    fn host_shutdown_cancels_a_pending_display_wait() {
        let f = crate::state::test_support::Fixture::new();
        let _transition = f.host.launch_transition.lock().unwrap();
        let _launch = f.host.launch_started("player");
        let err = wait(
            LARGE,
            || {
                f.host.stop_launch_for_shutdown();
                Some(SMALL)
            },
            || f.host.launch_stopped(),
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert_eq!(err.to_string(), crate::process::LAUNCH_STOPPED);
    }
}
