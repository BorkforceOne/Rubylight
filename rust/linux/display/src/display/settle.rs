//! A display command can finish before the compositor publishes its new layout.
use super::{Topology, guard::choose};
use anyhow::{Result, bail, ensure};
use rubylight_linux_desktop as desktop;
use std::time::{Duration, Instant};

/// A mode announced on the management connection can reach wl_output or
/// RandR later. A disabled head is ready only when Rubylight will enable it.
fn published(head: &desktop::Head, outputs: &[desktop::Output], can_enable: bool) -> bool {
    if !head.enabled {
        return can_enable;
    }
    head.mode.is_some_and(|mode| {
        outputs.iter().any(|o| {
            o.name == head.name
                && mode.width != 0
                && mode.height != 0
                && o.mode == (mode.width, mode.height)
        })
    })
}

/// Wait for the output seen by display management to reach capture, including
/// the last change of mode, scale or position. Never hold the watch lock over
/// a compositor request. Some management protocols report primary changes only
/// on a fresh query, so check both sides of the quiet interval.
pub fn after_display_commands(
    output: &str,
    can_enable: bool,
    stopped: impl Fn() -> bool,
) -> Result<()> {
    const QUIET: Duration = Duration::from_millis(180);
    let deadline = Instant::now() + Duration::from_secs(4);
    let output = desktop::game_mode::display(output);
    let mut previous = None;
    loop {
        ensure!(
            !stopped(),
            "The launch was stopped before the game started."
        );
        let outputs = desktop::outputs()?;
        let monitors = Topology::query_all().map(|all| all.monitors());
        let target = monitors.as_ref().ok().and_then(|all| {
            let eligible: Vec<_> = all
                .iter()
                .filter(|m| m.head.enabled || (can_enable && !output.is_empty()))
                .cloned()
                .collect();
            let head = choose(&eligible, output)?.head;
            published(&head, &outputs, can_enable).then_some(head)
        });
        if target.is_some() && target == previous && desktop::outputs()? == outputs {
            return Ok(());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left < QUIET {
            let wanted = if output.is_empty() { "primary" } else { output };
            let seen = match monitors {
                Ok(all) if all.is_empty() => "none".into(),
                Ok(all) => all
                    .iter()
                    .map(|m| {
                        if m.head.enabled {
                            m.display_name.clone()
                        } else {
                            format!("{} (off)", m.display_name)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                Err(error) => error.to_string(),
            };
            bail!(
                "Timed out waiting for display {wanted} after preparation commands. Displays: {seen}"
            );
        }
        previous = target;
        if desktop::wait_outputs(QUIET, |now| now != outputs)?.is_some() {
            previous = None;
        }
    }
}

#[test]
fn capture_must_see_the_chosen_connectors_new_mode() {
    let mut head = desktop::Head {
        name: "HDMI-A-1".into(),
        enabled: true,
        mode: Some(desktop::Mode {
            width: 2560,
            height: 1440,
            refresh_mhz: 120000,
        }),
        ..Default::default()
    };
    let mut outputs = [desktop::Output {
        name: "DP-1".into(),
        mode: (2560, 1440),
        ..Default::default()
    }];
    assert!(!published(&head, &outputs, false));
    outputs[0].name.clone_from(&head.name);
    assert!(published(&head, &outputs, false));
    outputs[0].mode = (1920, 1080);
    assert!(!published(&head, &outputs, false));
    head.enabled = false;
    assert!(!published(&head, &[], false));
    assert!(published(&head, &[], true));
}
