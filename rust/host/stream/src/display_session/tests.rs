//! Unit and lifecycle tests for display session preparation, roaming, pause/resume,
//! scaling, layout learning, and crash-restore recovery.
use super::apply::*;
use super::baseline::*;
use super::lifecycle::*;
use super::mode_report::*;
use super::policy::*;
use super::restore::*;
use super::scale::*;
use super::turn::*;
use super::window_target::*;
use super::*;
use crate::state::Launch;
use anyhow::{Context, Result};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{
    display_policy::Arrangement,
    framegen::{Policy, Rate},
    rtsp::Negotiated,
};
use butterpollo_session::session::{Role, Warnings};
use butterpollo_win_io::limiter;
use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

pub(crate) use super::test_support::{
    retained_display, retained_headless, retained_on, retained_physical, test_prepared,
};

thread_local! {
    /// How often this thread held off the watch over a woken display.
    pub(crate) static WAKE_WATCH_HOLDS: Cell<usize> = const { Cell::new(0) };
    /// Makes this thread's streams ones whose layout took up what a stopped watch left.
    pub(crate) static BEGAN_AS_A_MONITOR_WOKE: Cell<bool> = const { Cell::new(false) };
}

#[test]
fn only_a_prep_command_can_hold_the_first_picture_for_a_resize() {
    let old = (2560, 1440, 60_000, false);
    let resized = (1920, 1080, 60_000, false);
    for (ran, ready_after, waits) in [(false, 2, 0), (true, 0, 0), (true, 2, 2), (true, 11, 10)] {
        let mut queries = 0;
        let mut waited = Duration::ZERO;
        let mode = poll_mode_for_resolution(
            (1920, 1080),
            ran,
            || {
                queries += 1;
                Ok(if queries > ready_after { resized } else { old })
            },
            |time| waited += time,
        )
        .unwrap();
        assert_eq!(mode, if waits >= ready_after { resized } else { old });
        assert_eq!(queries, waits + 1);
        assert_eq!(waited, Duration::from_millis(waits * 25));
    }
}

#[test]
fn a_transient_display_query_failure_still_retries_until_the_mode_is_known() {
    let old = (2560, 1440, 60_000, false);
    let mut replies = [Err(anyhow::anyhow!("display busy")), Ok(old)].into_iter();
    let mut waited = Duration::ZERO;
    let mode = poll_mode_for_resolution(
        (1920, 1080),
        false,
        || replies.next().unwrap(),
        |time| waited += time,
    )
    .unwrap();
    assert_eq!(mode, old);
    assert_eq!(waited, Duration::from_millis(25));
}

fn codes(warnings: &Warnings) -> Vec<String> {
    warnings.snapshot().into_iter().map(|w| w.code).collect()
}

mod join_roam;
mod launch_monitor;
mod layouts;
mod mode_selection;
mod recovery_reports;
mod remembered;
mod scale_turn;
