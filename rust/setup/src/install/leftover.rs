//! What a running host is busy with, and whether "an app is active" of an 8.0 host is only
//! what a failed Work check left behind.
//!
//! Rubylight 8.0.0 to 8.0.2 keep the note of a Work check whose cleanup failed
//! (`workstation-recovery-v2.json`) and report an active app for as long as it is there: until
//! someone presses Retry cleanup, and with Work turned off even after a restart of Windows. Their
//! answer is the same while a game that nobody streams is still open, so setup goes on only when
//! three other places agree that nothing is. These releases are out and don't change any more;
//! a later host is asked by its answer alone.
use super::side_by_side::{check_idle, conf_text, conf_value, host_count, rust_host_version_in};
use std::path::Path;

/// What a host reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Activity {
    Idle,
    /// A stream or a queued launch, or a host that doesn't say.
    Streaming,
    /// No stream, but a game or Work is still open.
    Open,
}

/// The activity in a serverinfo answer. `nothing_open` is asked only when the active app is all
/// that keeps the host busy.
pub(super) fn activity_in(response: &str, nothing_open: impl FnOnce() -> bool) -> Activity {
    if check_idle(response).is_ok() {
        return Activity::Idle;
    }
    let count = |field| host_count(response, field);
    if count("RustHostSessionCount") != Some(0) || count("RustHostPendingSessionCount") != Some(0) {
        return Activity::Streaming;
    }
    if nothing_open() {
        Activity::Idle
    } else {
        Activity::Open
    }
}

/// Whether nothing is open although the 8.0 host of `profile` reports an active app. Anything
/// that can't be read counts as open. `one_desktop`: Windows has no second signed-in session,
/// which Work's programs would run in.
pub(super) fn nothing_open(
    profile: &Path,
    response: &str,
    web_port: u16,
    one_desktop: impl FnOnce() -> bool,
) -> bool {
    let Some(version) = rust_host_version_in(response).filter(|v| v.starts_with("8.0.")) else {
        return false;
    };
    // There while a game streams or waits for its device to come back.
    if !matches!(profile.join("session.json").try_exists(), Ok(false)) || !one_desktop() {
        return false;
    }
    // A game left open after its session ended is only in the host's log.
    let conf = conf_text(profile);
    let level = conf_value(&conf, "min_log_level").unwrap_or("info");
    let launches_logged = ["0", "1", "2", "verbose", "trace", "debug", "info"]
        .iter()
        .any(|name| level.eq_ignore_ascii_case(name));
    let path = profile.join(conf_value(&conf, "log_path").unwrap_or("logs/butterpollo.log"));
    launches_logged
        && std::fs::read(path)
            .is_ok_and(|log| nothing_launched(&String::from_utf8_lossy(&log), &version, web_port))
}

