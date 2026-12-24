//! Updates on Linux: a release package, installed by the distribution's package manager.
//!
//! The host downloads the package as its user and starts `rubylight-update` through polkit, which
//! lets the signed-in user do so without a password (packaging/linux/io.github.ramazankara.rubylight.policy).
//! That program therefore trusts nothing it is given: it asks GitHub itself which package belongs to
//! the release, and installs only that one and only a newer version.
//!
//! SteamOS takes no packages. There the Arch package is unpacked into the home folder, and its
//! `rubylight-home` (packaging/linux/rubylight-home.sh) replaces the copy without root.
use super::{
    Installer, client, failed, installer, release_list, remove_download, report_failed_install,
    verify,
};
use crate::state::Shared;
use anyhow::{Context, Result, bail, ensure};
use butterpollo_session::version::newer;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const FOLDER: &str = "/usr/lib/rubylight";
/// Installs Rubylight, or the newest release over an older one.
const INSTALL_COMMAND: &str = "curl -fsSL https://rubylight.de/install.sh | sh";
/// Why this copy has no in-app updates.
pub(super) const UNSUPPORTED: &str =
    "Install Rubylight from a release package and start its service to use in-app updates";

/// The installed package. Release packages name their format and version in a file beside the
/// program; one built on this PC doesn't, and stays with whoever built it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Deb,
    Rpm,
    Arch,
    /// The Arch package, unpacked into the home folder.
    Home,
}
impl Format {
    pub(super) fn installed() -> Option<Self> {
        Some(Self::with_version()?.0)
    }
    fn with_version() -> Option<(Self, String)> {
        let folder = std::env::current_exe().ok()?.parent()?.to_path_buf();
        let text = std::fs::read_to_string(folder.join("package")).ok()?;
        let (format, version) = text.trim().split_once(' ')?;
        let format = match format {
            "deb" => Self::Deb,
            "rpm" => Self::Rpm,
            "arch" => Self::Arch,
            "home" => Self::Home,
            _ => return None,
        };
        // A system package that somebody unpacked elsewhere is not the installed one.
        (format == Self::Home || folder == Path::new(FOLDER)).then(|| (format, version.to_owned()))
    }
    pub(super) fn asset(self, version: &str) -> String {
        let extension = match self {
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Arch | Self::Home => "pkg.tar.zst",
        };
        format!("rubylight-{version}-linux-x86_64.{extension}")
    }
    /// The package manager's command, which answers its own questions.
    fn command(self, zypper: bool) -> &'static [&'static str] {
        match self {
            Self::Deb => &["apt-get", "install", "-y", "-o", "DPkg::Lock::Timeout=300"],
            Self::Rpm if zypper => &[
                "zypper",
                "--non-interactive",
                "install",
                "--allow-unsigned-rpm",
            ],
            Self::Rpm => &["dnf", "install", "-y"],
            Self::Arch | Self::Home => &["pacman", "-U", "--noconfirm"],
        }
    }
}

/// Whether the system is an image that takes packages only with a restart (Bazzite, Silverblue).
fn image_based() -> bool {
    Path::new("/run/ostree-booted").exists()
}

/// There the installer's command updates it.
pub(super) fn installed_by(_h: &Shared) -> Option<(&'static str, &'static str)> {
    (Format::installed().is_some() && image_based()).then_some(("rpm-ostree", INSTALL_COMMAND))
}

/// A release package that systemd runs, so that the new version starts by itself.
pub(super) fn supported(h: &Shared) -> bool {
    Format::installed().is_some()
        && !image_based()
        && std::env::args_os().any(|argument| argument == "--service-stop-source")
        && butterpollo_win_io::service::default_profile(&h.directory)
}

/// The package manager's folders belong to root, so downloads go to the profile.
pub(super) fn download_folder(h: &Shared) -> Result<PathBuf> {
    Ok(h.directory.clone())
}

