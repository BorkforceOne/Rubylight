//! The graphics driver's own frame limit, where RTSS is missing or did not take the stream's cap
//! ([`butterpollo_media_policy::framegen::driver_cap`]).
//!
//! This module says which limit the driver should hold now and keeps what the host reports back.
//! It never touches the driver: the host does, on a thread of its own
//! (`radeon_session::frame_limit`), with the journal and the restore of its other driver
//! settings. The start and the end of a stream therefore never wait for the driver, except for
//! the short [`settle_driver`] before a game starts.
//!
//! The driver's limit does not follow the display ([`super::follow_display`]) or the graphics
//! card's load ([`super::follow_queue_clamp`]): both move the cap several times a minute under a
//! running game, and nothing says that a game which already runs reads the driver's limit again.
use super::{State, state};
use butterpollo_media_policy::framegen::{
    Policy, Rate,
    driver_cap::{Held, Rtss, Standing},
};
use std::{
    sync::{
        Condvar, OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

/// The host's side of the driver's limit.
pub struct Driver {
    /// Whether the host can set it now.
    pub usable: Box<dyn Fn() -> bool + Send + Sync>,
    /// [`driver_wanted`] is another now. Called with the limiter's state locked: it only wakes
    /// the thread that looks.
    pub changed: Box<dyn Fn() + Send + Sync>,
}
static DRIVER: OnceLock<Driver> = OnceLock::new();
/// [`driver_wanted`], 0 for none.
static WANTED: AtomicU32 = AtomicU32::new(0);
/// Told whenever the host reported, and when nothing is wanted from it any more.
static REPORTED: Condvar = Condvar::new();
/// The driver kept a game's start waiting for nothing; the next start does not wait.
static SLOW: AtomicBool = AtomicBool::new(false);

/// Lets the host set the driver's limit. Once per process.
pub fn set_driver(driver: Driver) {
    let _ = DRIVER.set(driver);
}
/// Whether the driver can hold games in RTSS's place now.
pub fn driver_usable() -> bool {
    DRIVER.get().is_some_and(|driver| (driver.usable)())
}
/// The limit the driver should hold now.
pub fn driver_wanted() -> Option<u32> {
    Some(WANTED.load(Ordering::Acquire)).filter(|fps| *fps != 0)
}
/// The host set the driver's limit for `wanted`, or could not. A report about a limit that is no
/// longer wanted says nothing about the one that is.
pub fn report_driver(wanted: u32, standing: Standing) {
    let mut state = state().lock().unwrap();
    state.driver = Some((wanted, standing));
    SLOW.store(false, Ordering::Release);
    REPORTED.notify_all();
}
/// The driver has the user's own limit back.
pub fn driver_released() {
    state().lock().unwrap().driver = None;
}
/// Waits until the driver holds the limit a stream wants from it, at most `limit`. For the start
/// of a game: many read the driver's settings only then, and would run the whole session without
/// the limit. Returns at once where none is wanted, the driver has answered or refused already,
/// or it did not answer the last time either.
pub fn settle_driver(limit: Duration) {
    if driver_wanted().is_none() || SLOW.load(Ordering::Acquire) {
        return;
    }
    let state = state().lock().unwrap();
    let (state, waited) = REPORTED
        .wait_timeout_while(state, limit, |state| waits(state))
        .unwrap();
    if waited.timed_out() && waits(&state) {
        SLOW.store(true, Ordering::Release);
        tracing::warn!(
            waited_ms = limit.as_millis() as u64,
            "the graphics driver has not taken the frame limit yet; the game starts without waiting for it"
        );
    }
}
fn waits(state: &State) -> bool {
    wanted(state).is_some() && standing(state).is_none()
}

fn rtss(state: &State) -> Rtss {
    if state.pending_sign_in.is_some() {
        Rtss::WaitsForSignIn
    } else if state.applying || state.active == "rtss" {
        Rtss::Owns
    } else if state.message.is_empty() {
        Rtss::Missing
    } else {
        Rtss::Failed
    }
}
/// The limit the driver should hold while the limiter stands as `state`.
pub(super) fn wanted(state: &State) -> Option<u32> {
    if state.users == 0 {
        return None;
    }
    state.policy.as_ref()?.driver_fallback(rtss(state))
}
/// What the host reported about [`wanted`], `None` before it did.
pub(super) fn standing(state: &State) -> Option<&Standing> {
    let wanted = wanted(state)?;
    state
        .driver
        .as_ref()
        .filter(|(fps, _)| *fps == wanted)
        .map(|(_, standing)| standing)
}
/// Whether the driver holds games to the cap of the stream that owns the limiter.
pub(super) fn holds(state: &State) -> bool {
    matches!(standing(state), Some(Standing::Holds { .. }))
}
/// Called on every change of the limiter's state.
pub(super) fn sync(state: &State) {
    let now = wanted(state).unwrap_or(0);
    if WANTED.swap(now, Ordering::AcqRel) == now {
        return;
    }
    if now == 0 {
        // A game's start waits for an answer that no longer comes.
        REPORTED.notify_all();
    }
    if let Some(driver) = DRIVER.get() {
        (driver.changed)();
    }
}

/// What holds the games of a stream with `policy`, for the console.
pub fn held(policy: &Policy) -> Held {
    held_in(&state().lock().unwrap(), policy)
}
pub(super) fn held_in(state: &State, policy: &Policy) -> Held {
    if state.applying
        && let Some(owner) = &state.policy
    {
        return Held::by("rtss", owner.rate, "");
    }
    if state.users > 0 && state.active == "rtss" {
        let follow = state.follow.as_ref();
        if follow.is_some_and(|follow| follow.standing_down) {
            return Held::none("display");
        }
        return match follow.and_then(|follow| follow.clamped_rate).or(state.rate) {
            Some(rate) => Held::by("rtss", rate, ""),
            // Lossless Scaling, switched off in mid-stream, took its base rate along: RTSS holds
            // nothing because nothing is asked for.
            None if !policy.enabled => Held::none(""),
            None => Held::none("rtss_failed"),
        };
    }
    if state.users > 0 && state.pending_sign_in.is_some() {
        return Held::none("sign_in");
    }
    if wanted(state).is_some() {
        return match standing(state) {
            Some(Standing::Holds { fps: 0, .. }) => Held::none("own_limit"),
            Some(Standing::Holds { fps, own }) => Held::by(
                "nvidia",
                Rate(fps * 1000),
                match (own, rtss(state)) {
                    (true, _) => "own_limit",
                    (false, Rtss::Failed) => "rtss_failed",
                    (false, _) => "rtss_missing",
                },
            ),
            Some(Standing::Failed(_)) => Held::none("driver_failed"),
            None => Held::none(""),
        };
    }
    Held::none(if policy.enabled && !state.message.is_empty() {
        "rtss_failed"
    } else if policy.enabled || policy.uncapped {
        "not_available"
    } else {
        ""
    })
}

#[cfg(test)]
mod tests;
