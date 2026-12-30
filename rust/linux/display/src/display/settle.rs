//! A display command can finish before the compositor publishes its new layout.
use super::{Monitor, guard::choose};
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
                && (o.refresh_mhz == 0
                    || mode.refresh_mhz == 0
                    || o.refresh_mhz.abs_diff(mode.refresh_mhz) <= 500)
        })
    })
}

const POLL: Duration = Duration::from_millis(50);
const SAMPLE: Duration = Duration::from_millis(180);

#[derive(Default)]
struct Layout {
    heads: Option<Vec<desktop::Head>>,
    outputs: Option<Vec<desktop::Output>>,
}

impl Layout {
    fn chosen(&self, name: &str, activate: bool) -> Option<desktop::Head> {
        let mut monitors: Vec<_> = self
            .heads
            .as_ref()?
            .iter()
            .filter(|h| h.enabled || (activate && !name.is_empty()))
            .map(Monitor::of)
            .collect();
        monitors.sort_by_key(|m| (!m.primary, m.head.position));
        let head = choose(&monitors, name)?.head;
        published(&head, self.outputs.as_ref()?, activate).then_some(head)
    }

    fn missing(&self, name: &str, activate: bool) -> bool {
        let (Some(heads), Some(outputs)) = (&self.heads, &self.outputs) else {
            return false;
        };
        !name.is_empty()
            && !outputs.iter().any(|o| o.name.eq_ignore_ascii_case(name))
            && !heads.iter().any(|h| {
                Monitor::of(h).matches(name)
                    && (activate || (h.enabled && outputs.iter().any(|o| o.name == h.name)))
            })
    }
}

/// Only a confirmed off or absent connector overrides a working default
/// virtual display. Don't wait for an unresponsive management service here.
pub fn off_before_commands(output: &str, stopped: impl Fn() -> bool) -> bool {
    desktop::sample_until(Instant::now() + SAMPLE, stopped).is_ok_and(|heads| {
        !heads
            .iter()
            .any(|head| head.enabled && Monitor::of(head).matches(output))
    })
}

/// True when launch can prepare the settled layout. Otherwise let the
/// negotiated stream prepare from capture, with a warning to the player.
/// Only a confirmed missing named display refuses the launch.
pub fn after_display_commands(
    output: &str,
    activate: bool,
    stopped: impl Fn() -> bool,
) -> Result<bool> {
    let output = desktop::game_mode::display(output);
    settle(
        output,
        activate,
        stopped,
        Instant::now,
        |until, stop| desktop::sample_until(until, stop),
        |deadline, previous| desktop::wait_outputs_until(deadline, |seen| Some(seen) != previous),
    )
}

