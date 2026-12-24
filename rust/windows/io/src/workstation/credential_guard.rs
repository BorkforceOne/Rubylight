//! Whether Credential Guard runs on this PC. It keeps CredSSP from using the
//! current sign-in, which is how Windows opens a child session without asking:
//! <https://learn.microsoft.com/windows/security/identity-protection/credential-guard/considerations-known-issues>.
//! Only read, to explain a refusal. Nothing here changes Windows' protection.

use crate::wmi;
use anyhow::{Context, Result};
use std::time::Duration;

/// `Win32_DeviceGuard.SecurityServicesRunning` names Credential Guard with 1.
const CREDENTIAL_GUARD: u32 = 1;
/// The check that asks has failed already. Its answer must not wait for a slow WMI.
const PATIENCE: Duration = Duration::from_secs(3);

/// `None`: Windows gave no answer in time. That says nothing either way.
pub fn running() -> Option<bool> {
    read()
        .inspect_err(|error| tracing::debug!(%error, "Credential Guard's state is unknown"))
        .ok()
}

fn read() -> Result<bool> {
    wmi::on_com_thread("reading Credential Guard's state", PATIENCE, || {
        let guard = wmi::Wmi::connect(r"root\Microsoft\Windows\DeviceGuard")?;
        let states = guard.query(
            "SELECT SecurityServicesRunning FROM Win32_DeviceGuard",
            None,
        )?;
        let state = states.first().context("no Win32_DeviceGuard")?;
        Ok(named(&wmi::numbers(state, "SecurityServicesRunning")?))
    })
}

fn named(services: &[u32]) -> bool {
    services.contains(&CREDENTIAL_GUARD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_credential_guard_itself_counts() {
        assert!(named(&[1]));
        assert!(named(&[2, 1]));
        // 0: none. 2: memory integrity, which many PCs run without Credential Guard.
        for others in [&[][..], &[0], &[2], &[2, 3, 4]] {
            assert!(!named(others), "{others:?}");
        }
    }

    /// Reads only. What this PC runs is not the test's business, that Windows answers is.
    #[test]
    fn windows_names_its_running_security_services() {
        read().unwrap();
    }
}
