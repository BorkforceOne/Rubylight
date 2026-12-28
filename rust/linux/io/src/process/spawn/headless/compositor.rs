//! Optional Gamescope for a private launch. Only the matching compositor, helper and
//! Vulkan layer understand this combination of fractional refresh, pacing and HDR.
use super::{BTreeMap, Command, CommandCancellation, Path, PathBuf, Rate, Result, find_program};
use std::{env, ffi::OsString, time::Duration};

/// How long a compositor may take until it names its picture and its display.
const START: Duration = Duration::from_secs(15);
/// The same for the private one while the system's can take over, should it hang.
const START_BEFORE_STOCK: Duration = Duration::from_secs(6);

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

fn private(binary: PathBuf) -> Option<Command> {
    let binary = package(binary)?;
    // A directory containing a colon cannot be a search path entry.
    env::join_paths([binary.parent()?]).ok()?;
    Some(Command::new(binary))
}

fn value(extras: &BTreeMap<String, String>, key: &str) -> Option<OsString> {
    extras
        .get(key)
        .map(OsString::from)
        .or_else(|| env::var_os(key))
}

/// Apply after the game's environment. Gamescope finds its reaper by name and
/// its children need the matching implicit layer instead of the distro copy.
pub(in crate::process::spawn) fn private_environment(
    command: &mut Command,
    dir: &Path,
    extras: &BTreeMap<String, String>,
) -> Result<()> {
    for key in ["PATH", "VK_ADD_IMPLICIT_LAYER_PATH"] {
        let current = value(extras, key);
        let paths =
            std::iter::once(dir.to_owned()).chain(current.iter().flat_map(env::split_paths));
        command.env(key, env::join_paths(paths)?);
    }
    command.env("DISABLE_GAMESCOPE_WSI", "1");
    Ok(())
}

pub(super) fn game_env(
    command: &mut Command,
    layer: Option<&Path>,
    extras: &BTreeMap<String, String>,
) {
    command.arg("/usr/bin/env");
    // Only the reaper needs the private bin directory. Keep the layer for the game.
    if layer.is_some() {
        if let Some(path) = value(extras, "PATH") {
            let mut assignment = OsString::from("PATH=");
            assignment.push(path);
            command.arg(assignment);
        } else {
            command.args(["-u", "PATH"]);
        }
    }
}

pub(super) fn launch<T>(
    rate: Rate,
    hdr: bool,
    cancel: Option<&CommandCancellation>,
    attempt: impl FnMut(Command, Option<&Path>, Duration) -> Result<T>,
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
    mut attempt: impl FnMut(Command, Option<&Path>, Duration) -> Result<T>,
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
            let limit = if stock.is_some() {
                START_BEFORE_STOCK
            } else {
                START
            };
            match attempt(command, dir.as_deref(), limit) {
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
    attempt(command, None, START)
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
fn private_gamescope_and_game_receive_their_own_paths() {
    use super::{Job, Lifetime, Process, Read, Stdio};
    let dir = Path::new("/private");
    let mut command = Command::new("/bin/sh");
    command.args([
        "-c",
        r#"echo "$PATH"
echo "$VK_ADD_IMPLICIT_LAYER_PATH"
echo "$DISABLE_GAMESCOPE_WSI"
exec "$@""#,
        "gamescope",
    ]);
    let extras = [
        ("PATH".into(), "/game/bin:/usr/bin".into()),
        ("VK_ADD_IMPLICIT_LAYER_PATH".into(), "/game/layers".into()),
        ("DISABLE_GAMESCOPE_WSI".into(), "0".into()),
    ]
    .into();
    game_env(&mut command, Some(dir), &extras);
    command.args(["/usr/bin/printenv", "PATH", "VK_ADD_IMPLICIT_LAYER_PATH"]);
    let (_child, (_, output, _)) = Process::start(
        command,
        None,
        &extras,
        Lifetime::Gamescope(Job::new(false), Some(dir)),
        Stdio::piped,
    )
    .unwrap();
    let mut actual = String::new();
    output.unwrap().read_to_string(&mut actual).unwrap();
    let dir = dir.display();
    assert_eq!(
        actual,
        format!(
            "{dir}:/game/bin:/usr/bin\n{dir}:/game/layers\n1\n/game/bin:/usr/bin\n{dir}:/game/layers\n"
        )
    );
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
            |mut command, layer, limit| {
                calls.push(layer.is_some());
                let first_of_two = fail && layer.is_some();
                assert_eq!(
                    limit,
                    if first_of_two {
                        START_BEFORE_STOCK
                    } else {
                        START
                    }
                );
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
fn a_cancelled_launch_is_not_tried_again() {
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
        std::fs::write(&path, []).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let cancel = CommandCancellation::new().unwrap();
    let mut calls = 0;
    let result = select(
        Some("/bin/true".into()),
        None,
        || Some(dir.join("rubylight-gamescope")),
        Rate(120_000),
        false,
        Some(&cancel),
        |_, _, _| -> Result<()> {
            calls += 1;
            cancel.cancel()?;
            anyhow::bail!("cancelled")
        },
    );
    assert!(result.is_err());
    assert_eq!(calls, 1);
}
