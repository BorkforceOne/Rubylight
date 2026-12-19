//! Allowlisted process lifecycle helper for the opt-in `dev_process` MCP tool.
//!
//! Only `butterpollo` and `nightjar` process names are permitted. No shell
//! interpreter is ever spawned.

use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;

/// Allowlisted target processes managed by `dev_process`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedProcess {
    Butterpollo,
    Nightjar,
}

impl ManagedProcess {
    /// Parses a caller-supplied process name strictly against the allowlist.
    pub fn parse_allowlisted(name: &str) -> Result<Self, String> {
        match name.trim().to_ascii_lowercase().as_str() {
            "butterpollo" | "butterpollo.exe" | "rubylight" | "rubylight-host" => {
                Ok(Self::Butterpollo)
            }
            "nightjar" | "nightjar-desktop" | "nightjar-desktop.exe" => Ok(Self::Nightjar),
            other => Err(format!(
                "process '{other}' is not allowlisted; allowed values are: butterpollo, nightjar"
            )),
        }
    }

    /// Canonical executable name launched for this target.
    pub fn executable(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::Butterpollo, false) => "butterpollo",
            (Self::Butterpollo, true) => "butterpollo.exe",
            (Self::Nightjar, false) => "nightjar-desktop",
            (Self::Nightjar, true) => "nightjar-desktop.exe",
        }
    }

    /// Matching process name stems checked during status/stop operations.
    fn match_names(self) -> &'static [&'static str] {
        match self {
            Self::Butterpollo => &["butterpollo", "butterpollo.exe"],
            Self::Nightjar => &["nightjar-desktop", "nightjar-desktop.exe", "nightjar"],
        }
    }
}

/// Action supported by `dev_process`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessAction {
    Status,
    Launch,
    Stop,
    Restart,
    ForceKill,
}

/// Result returned by [`execute_process_action`].
#[derive(Clone, Debug, Serialize)]
pub struct ProcessResult {
    pub process: ManagedProcess,
    pub action: ProcessAction,
    pub running: bool,
    pub pids: Vec<u32>,
    pub detail: String,
}

/// Executes an allowlisted process lifecycle action without invoking any shell.
pub async fn execute_process_action(
    target: ManagedProcess,
    action: ProcessAction,
) -> Result<ProcessResult, String> {
    match action {
        ProcessAction::Status => {
            let pids = find_pids(target);
            Ok(ProcessResult {
                process: target,
                action,
                running: !pids.is_empty(),
                detail: if pids.is_empty() {
                    format!("{} is not running", target.executable())
                } else {
                    format!("{} running (pids: {:?})", target.executable(), pids)
                },
                pids,
            })
        }
        ProcessAction::Launch => {
            let existing = find_pids(target);
            if !existing.is_empty() {
                return Ok(ProcessResult {
                    process: target,
                    action,
                    running: true,
                    pids: existing,
                    detail: format!("{} is already running", target.executable()),
                });
            }
            let pid = launch_process(target)?;
            Ok(ProcessResult {
                process: target,
                action,
                running: true,
                pids: vec![pid],
                detail: format!("launched {} (pid {pid})", target.executable()),
            })
        }
        ProcessAction::Stop => {
            let pids = find_pids(target);
            if pids.is_empty() {
                return Ok(ProcessResult {
                    process: target,
                    action,
                    running: false,
                    pids,
                    detail: format!("{} is already stopped", target.executable()),
                });
            }
            signal_pids(&pids, false)?;
            tokio::time::sleep(Duration::from_millis(250)).await;
            let remaining = find_pids(target);
            Ok(ProcessResult {
                process: target,
                action,
                running: !remaining.is_empty(),
                detail: format!("sent terminate signal to {pids:?}"),
                pids: remaining,
            })
        }
        ProcessAction::ForceKill => {
            let pids = find_pids(target);
            if pids.is_empty() {
                return Ok(ProcessResult {
                    process: target,
                    action,
                    running: false,
                    pids,
                    detail: format!("{} is already stopped", target.executable()),
                });
            }
            signal_pids(&pids, true)?;
            tokio::time::sleep(Duration::from_millis(100)).await;
            let remaining = find_pids(target);
            Ok(ProcessResult {
                process: target,
                action,
                running: !remaining.is_empty(),
                detail: format!("sent force-kill signal to {pids:?}"),
                pids: remaining,
            })
        }
        ProcessAction::Restart => {
            let old = find_pids(target);
            if !old.is_empty() {
                signal_pids(&old, false)?;
                tokio::time::sleep(Duration::from_millis(300)).await;
                let still_alive = find_pids(target);
                if !still_alive.is_empty() {
                    signal_pids(&still_alive, true)?;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
            let pid = launch_process(target)?;
            Ok(ProcessResult {
                process: target,
                action,
                running: true,
                pids: vec![pid],
                detail: format!("restarted {} (pid {pid})", target.executable()),
            })
        }
    }
}

fn launch_process(target: ManagedProcess) -> Result<u32, String> {
    let exe = target.executable();
    let child = std::process::Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("failed to launch '{exe}': {err}"))?;
    Ok(child.id())
}

// Linux /proc scan for allowlisted process names without spawning external commands.
#[cfg(target_os = "linux")]
fn find_pids(target: ManagedProcess) -> Vec<u32> {
    let mut pids = Vec::new();
    let my_pid = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return pids;
    };
    let stems = target.match_names();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        let Ok(pid) = name_str.parse::<u32>() else {
            continue;
        };
        if pid == my_pid {
            continue;
        }
        let comm_path = entry.path().join("comm");
        let matched = std::fs::read_to_string(comm_path)
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .is_some_and(|comm| stems.iter().any(|stem| comm == *stem));
        if matched {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    pids
}

// POSIX kill(2) for graceful SIGTERM or forced SIGKILL on allowlisted PIDs.
#[cfg(unix)]
fn signal_pids(pids: &[u32], force: bool) -> Result<(), String> {
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    for &pid in pids {
        let Ok(raw_pid) = i32::try_from(pid) else {
            continue;
        };
        if raw_pid <= 0 {
            continue;
        }
        // SAFETY: sending SIGTERM/SIGKILL to a validated positive PID has no memory unsafety.
        let rc = unsafe { libc::kill(raw_pid, sig) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::ESRCH) {
                return Err(format!("failed to signal pid {pid}: {err}"));
            }
        }
    }
    Ok(())
}

