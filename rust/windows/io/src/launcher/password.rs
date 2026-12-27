//! Local console password recovery. Only an interactive Windows administrator
//! can submit the dialog. The launcher never accepts a password or a profile.
use super::{setup_runs, show};
use crate::{process, service, user_folder, workstation};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_config::config::Config;
use butterpollo_session::{
    paths,
    state::{Credentials, CredentialsChanged, ProfileFiles},
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::ERROR_CANCELLED,
        System::RemoteDesktop::{WTS_CONNECTSTATE_CLASS, WTSActive},
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT},
            Shell::*,
            WindowsAndMessaging::{MB_ICONINFORMATION, SW_SHOWNORMAL},
        },
    },
    core::{HSTRING, PCWSTR, w},
};

mod dialog;

#[derive(Debug, PartialEq)]
pub(super) enum Request {
    Elevate,
    Dialog,
}

pub(super) fn request() -> Result<Option<Request>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // Portable copies have no Start menu entry. Only the ordinary, no-argument
    // launcher responds to Shift. Keyboard state grants no authority.
    // SAFETY: VK_SHIFT is a valid virtual key. No pointers are passed.
    let shift = args.is_empty() && unsafe { GetAsyncKeyState(VK_SHIFT.0.into()) } < 0;
    requested(&args, shift)
}

fn requested(args: &[OsString], shift: bool) -> Result<Option<Request>> {
    match args {
        [] if shift => Ok(Some(Request::Elevate)),
        [flag] if flag == "--reset-password" => Ok(Some(Request::Elevate)),
        [flag] if flag == "--reset-password-dialog" => Ok(Some(Request::Dialog)),
        _ if args
            .iter()
            .any(|a| a == "--reset-password" || a == "--reset-password-dialog") =>
        {
            bail!("Password reset takes no other options.")
        }
        _ => Ok(None),
    }
}

fn local_user() -> Result<()> {
    let session = process::current_session()?;
    ensure!(
        at_console(
            &process::own_sid()?,
            session,
            process::console_session(),
            workstation::query_session_connection(session)?,
            process::session_locked()?,
        ),
        "Sign in to Windows at this PC to reset the Rubylight password."
    );
    ensure!(!setup_runs(), super::SetupRuns);
    Ok(())
}

fn at_console(
    sid: &str,
    session: u32,
    console: u32,
    connection: (WTS_CONNECTSTATE_CLASS, u16),
    locked: bool,
) -> bool {
    workstation::identity::valid_user_sid(sid)
        && !matches!(session, 0 | u32::MAX)
        && session == console
        && connection == (WTSActive, 0)
        && !locked
}

fn administrator() -> Result<()> {
    local_user()?;
    // SAFETY: Tests enabled Administrators membership on this thread. An
    // unprivileged process can pass the dialog flag, never this token check.
    let admin = unsafe { IsUserAnAdmin() }.as_bool();
    ensure!(
        admin && process::elevated()?,
        "Windows administrator approval is required to reset the Rubylight password."
    );
    Ok(())
}

fn elevate() -> Result<()> {
    local_user()?;
    let program = std::env::current_exe()?;
    let file = HSTRING::from(program.as_os_str());
    let folder = HSTRING::from(
        program
            .parent()
            .context("Missing program folder")?
            .as_os_str(),
    );
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: PCWSTR(folder.as_ptr()),
        lpParameters: w!("--reset-password-dialog"),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: The strings live through the synchronous shell call. No process
    // handle is requested. Cancelling Windows' own prompt ends recovery here.
    match unsafe { ShellExecuteExW(&mut launch) } {
        Ok(()) => Ok(()),
        Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
        Err(_) => bail!("Windows could not open password reset. Try again as an administrator."),
    }
}

struct Profile {
    directory: PathBuf,
    portable: Option<user_folder::UserContext>,
}

