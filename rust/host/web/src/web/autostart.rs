//! Read and change the installed service's real startup policy, without stopping it.
use anyhow::{Context, Result, ensure};
use butterpollo_stream::state::Shared;
use serde_json::{Value, json};

pub(super) fn handle(host: &Shared, data: Option<&Value>) -> Result<Value> {
    let change = data
        .map(|body| body["enabled"].as_bool().context("expected enabled"))
        .transpose()?;
    let installed = butterpollo_win_io::service::is_installed_host(&host.directory);
    let enabled = if installed { platform(change)? } else { None };
    ensure!(
        change.is_none() || change == enabled,
        "Could not change automatic startup"
    );
    Ok(json!({"enabled": enabled}))
}

#[cfg(windows)]
use butterpollo_win_io::service::autostart as platform;

#[cfg(not(any(windows, target_os = "linux")))]
fn platform(_: Option<bool>) -> Result<Option<bool>> {
    Ok(None)
}

#[cfg(target_os = "linux")]
fn platform(change: Option<bool>) -> Result<Option<bool>> {
    use std::process::Command;
    let run = |action: &str, unit: &str| {
        Command::new("/usr/bin/systemctl")
            .args(["--user", action, unit])
            .output()
    };
    let state = |unit| -> Result<_> {
        let out = run("is-enabled", unit)?;
        Ok(match out.stdout.trim_ascii() {
            b"enabled" => Some(true),
            b"disabled" => Some(false),
            _ => None,
        })
    };
    // A separate boot target can keep this service running before login.
    // Disabling only the desktop unit would then be misleading.
    if run("is-enabled", "rubylight-boot.target")?.status.success() {
        return Ok(None);
    }
    let unit = butterpollo_win_io::service::name();
    let current = state(unit)?;
    if let (Some(old), Some(new)) = (current, change)
        && old != new
    {
        let out = run(if new { "enable" } else { "disable" }, unit)?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        return state(unit);
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_profiles_never_change_the_installed_service() {
        let f = butterpollo_stream::state::test_support::Fixture::new();
        assert_eq!(handle(&f.host, None).unwrap(), json!({"enabled": null}));
        for data in [
            json!({"enabled": false}),
            json!({"enabled": true}),
            json!({}),
        ] {
            assert!(handle(&f.host, Some(&data)).is_err());
        }
    }
}
