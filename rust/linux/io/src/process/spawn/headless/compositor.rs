//! Optional Gamescope for a private launch. Only the matching compositor, helper and
//! Vulkan layer understand this combination of fractional refresh, pacing and HDR.
use super::{
    App, BTreeMap, Command, CommandCancellation, Path, PathBuf, Rate, Result, find_program,
};
use std::{env, ffi::OsString, io::Write, process::ChildStdin, time::Duration};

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

/// The first Vulkan loader release that reads VK_ADD_IMPLICIT_LAYER_PATH.
const LAYER_LOADER: u32 = (1 << 22) | (3 << 12) | 296;

fn loader_warning(version: Option<u32>) -> Option<String> {
    match version {
        Some(version) if version >= LAYER_LOADER => None,
        Some(version) => Some(format!(
            "Vulkan loader {}.{}.{} is older than 1.3.296: games that use the system's loader get no HDR or frame pacing from the Rubylight Gamescope layer",
            version >> 22,
            (version >> 12) & 0x3ff,
            version & 0xfff
        )),
        None => Some(
            "Vulkan loader not found: games that use the system's loader get no HDR or frame pacing from the Rubylight Gamescope layer"
                .into(),
        ),
    }
}

fn loader_version() -> Option<u32> {
    // SAFETY: the loader's vkEnumerateInstanceVersion writes one u32 on success and
    // needs no instance; the library stays loaded through the call.
    unsafe {
        let loader = libloading::Library::new("libvulkan.so.1").ok()?;
        let enumerate: libloading::Symbol<unsafe extern "C" fn(*mut u32) -> i32> =
            loader.get(b"vkEnumerateInstanceVersion\0").ok()?;
        let mut version = 0;
        (enumerate(&mut version) == 0).then_some(version)
    }
}

/// Apply after the game's environment. Gamescope finds its reaper by name and
/// its children need the matching implicit layer instead of the distro copy.
pub(in crate::process::spawn) fn private_environment(
    command: &mut Command,
    dir: &Path,
    extras: &BTreeMap<String, String>,
) -> Result<()> {
    if let Some(warning) = loader_warning(loader_version()) {
        tracing::warn!("{warning}");
    }
    for key in ["PATH", "VK_ADD_IMPLICIT_LAYER_PATH"] {
        let current = value(extras, key);
        let paths =
            std::iter::once(dir.to_owned()).chain(current.iter().flat_map(env::split_paths));
        command.env(key, env::join_paths(paths)?);
    }
    command.env("DISABLE_GAMESCOPE_WSI", "1");
    Ok(())
}