/// Hands the downloaded package to whoever installs it and restarts the host into the new version,
/// which ends its streams.
pub(super) fn start(h: &Shared, package: &Path, version: &str, _install_now: bool) -> Result<()> {
    let home = Format::installed() == Some(Format::Home);
    let mut command;
    if home {
        command = Command::new(std::env::current_exe()?.with_file_name("rubylight-home"));
        command.arg("update").arg(package).stdin(Stdio::null());
    } else {
        command = Command::new("pkexec");
        command
            .arg("--disable-internal-agent")
            .arg(Path::new(FOLDER).join("rubylight-update"))
            .arg(version)
            .stdin(File::open(package)?);
    }
    let child = command
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| {
            if home {
                return refusal(None, "").to_string();
            }
            format!("pkexec is missing. Install polkit, or update with: {INSTALL_COMMAND}")
        })?;
    let (h, version) = (h.clone(), version.to_owned());
    let download = package.parent().map(Path::to_path_buf);
    std::thread::spawn(move || {
        let (sender, result) = mpsc::channel();
        std::thread::spawn(move || sender.send(child.wait_with_output()));
        // Longer than `rubylight-update` can take. If it hangs, the next attempt is still possible.
        let result = result.recv_timeout(Duration::from_secs(40 * 60));
        if let Some(download) = &download {
            remove_download(download);
        }
        let error = match result {
            Ok(Ok(done)) if done.status.success() => {
                installed(&h, &version);
                return;
            }
            Ok(Ok(done)) => refusal(done.status.code(), &String::from_utf8_lossy(&done.stderr)),
            Ok(Err(error)) => error.into(),
            Err(_) => refusal(None, ""),
        };
        let reason = format!("{error:#}");
        // Kept, so that no automatic update tries this release again after a restart.
        record(
            &h,
            json!({"version": version, "phase": "failed", "error": reason}),
        );
        failed(&mut h.updates.lock().unwrap(), error);
        report_failed_install(&h, Some(reason));
    });
    Ok(())
}

fn record(h: &Shared, outcome: serde_json::Value) {
    if let Err(error) =
        butterpollo_session::state::write_json(&h.directory.join("update-result.json"), &outcome)
    {
        tracing::warn!("the update's record could not be saved: {error:#}");
    }
}

fn installed(h: &Shared, version: &str) {
    record(h, json!({"version": version, "phase": "installed"}));
    // The new version may bring a new unit, which decides how systemd starts it.
    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status();
    h.request_stop("update_installed", true);
}

/// What `rubylight-update` or pkexec said before it gave up. pkexec's own codes are 126 for a
/// request the user turned down and 127 for one nobody could answer.
fn refusal(code: Option<i32>, output: &str) -> anyhow::Error {
    if matches!(code, Some(126 | 127)) {
        return anyhow::anyhow!(
            "This PC did not allow the update. Sign in on the PC and try again, or update with: {INSTALL_COMMAND}"
        );
    }
    let said: Vec<_> = output
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if said.is_empty() {
        return anyhow::anyhow!(
            "The installation stopped early. Try again, or update with: {INSTALL_COMMAND}"
        );
    }
    anyhow::anyhow!("{}", said[said.len().saturating_sub(4)..].join("\n"))
}

/// `rubylight-update <version>`, as root, with the package on stdin.
pub fn install_as_root(version: &str) -> Result<()> {
    ensure!(
        butterpollo_win_io::process::elevated()?,
        "rubylight-update runs through pkexec"
    );
    let candidate = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(published(version))?;
    // All of it before the lock, so that a caller who never sends it holds up nobody.
    let package = receive(std::io::stdin().lock(), &candidate)?;
    // One at a time, from the look at the installed version to the end of the package manager, which
    // gets the lock as its input: whoever ends this program doesn't let another one in too early.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open("/run/rubylight-update.lock")?;
    lock.try_lock()
        .ok()
        .context("Another update is already running")?;
    // The other package managers wait for each other by themselves. Before the look at the installed
    // version, which the one that holds this lock may be changing.
    let wait = Instant::now() + Duration::from_secs(300);
    while Format::installed() == Some(Format::Arch)
        && Path::new("/var/lib/pacman/db.lck").exists()
        && Instant::now() < wait
    {
        std::thread::sleep(Duration::from_secs(1));
    }
    let (format, installed) =
        Format::with_version().context("this copy is not from a release package")?;
    ensure!(
        format != Format::Home,
        "a copy in the home folder updates without root"
    );
    if !newer(version, &installed) {
        // Somebody installed it meanwhile. The host only has to start again.
        return Ok(());
    }
    let folder = Path::new("/var/cache/rubylight");
    // What an interrupted run left.
    let _ = std::fs::remove_dir_all(folder);
    // With modes of their own: the caller's umask would come along, and nobody may swap the package.
    std::fs::DirBuilder::new().mode(0o755).create(folder)?;
    let path = folder.join(format.asset(version.trim_start_matches('v')));
    let result = File::options()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&path)
        .and_then(|mut file| file.write_all(&package))
        .map_err(Into::into)
        .and_then(|()| run_package_manager(format, &path, lock.try_clone()?));
    let _ = std::fs::remove_dir_all(folder);
    result
}

