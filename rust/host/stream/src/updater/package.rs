//! Updates on Linux: a release package, installed by the distribution's package manager.
//!
//! The host downloads the package as its user and starts `rubylight-update` through polkit, which
//! lets the signed-in user do so without a password (packaging/linux/io.github.ramazankara.rubylight.policy).
//! That program therefore trusts nothing it is given: it asks GitHub itself which package belongs to
//! the release, and installs only that one and only a newer version.
use super::{
    Installer, client, failed, hash_installer, installer, release_list, remove_download,
    report_failed_install, verify,
};
use crate::state::Shared;
use anyhow::{Context, Result, bail, ensure};
use butterpollo_session::version::newer;
use serde_json::json;
use std::{
    fs::File,
    io::Read,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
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
}
impl Format {
    pub(super) fn installed() -> Option<Self> {
        Some(Self::with_version()?.0)
    }
    fn with_version() -> Option<(Self, String)> {
        let text = std::fs::read_to_string(Path::new(FOLDER).join("package")).ok()?;
        let (format, version) = text.trim().split_once(' ')?;
        let format = match format {
            "deb" => Self::Deb,
            "rpm" => Self::Rpm,
            "arch" => Self::Arch,
            _ => return None,
        };
        Some((format, version.to_owned()))
    }
    pub(super) fn asset(self, version: &str) -> String {
        let extension = match self {
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Arch => "pkg.tar.zst",
        };
        format!("rubylight-{version}-linux-x86_64.{extension}")
    }
    /// The package manager's command. It answers its own questions and waits for another one's lock.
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
            Self::Arch => &["pacman", "-U", "--noconfirm"],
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
        && std::env::current_exe().is_ok_and(|program| program.starts_with(FOLDER))
        && std::env::args_os().any(|argument| argument == "--service-stop-source")
        && butterpollo_win_io::service::default_profile(&h.directory)
}

/// The package manager's folders belong to root, so downloads go to the profile.
pub(super) fn download_folder(h: &Shared) -> Result<PathBuf> {
    Ok(h.directory.clone())
}

/// Hands the downloaded package to the package manager and restarts the host into the new version,
/// which ends its streams.
pub(super) fn start(h: &Shared, package: &Path, version: &str, _install_now: bool) -> Result<()> {
    let child = Command::new("pkexec")
        .arg("--disable-internal-agent")
        .arg(Path::new(FOLDER).join("rubylight-update"))
        .arg(version)
        .stdin(File::open(package)?)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| {
            format!("pkexec is missing. Install polkit, or update with: {INSTALL_COMMAND}")
        })?;
    let (h, version) = (h.clone(), version.to_owned());
    let download = package.parent().map(Path::to_path_buf);
    std::thread::spawn(move || {
        let result = child.wait_with_output();
        if let Some(download) = &download {
            remove_download(download);
        }
        let error = match result {
            Ok(done) if done.status.success() => {
                installed(&h, &version);
                return;
            }
            Ok(done) => refusal(done.status.code(), &String::from_utf8_lossy(&done.stderr)),
            Err(error) => error.into(),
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
    // One at a time, from the look at the installed version to the end of the package manager, which
    // gets the lock as its input: whoever ends this program doesn't let another one in too early.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open("/run/rubylight-update.lock")?;
    lock.lock()?;
    let (format, installed) =
        Format::with_version().context("this copy is not from a release package")?;
    if !newer(version, &installed) {
        // Somebody installed it meanwhile. The host only has to start again.
        return Ok(());
    }
    let folder = Path::new("/var/cache/rubylight");
    // What an interrupted run left.
    let _ = std::fs::remove_dir_all(folder);
    // With a mode of its own: the caller's umask would come along, and nobody may swap the package.
    std::fs::DirBuilder::new().mode(0o755).create(folder)?;
    let path = folder.join(format.asset(version.trim_start_matches('v')));
    let result = within(Duration::from_secs(120), || {
        receive(std::io::stdin().lock(), &path, &candidate)
    })
    .and_then(|()| run_package_manager(format, &path, lock));
    let _ = std::fs::remove_dir_all(folder);
    result
}

/// Ends the program when `work` takes longer, as with a caller that never sends the package.
fn within<T>(limit: Duration, work: impl FnOnce() -> T) -> T {
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if waiting.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            eprintln!("the package did not arrive in time");
            std::process::exit(1);
        }
    });
    let result = work();
    drop(done);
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

/// Copies the package to `path`, where only root can change it, and checks the copy.
fn receive(package: impl Read, path: &Path, candidate: &Installer) -> Result<()> {
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(path)?;
    std::io::copy(&mut package.take(candidate.size + 1), &mut file)?;
    file.sync_all()?;
    let (size, digest) = hash_installer(path)?;
    verify(size, &digest, candidate)
}

/// In a unit of its own, so that nothing that happens to the host interrupts it half-way.
fn run_package_manager(format: Format, package: &Path, lock: File) -> Result<()> {
    let zypper = !Path::new("/usr/bin/dnf").exists();
    let done = Command::new("systemd-run")
        .args(["--quiet", "--collect", "--wait", "--pipe"])
        .args([
            "--property=RuntimeMaxSec=1800",
            "--setenv=DEBIAN_FRONTEND=noninteractive",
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
    use crate::updater::{release::named_installer, tests::downloads::Temporary};
    use sha2::{Digest, Sha256};

    #[test]
    fn a_release_offers_each_distribution_its_own_package() {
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
        let folder = Temporary::new();
        let candidate = Installer {
            version: "v9.1.0".into(),
            url: String::new(),
            digest: hex::encode(Sha256::digest(b"package")),
            size: 7,
        };
        let copy = |name: &str, bytes: &[u8]| receive(bytes, &folder.0.join(name), &candidate);
        assert!(copy("same", b"package").is_ok());
        assert!(copy("changed", b"Package").is_err());
        assert!(copy("longer", b"package and more").is_err());
        assert!(
            copy("same", b"package").is_err(),
            "a file that is already there"
        );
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