/// Keep game output off the discovery pipe and pass the command literally. The
/// bundled Gamescope and its reaper preserve stdin. EOF without a newline means
/// the host died or rejected this attempt. Only the private attempt can be retried on stock.
pub(super) fn game_command(
    command: &mut Command,
    layer: Option<&Path>,
    extras: &BTreeMap<String, String>,
) {
    let wrapper = if layer.is_some() {
        r#"IFS= read -r _ || exit 1; exec "$@" </dev/null 2>&1"#
    } else {
        r#"exec "$@" 2>&1"#
    };
    command.args(["--", "/bin/sh", "-c", wrapper, "rubylight", "/usr/bin/env"]);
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

pub(super) fn release(
    gate: Option<ChildStdin>,
    cancel: Option<&CommandCancellation>,
) -> Result<()> {
    if let Some(mut gate) = gate {
        anyhow::ensure!(
            !cancel.is_some_and(CommandCancellation::requested),
            "Gamescope launch cancelled"
        );
        gate.write_all(b"\n")?;
    }
    Ok(())
}

/// The setting, unless `RUBYLIGHT_GAMESCOPE` decides: 0 is the system's, any other word Automatic.
fn wants_system(variable: Option<&std::ffi::OsStr>, app: &App) -> bool {
    match variable {
        Some(word) if !word.is_empty() => word == "0",
        _ => app
            .extra
            .get("gamescope-provider")
            .is_some_and(|provider| provider == "system"),
    }
}

pub(super) fn launch<T>(
    app: &App,
    rate: Rate,
    hdr: bool,
    cancel: Option<&CommandCancellation>,
    attempt: impl FnMut(Command, Option<&Path>, Duration) -> Result<T>,
) -> Result<T> {
    let variable = env::var_os("RUBYLIGHT_GAMESCOPE");
    select(
        find_program("gamescope"),
        wants_system(variable.as_deref(), app),
        || find_program("rubylight-gamescope"),
        rate,
        hdr,
        cancel,
        attempt,
    )
}

fn select<T>(
    stock: Option<PathBuf>,
    system: bool,
    lookup: impl FnOnce() -> Option<PathBuf>,
    rate: Rate,
    hdr: bool,
    cancel: Option<&CommandCancellation>,
    mut attempt: impl FnMut(Command, Option<&Path>, Duration) -> Result<T>,
) -> Result<T> {
    if !system && let Some(binary) = lookup() {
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
fn old_vulkan_loaders_warn_that_the_layer_cannot_be_used() {
    let version = |major: u32, minor: u32, patch: u32| (major << 22) | (minor << 12) | patch;
    let warning = loader_warning(Some(version(1, 3, 275))).unwrap();
    assert!(warning.contains("1.3.275"));
    assert!(warning.contains("system's loader"));
    assert!(loader_warning(Some(version(1, 3, 296))).is_none());
    assert!(loader_warning(None).unwrap().contains("system's loader"));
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
shift
exec "$@""#,
        "gamescope",
    ]);
    let extras = [
        ("PATH".into(), "/game/bin:/usr/bin".into()),
        ("VK_ADD_IMPLICIT_LAYER_PATH".into(), "/game/layers".into()),
        ("DISABLE_GAMESCOPE_WSI".into(), "0".into()),
    ]
    .into();
    game_command(&mut command, Some(dir), &extras);
    command.args(["/usr/bin/printenv", "PATH", "VK_ADD_IMPLICIT_LAYER_PATH"]);
    let (_child, (gate, output, _)) = Process::start(
        command,
        None,
        &extras,
        Lifetime::Gamescope(Job::new(false), Some(dir)),
        Stdio::piped,
    )
    .unwrap();
    release(gate, None).unwrap();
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

#[cfg(test)]
fn executable(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(test)]
fn fake_package(root: &Path, script: &str) -> PathBuf {
    let dir = root
        .canonicalize()
        .unwrap()
        .join("lib/rubylight-gamescope/v1");
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["wsi.json", "wsi.so", "gamescopereaper"] {
        executable(&dir.join(file), "");
    }
    let binary = dir.join("rubylight-gamescope");
    executable(&binary, script);
    binary
}

#[test]
fn the_variable_wins_over_the_chosen_gamescope() {
    for (variable, setting, system) in [
        (None, "auto", false),
        (None, "system", true),
        (Some(""), "system", true),
        (Some("0"), "auto", true),
        (Some("1"), "system", false),
    ] {
        let word = variable.map(AsRef::as_ref);
        let mut app = App::desktop();
        assert!(!wants_system(None, &app));
        app.extra
            .insert("gamescope-provider".into(), setting.into());
        assert_eq!(wants_system(word, &app), system, "{variable:?} {setting}");
    }
}

#[test]
fn installed_package_is_preferred_and_failed_launch_retries_only_once() {
    let temp = tempfile::tempdir().unwrap();
    let binary = fake_package(temp.path(), "#!/missing/interpreter\n");
    for (system, fail, expect) in [
        (false, false, vec![true]),
        (true, false, vec![false]),
        (false, true, vec![true, false]),
    ] {
        let mut calls = Vec::new();
        select(
            (fail || system).then(|| "/bin/true".into()),
            system,
            || Some(binary.clone()),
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
    let temp = tempfile::tempdir().unwrap();
    let binary = fake_package(temp.path(), "");
    let cancel = CommandCancellation::new().unwrap();
    let mut calls = 0;
    let result = select(
        Some("/bin/true".into()),
        false,
        || Some(binary.clone()),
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

#[cfg(test)]
const READY: &str = r#"#!/bin/sh
while [ "$1" != -- ]; do shift; done
shift
echo "Running compositor on wayland display 'gamescope-0'" >&2
echo 'Starting Xwayland on :2' >&2
echo 'stream available on node ID: 44' >&2
echo "${0##*/}" >> dispatched
exec "$@"
"#;

#[cfg(test)]
fn run_game(private: &str, expected: &str) {
    use super::{Job, Lifetime, start};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let binary = fake_package(&root, private);
    let stock = root.join("gamescope");
    executable(&stock, READY);
    let (child, gate) = select(
        Some(stock),
        false,
        || Some(binary),
        Rate(60_000),
        false,
        None,
        |mut command, layer, limit| {
            if layer.is_none() {
                assert!(!root.join("marker").exists());
            }
            let extras = BTreeMap::from([("GAME_VAR".into(), "test value".into())]);
            game_command(&mut command, layer, &extras);
            command.args([
                "/bin/sh",
                "-c",
                r#"echo "$1|$2|$GAME_VAR" >> marker; exit 37"#,
                "game",
                "two words",
                "$literal *",
            ]);
            let (child, gate, _) = start(
                command,
                Some(&root),
                &extras,
                Lifetime::Gamescope(Job::new(false), layer),
                limit.min(Duration::from_millis(500)),
                None,
            )?;
            Ok((child, gate))
        },
    )
    .unwrap();
    release(gate, None).unwrap();
    assert_eq!(child.wait(Duration::from_secs(5)).unwrap(), 37);
    assert_eq!(
        std::fs::read_to_string(root.join("dispatched")).unwrap(),
        expected
    );
    assert_eq!(
        std::fs::read_to_string(root.join("marker")).unwrap(),
        "two words|$literal *|test value\n"
    );
}

#[test]
fn missing_endpoints_after_dispatch_only_run_the_game_under_stock() {
    run_game(
        r#"#!/bin/sh
while [ "$1" != -- ]; do shift; done
shift
echo "${0##*/}" >> dispatched
exec "$@"
"#,
        "rubylight-gamescope\ngamescope\n",
    );
}

#[test]
fn a_broken_private_executable_still_starts_the_game_once() {
    run_game("#!/missing/interpreter\n", "gamescope\n");
}

#[test]
fn a_ready_private_launch_preserves_arguments_environment_directory_and_status() {
    run_game(READY, "rubylight-gamescope\n");
}

#[test]
fn losing_the_host_pipe_ends_the_waiting_wrapper_without_running_the_game() {
    use super::{Job, Lifetime, start};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let binary = fake_package(&root, READY);
    let layer = binary.parent();
    let mut command = Command::new(&binary);
    game_command(&mut command, layer, &BTreeMap::new());
    command.args(["/bin/sh", "-c", "echo started > marker"]);
    let (child, gate, _) = start(
        command,
        Some(&root),
        &BTreeMap::new(),
        Lifetime::Gamescope(Job::new(false), layer),
        Duration::from_secs(5),
        None,
    )
    .unwrap();
    drop(gate);
    assert_eq!(child.wait(Duration::from_secs(5)).unwrap(), 1);
    assert!(!root.join("marker").exists());
    assert_eq!(child.active_processes().unwrap(), 0);
}