impl Profile {
    fn open() -> Result<Self> {
        let program = std::env::current_exe()?;
        let package = program.parent().context("Missing program folder")?;
        if service::installed_in(package) {
            // Neither a copied uninstaller nor a caller-supplied environment
            // variable may choose the destination of an elevated write.
            let data = user_folder::known_folder(&FOLDERID_ProgramData, None)?;
            ensure!(
                service::registered_in(package)
                    && paths::data_root().parent().is_some_and(|parent| {
                        parent.as_os_str().eq_ignore_ascii_case(data.as_os_str())
                    }),
                "Windows could not verify this Rubylight installation. Repair it and try again."
            );
            return Ok(Self {
                directory: paths::installed_profile(),
                portable: None,
            });
        }
        // A portable copy can contain user-controlled file names. Read and
        // write as the same desktop user with their ordinary rights only.
        let user = user_folder::UserContext::current().map_err(|_| {
            anyhow::anyhow!(
                "For a portable copy, sign in to Windows as the administrator who runs Rubylight."
            )
        })?;
        let directory = user.run(paths::portable_profile)??;
        if directory != package.join("config") {
            // The portable fallback comes from LOCALAPPDATA. Check it against
            // Windows' own folder for the desktop user before reading a file.
            let local =
                user_folder::known_folder(&FOLDERID_LocalAppData, user.token_arc().as_deref())?;
            ensure!(
                std::env::var_os("LOCALAPPDATA")
                    .is_some_and(|root| root.eq_ignore_ascii_case(local.as_os_str())),
                "Windows could not verify this portable copy's settings folder."
            );
        }
        Ok(Self {
            directory,
            portable: Some(user),
        })
    }

    fn access<T>(&self, work: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
        match &self.portable {
            Some(user) => user.run(|| work(&self.directory))?,
            None => work(&self.directory),
        }
    }

    fn account(&self) -> Result<Credentials> {
        self.access(|directory| {
            let config = Config::load(&directory.join("sunshine.conf"))?;
            let files = ProfileFiles::new(&config, directory);
            Credentials::load(&files.credentials)
        })
        .map_err(|_| anyhow::anyhow!("The Rubylight sign-in could not be read. Check the settings folder and try again."))?
        .context("No console account was found for this copy of Rubylight. Open Rubylight on this PC to set it up.")
    }
}

pub type Save = fn(&Path, Option<&Credentials>, String, &str) -> Result<()>;

pub(super) fn run(request: Request, save: Save) -> Result<()> {
    if request == Request::Elevate {
        return elevate();
    }
    administrator()?;
    let original = Profile::open()?;
    let account = original.account()?;
    let Some(sign_in) = dialog::prompt(account.username.clone())? else {
        return Ok(());
    };

    // An update, a moved portable folder or another password change may have
    // happened while the window was open. Never redirect a pending reset.
    administrator()?;
    let profile = Profile::open()?;
    ensure!(
        profile.directory == original.directory
            && profile.portable.is_some() == original.portable.is_some(),
        "The Rubylight sign-in changed. Open password reset again."
    );
    profile
        .access(|directory| save(directory, Some(&account), sign_in.username, &sign_in.password))
        .map_err(|error| {
            if error.is::<CredentialsChanged>() {
                return anyhow::anyhow!("The Rubylight sign-in changed. Open password reset again.");
            }
            anyhow::anyhow!(
                "The password could not be saved. Check that the Rubylight settings folder is writable and try again."
            )
        })?;
    drop(sign_in.password);
    show(
        "Password reset. Return to Rubylight and sign in with your new password.",
        MB_ICONINFORMATION,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_and_remote_or_locked_desktops_cannot_open_recovery() {
        let user = "S-1-5-21-1000-2000-3000-1001";
        let active = (WTSActive, 0);
        assert!(at_console(user, 1, 1, active, false));
        for service in ["S-1-5-18", "S-1-5-19", "S-1-5-20"] {
            assert!(!at_console(service, 1, 1, active, false));
        }
        assert!(!at_console(user, 0, 0, active, false));
        assert!(!at_console(user, 1, 2, active, false));
        assert!(!at_console(user, 1, 1, (WTSActive, 2), false));
        assert!(!at_console(user, 1, 1, active, true));
    }

    #[test]
    fn reset_switches_accept_no_credentials_or_profile() {
        for flag in ["--reset-password", "--reset-password-dialog"] {
            for other in ["--config-dir", "--import-config", "private-value"] {
                for args in [[flag, other], [other, flag]] {
                    let error = requested(&args.map(OsString::from), true).unwrap_err();
                    assert!(!error.to_string().contains(other));
                }
            }
        }
        assert_eq!(requested(&[], false).unwrap(), None);
        assert_eq!(requested(&[], true).unwrap(), Some(Request::Elevate));
        assert_eq!(
            requested(&["--reset-password".into()], false).unwrap(),
            Some(Request::Elevate)
        );
        assert_eq!(
            requested(&["--config-dir".into(), "portable".into()], true).unwrap(),
            None
        );
    }
}