/// The package of the release `version` as GitHub lists it.
async fn published(version: &str) -> Result<Installer> {
    let releases = release_list(&client(Duration::from_secs(35))?).await?;
    let release = releases
        .iter()
        .find(|release| release["tag_name"] == version && release["draft"] != true)
        .context("GitHub lists no such release")?;
    installer(release)
}

/// Reads the package and checks it. From then on only this program can change it.
fn receive(package: impl Read, candidate: &Installer) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    package.take(candidate.size + 1).read_to_end(&mut bytes)?;
    verify(
        bytes.len() as u64,
        &hex::encode(Sha256::digest(&bytes)),
        candidate,
    )?;
    Ok(bytes)
}

/// In a unit of its own, so that nothing that happens to the host interrupts it half-way.
fn run_package_manager(format: Format, package: &Path, lock: File) -> Result<()> {
    // openSUSE has dnf in its repositories too, but looks after its system with zypper.
    let zypper = std::fs::read_to_string("/etc/os-release")
        .unwrap_or_default()
        .lines()
        .any(|line| line.starts_with("ID") && line.contains("suse"));
    let done = Command::new("systemd-run")
        .args(["--quiet", "--collect", "--wait", "--pipe"])
        .args([
            "--property=RuntimeMaxSec=1800",
            "--setenv=DEBIAN_FRONTEND=noninteractive",
            "--setenv=ZYPP_LOCK_TIMEOUT=300",
        ])
        .args(format.command(zypper))
        .arg(package)
        .stdin(lock)
        .output()
        .context("starting the package manager")?;
    if done.status.success() {
        return Ok(());
    }
    // pacman and dnf explain themselves on either stream.
    bail!(
        "{}{}",
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::release::named_installer;

    #[test]
    fn a_release_offers_each_distribution_its_own_package() {
        assert_eq!(Format::Home.asset("9.1.0"), Format::Arch.asset("9.1.0"));
        let formats = [Format::Deb, Format::Rpm, Format::Arch];
        let asset = |format: Format| {
            let name = format.asset("9.1.0");
            json!({"name": name, "size": 32, "digest": format!("sha256:{}", "ab".repeat(32)),
                "browser_download_url": format!("https://github.com/RamazanKara/Rubylight/releases/download/v9.1.0/{name}")})
        };
        let release = json!({"tag_name": "v9.1.0", "assets": formats.map(asset)});
        for (format, extension) in formats.into_iter().zip([".deb", ".rpm", ".pkg.tar.zst"]) {
            let found = named_installer(&release, |version| vec![format.asset(version)]).unwrap();
            assert!(
                found
                    .url
                    .ends_with(&format!("/rubylight-9.1.0-linux-x86_64{extension}"))
            );
        }
    }

    #[test]
    fn root_installs_only_the_package_github_lists() {
        let candidate = Installer {
            version: "v9.1.0".into(),
            url: String::new(),
            digest: hex::encode(Sha256::digest(b"package")),
            size: 7,
        };
        assert_eq!(receive(&b"package"[..], &candidate).unwrap(), b"package");
        for other in [&b"Package"[..], b"package and more", b"pack"] {
            assert!(receive(other, &candidate).is_err());
        }
    }

    #[test]
    fn a_refused_update_names_the_reason_or_the_way_out() {
        for code in [126, 127] {
            assert!(
                refusal(Some(code), "Error executing command")
                    .to_string()
                    .contains(INSTALL_COMMAND)
            );
        }
        let output = "Reading package lists...\n\nE: 1\nE: 2\nE: 3\nE: 4\n";
        assert_eq!(
            refusal(Some(1), output).to_string(),
            "E: 1\nE: 2\nE: 3\nE: 4"
        );
        assert!(refusal(None, "\n").to_string().contains(INSTALL_COMMAND));
    }
}
