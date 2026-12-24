//! Steam account selection in this login. The shared policy handles busy clients, the
//! original account's journal and restoration. Only the choice flags in loginusers.vdf change.
use crate::process::{self, Target};
use anyhow::{Context, Result, ensure};
use butterpollo_session::steam::{
    Process, Vdf,
    accounts::{self, switch::Client},
};
use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub fn installation() -> Option<PathBuf> {
    super::roots()
        .into_iter()
        .find(|root| root.join("config/loginusers.vdf").is_file())
}

pub fn user() -> Option<String> {
    process::user_sid()
}

pub fn list(root: &Path) -> Option<String> {
    let bytes = super::read_user_artwork(&root.join("config/loginusers.vdf"), 1024 * 1024)?;
    String::from_utf8(bytes).ok()
}

pub fn automatic() -> String {
    installation()
        .and_then(|root| {
            accounts::accounts(&list(&root)?)
                .ok()?
                .into_iter()
                .find(|account| account.chosen)
                .map(|account| account.login)
        })
        .unwrap_or_default()
}

/// Never infer the running account from a saved sign-in preference. A client with no
/// live status, or a stale pid after a crash, cannot be asked to close.
fn registry() -> Option<Vdf> {
    let home = super::home()?;
    let path = if installation()?.starts_with(home.join(".var/app/com.valvesoftware.Steam")) {
        home.join(".var/app/com.valvesoftware.Steam/.steam/registry.vdf")
    } else {
        home.join(".steam/registry.vdf")
    };
    let bytes = super::read_user_artwork(&path, 4 * 1024 * 1024)?;
    let registry = Vdf::parse(std::str::from_utf8(&bytes).ok()?);
    registry
        .at(&["Registry", "HKCU", "Software", "Valve", "Steam"])
        .or_else(|| registry.at(&["Registry", "Software", "Valve", "Steam"]))
        .cloned()
}

fn number(value: &Vdf) -> Option<u32> {
    let text = value.text()?.trim();
    if let Some(hex) = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("dword:"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        text.parse().ok()
    }
}

pub fn client(processes: &[Process]) -> Client {
    let Some(steam) = processes
        .iter()
        .find(|p| p.name == "steam" && p.started != 0)
    else {
        return if processes
            .iter()
            .any(|p| p.started != 0 && p.name == "steamwebhelper")
        {
            Client::Starting
        } else {
            Client::Closed
        };
    };
    let Some(values) = registry() else {
        return Client::Starting;
    };
    let active = values.get("ActiveProcess");
    if active.and_then(|v| v.get("pid")).and_then(number) != Some(steam.pid) {
        return Client::Starting;
    }
    match active.and_then(|v| v.get("ActiveUser")).and_then(number) {
        Some(0) if processes.iter().any(|p| p.name == "steamwebhelper") => Client::SignedOut,
        Some(id) if id != 0 => Client::SignedIn(id),
        _ => Client::Starting,
    }
}

pub fn game_runs() -> Option<bool> {
    let values = registry()?;
    if number(values.get("RunningAppID")?)? != 0 {
        return Some(true);
    }
    let marked = values
        .get("Apps")?
        .entries()
        .iter()
        .any(|(_, game)| game.get("Running").and_then(number).is_some_and(|n| n != 0));
    (!marked).then_some(false)
}

// Linux has no Windows registry keys to clear. A stale status always stays unknown.
pub fn marks() -> usize {
    0
}
pub fn clear_marks() -> Result<()> {
    Ok(())
}

pub fn ask(root: &Path, argument: &str) -> Result<()> {
    let mut args = vec![];
    let program = if super::home()
        .is_some_and(|home| root.starts_with(home.join(".var/app/com.valvesoftware.Steam")))
    {
        args.extend(["run".into(), "com.valvesoftware.Steam".into()]);
        "flatpak"
    } else {
        "steam"
    };
    args.push(argument.into());
    let path = process::find_program(program).context("Steam's launcher is unavailable")?;
    process::Process::spawn_detached(&path, &args, Target::User { elevated: false })
}

pub fn choose(root: &Path, login: &str, text: &str) -> Result<()> {
    let dir = root.join("config");
    let _hold = process::open_unfollowed(&dir, true)?;
    let old = list(root).context("Steam's account list could not be read")?;
    let user = if login.is_empty() {
        None
    } else {
        let rows = accounts::accounts(&old)
            .ok()
            .context("Steam's account list is damaged")?;
        Some(
            rows.iter()
                .find(|row| row.login == login)
                .context("Steam's accounts changed")?
                .id,
        )
    };
    ensure!(
        accounts::choose(&old, user).as_deref() == Ok(text),
        "Steam's accounts changed"
    );
    let tmp = dir.join(format!("loginusers.rubylight-{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let replace = || -> Result<()> {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        ensure!(
            list(root).as_deref() == Some(&old)
                && matches!(client(&process::session_processes()?), Client::Closed),
            "Steam's accounts changed"
        );
        std::fs::rename(&tmp, dir.join("loginusers.vdf"))?;
        Ok(())
    };
    replace().inspect_err(|_| {
        let _ = std::fs::remove_file(tmp);
    })
}
