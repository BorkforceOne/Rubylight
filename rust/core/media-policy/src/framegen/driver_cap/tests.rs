//! When the driver holds a stream's games, and at which limit.
use super::*;
use crate::encoder_gpu::{AMD_VENDOR, NVIDIA_VENDOR};
use butterpollo_config::config::Config;

const INTEL: u32 = 0x8086;

fn policy(settings: &str, rate: u32, virtual_display: bool, generation: &str) -> Policy {
    let config = Config::parse(settings).unwrap();
    Policy::resolve(&config, Rate(rate), virtual_display, generation, false).unwrap()
}

#[test]
fn a_fraction_becomes_the_nearest_whole_rate() {
    for (rate, fps) in [
        (60_000, Some(60)),
        (59_940, Some(60)),
        (119_880, Some(120)),
        (143_856, Some(144)),
        (120_040, Some(120)),
        (60_001, Some(60)),
        (72_500, Some(73)),
        (500, Some(1)),
        (499, None),
        (1_000_000, Some(1000)),
        (1_023_000, Some(1023)),
        (1_023_499, Some(1023)),
        (1_023_500, None),
        (0, None),
    ] {
        assert_eq!(whole_fps(Rate(rate)), fps, "{rate}");
    }
}

#[test]
fn the_nvidia_driver_holds_games_only_where_they_run_on_its_card() {
    for (nvidia, stream, holds) in [
        // An NVIDIA card, alone or beside another.
        (true, Some(NVIDIA_VENDOR), true),
        // A laptop whose screen is on the Intel card, and one whose display isn't known.
        (true, Some(INTEL), true),
        (true, None, true),
        // The stream was moved to the Radeon card after the host started.
        (true, Some(AMD_VENDOR), false),
        // A Radeon or an Intel card alone: the host controls no NVIDIA driver.
        (false, Some(AMD_VENDOR), false),
        (false, Some(INTEL), false),
        (false, None, false),
    ] {
        assert_eq!(
            nvidia_holds_games(nvidia, stream),
            holds,
            "{nvidia} {stream:?}"
        );
    }
}

#[test]
fn rtss_comes_first_and_the_driver_only_where_it_cannot() {
    let capped = policy("", 60_000, true, "none").with_driver(true);
    assert_eq!(capped.driver_fallback(Rtss::Missing), Some(60));
    assert_eq!(capped.driver_fallback(Rtss::Failed), Some(60));
    assert_eq!(capped.driver_fallback(Rtss::Owns), None);
    assert_eq!(capped.driver_fallback(Rtss::WaitsForSignIn), None);
    // Another maker's card.
    let elsewhere = policy("", 60_000, true, "none");
    assert_eq!(elsewhere.driver_fallback(Rtss::Missing), None);
}

#[test]
fn the_driver_caps_only_streams_rtss_would_have_capped() {
    let fps = |settings: &str, virtual_display| {
        policy(settings, 120_000, virtual_display, "none")
            .with_driver(true)
            .with_provider_available(true)
            .driver_fps()
    };
    assert_eq!(fps("", true), Some(120));
    assert_eq!(fps("", false), None, "a monitor has no automatic cap");
    assert_eq!(fps("frame_limiter_enable=off", true), None);
    assert_eq!(fps("virtual_display_refresh=disabled", true), None);
    // The user's own cap, also on a monitor.
    assert_eq!(fps("frame_limiter_enable=always", false), Some(120));
    let own = "frame_limiter_enable=always\nframe_limiter_fps_limit=72.5";
    assert_eq!(fps(own, false), Some(73));
}

#[test]
fn generated_frames_are_never_halved() {
    // The game generates its frames itself: the cap is what it shows.
    let own = policy("", 120_000, true, "game-provided").with_driver(true);
    assert_eq!(own.driver_fps(), Some(120));
    // Lossless Scaling doubles 60 to 120. Its base rate is RTSS's alone.
    let mut base = policy("", 60_000, true, "none").with_driver(true);
    base.multiplied = true;
    assert!(base.enabled);
    assert_eq!(base.driver_fallback(Rtss::Missing), None);
}

#[test]
fn a_stream_nothing_can_cap_says_so() {
    let left = policy("", 60_000, true, "none").with_provider_available(false);
    assert!(left.uncapped && !left.enabled);
    for held in [
        policy("", 60_000, true, "none").with_provider_available(true),
        policy("", 60_000, false, "none").with_provider_available(false),
        policy("frame_limiter_enable=off", 60_000, true, "none").with_provider_available(false),
        // The user's own cap stays and reports its failure itself.
        policy("frame_limiter_enable=always", 60_000, true, "none").with_provider_available(false),
    ] {
        assert!(!held.uncapped);
    }
}

#[test]
fn the_console_gets_only_what_applies() {
    let json = |held: Held| serde_json::to_string(&held).unwrap();
    assert_eq!(
        json(Held::by("nvidia", Rate(60_000), "rtss_missing")),
        r#"{"by":"nvidia","fps":60.0,"why":"rtss_missing"}"#
    );
    assert_eq!(
        json(Held::by("rtss", Rate(59_940), "")),
        r#"{"by":"rtss","fps":59.94}"#
    );
    assert_eq!(
        json(Held::none("not_available")),
        r#"{"by":"none","why":"not_available"}"#
    );
}
