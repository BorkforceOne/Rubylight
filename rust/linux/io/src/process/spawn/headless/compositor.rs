//! Optional Gamescope for a private launch. Only the matching compositor, helper and
//! Vulkan layer understand this combination of fractional refresh, pacing and HDR.
use super::{Command, CommandCancellation, Path, PathBuf, Rate, Result, find_program};
use std::{
    env,
    os::fd::OwnedFd,
    time::{Duration, Instant},
};

/// Capture and input cannot move once published. Count discovery toward the
/// startup window and keep the system launch off this path.
pub(super) fn startup(
    handle: &OwnedFd,
    started: Instant,
    cancel: Option<&CommandCancellation>,
) -> Result<()> {
    while let Some(left) = Duration::from_secs(2).checked_sub(started.elapsed()) {
        anyhow::ensure!(
            !cancel.is_some_and(CommandCancellation::requested),
            "Gamescope launch cancelled"
        );
        anyhow::ensure!(
            !super::super::wait_fd(handle, left.min(Duration::from_millis(50))),
            "rubylight-gamescope exited during startup"
        );
    }
    Ok(())
}

fn package(binary: PathBuf) -> Option<PathBuf> {
    let binary = binary.canonicalize().ok()?;
    let dir = binary.parent()?;
    if !binary.ends_with("lib/rubylight-gamescope/v1/rubylight-gamescope")
        || !dir.join("wsi.json").is_file()
        || !dir.join("wsi.so").is_file()
        || find_program(dir.join("gamescopereaper").to_str()?).is_none()
    {
        return None;
    }
    Some(binary)
}

fn prepend(dir: &Path, key: &str) -> Option<std::ffi::OsString> {
    let current = env::var_os(key);
    env::join_paths(
        std::iter::once(dir.to_owned()).chain(current.iter().flat_map(env::split_paths)),
    )
    .ok()
}

fn private(binary: PathBuf) -> Option<Command> {
    let binary = package(binary)?;
    let dir = binary.parent()?;
    let mut command = Command::new(&binary);
    // Gamescope calls gamescopereaper by name. Its nested game enables the implicit
    // layer. Suppress the distro layer only inside this process tree.
    command
        .env("PATH", prepend(dir, "PATH")?)
        .env(
            "VK_ADD_IMPLICIT_LAYER_PATH",
            prepend(dir, "VK_ADD_IMPLICIT_LAYER_PATH")?,
        )
        .env("DISABLE_GAMESCOPE_WSI", "1");
    Some(command)
}

pub(super) fn launch<T>(
    rate: Rate,
    hdr: bool,
    cancel: Option<&CommandCancellation>,
    attempt: impl FnMut(Command, Option<&Path>) -> Result<T>,
) -> Result<T> {
    let setting = env::var_os("RUBYLIGHT_GAMESCOPE");
    select(
        find_program("gamescope"),
        setting.as_deref(),
        || find_program("rubylight-gamescope"),
        rate,
        hdr,
        cancel,
        attempt,
    )
}

fn select<T>(
    stock: Option<PathBuf>,
    setting: Option<&std::ffi::OsStr>,
    lookup: impl FnOnce() -> Option<PathBuf>,
    rate: Rate,
    hdr: bool,
    cancel: Option<&CommandCancellation>,
    mut attempt: impl FnMut(Command, Option<&Path>) -> Result<T>,
) -> Result<T> {
    if setting != Some("0".as_ref())
        && let Some(binary) = lookup()
    {
        if let Some(mut command) = private(binary) {
            configure(&mut command, rate, true, hdr);
            let dir = Path::new(command.get_program())
                .parent()
                .map(Path::to_owned);
            tracing::info!("Starting rubylight-gamescope for the private game");
            match attempt(command, dir.as_deref()) {
                Ok(value) => return Ok(value),
                Err(error) if cancel.is_some_and(CommandCancellation::requested) => {
                    return Err(error);
                }
                Err(error) if stock.is_none() => {
                    return Err(error.context(
                        "rubylight-gamescope failed and no system Gamescope is installed",
                    ));
                }
                Err(error) => {
                    tracing::warn!(%error, "rubylight-gamescope failed during startup, retrying once with system Gamescope")
                }
            }
        } else {
            tracing::warn!("Incomplete rubylight-gamescope package, using system Gamescope");
        }
    }
    let Some(stock) = stock else {
        anyhow::bail!("Install gamescope to start this app")
    };
    tracing::info!("Starting system Gamescope for the private game");
    let mut command = Command::new(stock);
    configure(&mut command, rate, false, hdr);
    attempt(command, None)
}