fn settle(
    output: &str,
    activate: bool,
    stopped: impl Fn() -> bool,
    clock: impl Fn() -> Instant,
    sample: impl Fn(Instant, &dyn Fn() -> bool) -> Result<Vec<desktop::Head>>,
    wait: impl Fn(Instant, Option<&[desktop::Output]>) -> Result<Option<Vec<desktop::Output>>>,
) -> Result<bool> {
    let automatic = output.is_empty();
    let budget = if automatic {
        Duration::from_millis(1350)
    } else {
        Duration::from_secs(10)
    };
    // A script can return while the old primary is still perfectly usable.
    // Require a longer quiet window for the whole layout in Automatic.
    let quiet = if automatic {
        Duration::from_millis(650)
    } else {
        SAMPLE
    };
    let deadline = clock() + budget;
    let mut previous = Layout::default();
    let mut since = clock();
    loop {
        ensure!(
            !stopped(),
            "The launch was stopped before the game started."
        );
        let now = clock();
        if now >= deadline {
            break;
        }
        let heads = sample(deadline, &stopped).ok();
        let outputs = wait(deadline.min(clock() + POLL), None).ok().flatten();
        ensure!(
            !stopped(),
            "The launch was stopped before the game started."
        );
        let now = clock();
        let current = Layout { heads, outputs };
        if current.heads != previous.heads || current.outputs != previous.outputs {
            since = now;
        }
        previous = current;
        if now >= deadline {
            break;
        }
        if now.duration_since(since) >= quiet
            && let Some(chosen) = previous.chosen(output, activate)
        {
            // Wayland without output management may have no primary at all.
            return Ok(!automatic
                || chosen.primary
                || previous.outputs.as_ref().is_some_and(|o| o.len() == 1));
        }
        let next = deadline.min(now + SAMPLE);
        while clock() < next {
            ensure!(
                !stopped(),
                "The launch was stopped before the game started."
            );
            let until = next.min(clock() + POLL);
            match wait(until, previous.outputs.as_deref()) {
                Ok(Some(changed)) => {
                    // In particular, keep the event at the deadline. Don't
                    // undo a switch just as the named connector appeared.
                    previous.outputs = Some(changed);
                    since = clock();
                    break;
                }
                Ok(None) => (),
                Err(_) => {
                    previous.outputs = None;
                    std::thread::sleep(until.saturating_duration_since(clock()));
                }
            }
        }
    }
    ensure!(
        !stopped(),
        "The launch was stopped before the game started."
    );
    if previous.missing(output, activate) {
        let seen = previous
            .heads
            .iter()
            .flatten()
            .map(|h| {
                if h.enabled {
                    h.name.clone()
                } else {
                    format!("{} (off)", h.name)
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let seen = if seen.is_empty() { "none" } else { &seen };
        bail!(
            "Timed out waiting for display {output} after preparation commands. Displays: {seen}"
        );
    }
    Ok(false)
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
    outputs[0].refresh_mhz = 60_000;
    assert!(!published(&head, &outputs, false));
    outputs[0].refresh_mhz = 119_880;
    assert!(published(&head, &outputs, false));
    outputs[0].mode = (1920, 1080);
    assert!(!published(&head, &outputs, false));
    let missing = Layout {
        heads: Some(vec![head.clone()]),
        outputs: Some(vec![]),
    };
    assert!(missing.missing("HDMI-A-1", false));
    head.enabled = false;
    assert!(!published(&head, &[], false));
    assert!(published(&head, &[], true));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    // Run the real deadline and quiet-window loop against a compositor clock.
    fn switched(name: &str, at: Duration, cancel: Option<Duration>) -> (Result<bool>, Duration) {
        let start = Instant::now();
        let now = Cell::new(start);
        let connector = || {
            if now.get() < start + at {
                "DP-1"
            } else {
                "HDMI-A-1"
            }
        };
        let result = settle(
            name,
            false,
            || cancel.is_some_and(|after| now.get() >= start + after),
            || now.get(),
            |_, _| {
                Ok(vec![desktop::Head {
                    name: connector().into(),
                    enabled: true,
                    mode: Some(desktop::Mode {
                        width: 640,
                        height: 360,
                        refresh_mhz: 60000,
                    }),
                    ..Default::default()
                }])
            },
            |until, previous| {
                if previous.is_some() {
                    let event = start + at;
                    now.set(if now.get() < event {
                        until.min(event)
                    } else {
                        until
                    });
                }
                let output = desktop::Output {
                    name: connector().into(),
                    mode: (640, 360),
                    ..Default::default()
                };
                Ok((previous != Some(std::slice::from_ref(&output))).then_some(vec![output]))
            },
        );
        (result, now.get() - start)
    }

    #[test]
    fn late_named_output_and_deadline_event_are_not_undone() {
        let (ready, elapsed) = switched("HDMI-A-1", Duration::from_secs(8), None);
        assert!(ready.unwrap() && elapsed < Duration::from_secs(9));
        assert!(
            !switched("HDMI-A-1", Duration::from_secs(10), None)
                .0
                .unwrap()
        );
        let (missing, elapsed) = switched("HDMI-A-1", Duration::from_secs(12), None);
        assert_eq!(elapsed, Duration::from_secs(10));
        let message = missing.unwrap_err().to_string();
        assert!(message.contains("HDMI-A-1") && message.contains("DP-1"));
    }

    #[test]
    fn automatic_waits_for_the_new_layout_and_cancel_interrupts_the_wait() {
        let (ready, elapsed) = switched("", Duration::from_millis(450), None);
        assert!(ready.unwrap() && elapsed >= Duration::from_millis(1100));
        let (cancelled, elapsed) = switched("HDMI-A-1", Duration::from_secs(8), Some(POLL));
        assert!(cancelled.is_err());
        assert_eq!(elapsed, POLL);
    }

    #[test]
    fn unrelated_command_without_management_defers_to_capture() {
        let start = Instant::now();
        let now = Cell::new(start);
        let result = settle(
            "",
            false,
            || false,
            || now.get(),
            |_, _| bail!("no management"),
            |until, previous| {
                if previous.is_some() {
                    now.set(until);
                    return Ok(None);
                }
                Ok(Some(vec![desktop::Output {
                    name: "DP-1".into(),
                    ..Default::default()
                }]))
            },
        );
        assert!(!result.unwrap());
        assert!(now.get() - start < Duration::from_secs(2));
    }
}