// macOS pgrep lookup for allowlisted process names without invoking a shell.
#[cfg(target_os = "macos")]
fn find_pids(target: ManagedProcess) -> Vec<u32> {
    let mut pids = Vec::new();
    for &stem in target.match_names() {
        if let Ok(output) = std::process::Command::new("pgrep")
            .arg("-x")
            .arg(stem)
            .output()
            && output.status.success()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Ok(pid) = line.trim().parse::<u32>()
                    && pid != std::process::id()
                {
                    pids.push(pid);
                }
            }
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

// Windows tasklist lookup for allowlisted process names without invoking a shell.
#[cfg(windows)]
fn find_pids(target: ManagedProcess) -> Vec<u32> {
    let mut pids = Vec::new();
    let exe = target.executable();
    if let Ok(output) = std::process::Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {exe}"), "/FO", "CSV", "/NH"])
        .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut cols = line.split(',');
            let _name = cols.next();
            if let Some(pid_col) = cols.next()
                && let Ok(pid) = pid_col.trim().trim_matches('"').parse::<u32>()
                && pid != std::process::id()
            {
                pids.push(pid);
            }
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

// Windows taskkill invocation for allowlisted PIDs without invoking a shell.
#[cfg(windows)]
fn signal_pids(pids: &[u32], force: bool) -> Result<(), String> {
    for &pid in pids {
        let mut cmd = std::process::Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string()]);
        if force {
            cmd.arg("/F");
        }
        let status = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| format!("failed to run taskkill for pid {pid}: {err}"))?;
        if !status.success() {
            return Err(format!("taskkill exited with {status} for pid {pid}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_accepts_known_and_rejects_arbitrary_names() {
        assert_eq!(
            ManagedProcess::parse_allowlisted("butterpollo").unwrap(),
            ManagedProcess::Butterpollo
        );
        assert_eq!(
            ManagedProcess::parse_allowlisted("nightjar-desktop").unwrap(),
            ManagedProcess::Nightjar
        );
        assert_eq!(
            ManagedProcess::parse_allowlisted("NIGHTJAR").unwrap(),
            ManagedProcess::Nightjar
        );
        assert!(ManagedProcess::parse_allowlisted("sh").is_err());
        assert!(ManagedProcess::parse_allowlisted("bash -c id").is_err());
        assert!(ManagedProcess::parse_allowlisted("cmd.exe").is_err());
        assert!(ManagedProcess::parse_allowlisted("notepad.exe").is_err());
    }
}