fn configure(command: &mut Command, rate: Rate, private: bool, hdr: bool) {
    let fps = rate.0.div_ceil(1000);
    // Stock Gamescope samples on a timer. A second vblank gives low-rate games another
    // chance to finish before capture. The private compositor paints on each commit.
    let refresh = if private {
        command.arg("--adaptive-sync");
        if hdr {
            command.args([
                "--hdr-enabled",
                "--hdr-debug-force-support",
                "--hdr-sdr-content-nits",
                "203",
            ]);
        }
        rate.to_string()
    } else if fps <= 60 {
        (fps * 2).to_string()
    } else {
        fps.to_string()
    };
    command.args(["-r", &refresh, "--framerate-limit", &fps.to_string()]);
}

#[test]
fn gamescope_modes_keep_stock_and_sdr_separate() {
    let args = |mhz, private, hdr| {
        let mut command = Command::new("gamescope");
        configure(&mut command, Rate(mhz), private, hdr);
        command
            .get_args()
            .map(|arg| arg.to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        args(59_940, false, true),
        ["-r", "120", "--framerate-limit", "60"]
    );
    assert_eq!(
        args(120_000, false, false),
        ["-r", "120", "--framerate-limit", "120"]
    );
    assert_eq!(
        args(59_940, true, false),
        ["--adaptive-sync", "-r", "59.940", "--framerate-limit", "60"]
    );
    assert_eq!(
        args(120_000, true, true),
        [
            "--adaptive-sync",
            "--hdr-enabled",
            "--hdr-debug-force-support",
            "--hdr-sdr-content-nits",
            "203",
            "-r",
            "120",
            "--framerate-limit",
            "120"
        ]
    );
}

#[test]
fn gamescope_requires_the_matching_helper_and_layer() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp
        .path()
        .canonicalize()
        .unwrap()
        .join("lib/rubylight-gamescope/v1");
    std::fs::create_dir_all(&dir).unwrap();
    let binary = dir.join("rubylight-gamescope");
    std::fs::write(&binary, []).unwrap();
    for file in ["wsi.json", "wsi.so", "gamescopereaper"] {
        assert!(package(binary.clone()).is_none());
        std::fs::write(dir.join(file), []).unwrap();
    }
    assert!(package(binary.clone()).is_none());
    std::fs::set_permissions(
        dir.join("gamescopereaper"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert_eq!(package(binary.clone()), Some(binary));
}

#[test]
fn installed_package_is_preferred_and_failed_launch_retries_only_once() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp
        .path()
        .canonicalize()
        .unwrap()
        .join("lib/rubylight-gamescope/v1");
    std::fs::create_dir_all(&dir).unwrap();
    for file in [
        "wsi.json",
        "wsi.so",
        "gamescopereaper",
        "rubylight-gamescope",
    ] {
        let path = dir.join(file);
        std::fs::write(&path, "broken executable").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for (setting, fail, expect) in [
        (None, false, vec![true]),
        (Some("0"), false, vec![false]),
        (None, true, vec![true, false]),
    ] {
        let mut calls = Vec::new();
        select(
            (fail || setting.is_some()).then(|| "/bin/true".into()),
            setting.map(AsRef::as_ref),
            || Some(dir.join("rubylight-gamescope")),
            Rate(60_000),
            true,
            None,
            |mut command, layer| {
                calls.push(layer.is_some());
                assert_eq!(
                    command.get_args().any(|a| a == "--hdr-enabled"),
                    layer.is_some()
                );
                if fail {
                    anyhow::ensure!(command.output()?.status.success(), "failed");
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(calls, expect);
    }
}

#[test]
fn early_exit_retries_and_cancellation_does_not() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp
        .path()
        .canonicalize()
        .unwrap()
        .join("lib/rubylight-gamescope/v1");
    std::fs::create_dir_all(&dir).unwrap();
    for file in [
        "wsi.json",
        "wsi.so",
        "gamescopereaper",
        "rubylight-gamescope",
    ] {
        std::fs::copy("/bin/true", dir.join(file)).unwrap();
    }
    for cancelled in [false, true] {
        let cancel = CommandCancellation::new().unwrap();
        let mut calls = Vec::new();
        let result = select(
            Some("/bin/true".into()),
            None,
            || Some(dir.join("rubylight-gamescope")),
            Rate(120_000),
            false,
            Some(&cancel),
            |mut command, layer| {
                assert!(!command.get_args().any(|a| a == "--hdr-enabled"));
                calls.push(layer.is_some());
                if layer.is_some() {
                    let mut child = command.spawn()?;
                    let handle = super::super::pidfd(child.id())?;
                    if cancelled {
                        cancel.cancel()?;
                    }
                    let result = startup(&handle, Instant::now(), Some(&cancel));
                    child.wait()?;
                    result?;
                }
                Ok(())
            },
        );
        assert_eq!(result.is_err(), cancelled);
        assert_eq!(
            calls,
            if cancelled {
                vec![true]
            } else {
                vec![true, false]
            }
        );
    }
}
