//! What macOS' own firewall does to inbound streams.
use anyhow::{Context, Result, ensure};
use std::path::Path;

const TOOL: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";

/// The tool answers these questions without an administrator.
fn ask(arguments: &[&std::ffi::OsStr]) -> Result<String> {
    let output = std::process::Command::new(TOOL)
        .args(arguments)
        .output()
        .context("run socketfilterfw")?;
    ensure!(
        output.status.success(),
        "socketfilterfw ended with {}",
        output.status
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Why the firewall keeps clients out, from the tool's answers for all programs and for the host.
/// `blocks_all` is its "block all incoming connections".
fn problem(state: &str, blocks_all: &str, host: &str) -> Option<&'static str> {
    if state.contains("State = 0") {
        None
    } else if state.contains("State = 2") || blocks_all.contains("set to enabled") {
        Some(
            "The macOS firewall blocks all incoming connections. Turn that off in System Settings > Network > Firewall > Options.",
        )
    } else if host.contains("is blocked") {
        Some(
            "The macOS firewall blocks Rubylight. Allow incoming connections for it in System Settings > Network > Firewall > Options.",
        )
    } else {
        None
    }
}

/// Each reason the firewall keeps clients out. Empty when it is off or lets `program` in, an
/// error when it can't tell.
pub fn problems(program: &Path, _base_port: u16) -> Result<Vec<String>> {
    let state = ask(&["--getglobalstate".as_ref()])?;
    let blocks_all = ask(&["--getblockall".as_ref()])?;
    let host = ask(&["--getappblocked".as_ref(), program.as_os_str()])?;
    Ok(problem(&state, &blocks_all, &host)
        .map(str::to_owned)
        .into_iter()
        .collect())
}