/// Whether the log of the host that runs now, `version` on `web_port`, names no game since its
/// start. Without that start in the log nothing is known.
fn nothing_launched(log: &str, version: &str, web_port: u16) -> bool {
    const STARTED: &str = "Butterpollo Rust host started";
    let mut starts = log.rmatch_indices(STARTED).map(|(at, _)| at);
    let Some(start) = starts.next() else {
        return false;
    };
    let since = &log[start..];
    let own = format!("{STARTED} version=\"{version}\" web_port={web_port}");
    // A game that the run before left open is taken over before the start is logged.
    let taken_over = &log[starts.next().unwrap_or(0)..];
    since
        .lines()
        .next()
        .is_some_and(|line| line.trim_end() == own)
        && ![
            // Moonlight's and a browser's.
            " session launched",
            "starting the deferred application",
            // The host of this start has ended, or lines are missing.
            "host exiting",
            "--- log ",
        ]
        .iter()
        .any(|text| since.contains(text))
        && !taken_over.contains("a game an earlier host run left running")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What 8.0.2 on gaming-pc answered with only the note left, without the fields setup
    /// doesn't read.
    fn answer(version: &str, counts: [&str; 3]) -> String {
        format!(
            "HTTP/1.1 200 OK\r\n\r\n<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\"><currentgame>0</currentgame><state>SUNSHINE_SERVER_FREE</state><RustHostVersion>{version}</RustHostVersion><RustHostSessionCount>{}</RustHostSessionCount><RustHostPendingSessionCount>{}</RustHostPendingSessionCount><RustHostApplicationActive>{}</RustHostApplicationActive></root>",
            counts[0], counts[1], counts[2]
        )
    }
    const START: &str = "2026-12-22T11:29:58.947233Z  INFO butterpollo::server: Butterpollo Rust host started version=\"8.0.2\" web_port=47990\n";
    const LAUNCH: &str = "2026-12-22T09:12:01.120000Z  INFO butterpollo_stream::nvhttp::launch: Moonlight session launched client=Phone app_id=1 role=Stream\n";
    const EXIT: &str = "2026-12-22T10:00:00.000000Z  INFO butterpollo::server: host exiting reason=\"service_stop\" exit_code=0\n";
    const NOTE: &str = r#"{"version":2,"pending":[{"owner":"rubylight.windows.child.v1","generation":1,"step":"desktop","resource":"supervised-child","previous":false,"desired":true}]}"#;

    fn profile(log: &str) -> tempfile::TempDir {
        let profile = tempfile::tempdir().unwrap();
        std::fs::create_dir(profile.path().join("logs")).unwrap();
        std::fs::write(profile.path().join("logs/butterpollo.log"), log).unwrap();
        std::fs::write(profile.path().join("workstation-recovery-v2.json"), NOTE).unwrap();
        profile
    }
    fn asked(profile: &Path, response: &str, one_desktop: bool) -> Activity {
        activity_in(response, || {
            nothing_open(profile, response, 47990, || one_desktop)
        })
    }

    #[test]
    fn a_note_left_by_a_failed_work_check_of_8_0_does_not_stop_an_update() {
        let left = answer("8.0.2", ["0", "0", "1"]);
        // The game of the run before is over: the host ended, or crashed, and started again.
        for before in [
            "",
            &format!("{START}{LAUNCH}{EXIT}"),
            &format!("{START}{LAUNCH}"),
        ] {
            let profile = profile(&format!("{before}{START}"));
            assert_eq!(
                asked(profile.path(), &left, true),
                Activity::Idle,
                "{before}"
            );
        }
        for version in ["8.0.0", "8.0.1"] {
            let profile = profile(&START.replace("8.0.2", version));
            let left = answer(version, ["0", "0", "1"]);
            assert_eq!(asked(profile.path(), &left, true), Activity::Idle);
        }
    }

    #[test]
    fn a_stream_a_game_and_work_still_stop_it() {
        let left = answer("8.0.2", ["0", "0", "1"]);
        let idle = profile(START);
        // A stream or a launch, whatever else the PC says.
        for counts in [
            ["1", "0", "1"],
            ["0", "1", "1"],
            ["1", "0", "0"],
            ["", "", ""],
        ] {
            let response = answer("8.0.2", counts);
            assert_eq!(
                asked(idle.path(), &response, true),
                Activity::Streaming,
                "{counts:?}"
            );
        }
        // Work is open, or another person is signed in: Windows has a second desktop.
        assert_eq!(asked(idle.path(), &left, false), Activity::Open);
        // The game waits for its device.
        std::fs::write(idle.path().join("session.json"), "{}").unwrap();
        assert_eq!(asked(idle.path(), &left, true), Activity::Open);
        // The session ended and the game stayed open, or it can't be told.
        let deferred = LAUNCH.replace(
            "Moonlight session launched",
            "user signed in; starting the deferred application",
        );
        let taken_over = "INFO x: a game an earlier host run left running with its settings files swapped in is the running app\n";
        for log in [
            format!("{START}{LAUNCH}"),
            format!("{START}{}", LAUNCH.replace("Moonlight", "WebRTC")),
            format!("{START}{deferred}"),
            format!("{taken_over}{START}"),
            format!("{START}{taken_over}"),
            format!(
                "{START}--- log lines dropped: 9 bytes, the file could neither be rotated nor cut back ---\n"
            ),
            format!("{START}{EXIT}"),
            START.replace("47990", "48590"),
            START.replace("47990", "479901"),
            START.replace("8.0.2", "8.0.1"),
            LAUNCH.to_owned(),
            String::new(),
        ] {
            let profile = profile(&log);
            assert_eq!(asked(profile.path(), &left, true), Activity::Open, "{log}");
        }
        // No log, or one without launches.
        let quiet = profile(START);
        std::fs::write(quiet.path().join("sunshine.conf"), "min_log_level = 3\n").unwrap();
        assert_eq!(asked(quiet.path(), &left, true), Activity::Open);
        std::fs::write(quiet.path().join("sunshine.conf"), "min_log_level = info\n").unwrap();
        assert_eq!(asked(quiet.path(), &left, true), Activity::Idle);
        std::fs::write(quiet.path().join("sunshine.conf"), "log_path = other.log\n").unwrap();
        assert_eq!(asked(quiet.path(), &left, true), Activity::Open);
        // Any other host means what it says: before 8.0 there was no Work, and 8.1 tidies up.
        for version in ["7.9.7", "8.1.0", "8.10.0"] {
            let profile = profile(&START.replace("8.0.2", version));
            let response = answer(version, ["0", "0", "1"]);
            assert_eq!(asked(profile.path(), &response, true), Activity::Open);
        }
    }
}
