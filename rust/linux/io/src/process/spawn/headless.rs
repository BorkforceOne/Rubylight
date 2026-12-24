//! A private gamescope for one app. The compositor stays in the app's job, so stopping a
//! launch ends its display, game and launchers together, even across a disconnect.
use super::{Job, Lifetime, Process};
use crate::process::{
    CommandCancellation, command_arguments, command_target, find_program, gamescope::Reservation,
    inspect::windows_start, words,
};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_media_policy::framegen::Rate;
use butterpollo_session::{library::Launch, state::App};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

const GPU: &str = "Check Vulkan, GPU render-node access and visibility of /dev/dri/card*.";
const PIPEWIRE: &str =
    "Check that PipeWire is running in this login and Gamescope supports PipeWire.";

/// Read only gamescope's startup messages. Bound malformed lines as well as total startup
/// output, then drain the pipe for the compositor's lifetime without logging game output.
fn endpoints(output: &mut impl Read) -> Result<(u32, String), &'static str> {
    let (mut node, mut display) = (None, None);
    let mut remedy = None;
    for line in BufReader::new(output.take(256 * 1024))
        .split(b'\n')
        .map_while(Result::ok)
    {
        let Ok(line) = std::str::from_utf8(&line) else {
            continue;
        };
        // Never forward stderr. A launcher may include account names or its arguments.
        let lower = line.to_ascii_lowercase();
        if ["failed", "error", "not found", "denied", "no such file"]
            .iter()
            .any(|message| lower.contains(message))
        {
            if lower.contains("pipewire") {
                remedy = Some(PIPEWIRE);
            } else if lower.contains("drm")
                || lower.contains("vulkan")
                || lower.contains("/dev/dri")
            {
                remedy = Some(GPU);
            } else if lower.contains("xwayland") {
                remedy = Some("Check that Xwayland is installed and can start in this login.");
            }
        }
        if let Some((_, id)) = line.split_once("stream available on node ID: ") {
            node = id
                .trim()
                .parse()
                .ok()
                .filter(|n| !matches!(*n, 0 | u32::MAX));
        }
        if let Some((_, tail)) = line.split_once("Running compositor on wayland display '")
            && let Some((name, _)) = tail.split_once('\'')
            && !name.is_empty()
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            display = Some(name.to_string());
        }
        if let (Some(node), Some(display)) = (node, &display) {
            return Ok((node, display.clone()));
        }
    }
    Err(remedy.unwrap_or(if display.is_some() { PIPEWIRE } else { GPU }))
}

/// A desktop URI handler would start the game on the user's display. Start the actual
/// launcher inside gamescope instead, and refuse a handoff to an existing store client.
fn game(line: &str, action: Option<&Launch>) -> Result<(PathBuf, Vec<String>, bool)> {
    let line = windows_start(line).unwrap_or(line);
    let target = command_target(line);
    let uri = target.contains("://") || target.starts_with("lutris:");
    let (program, args) = if let Some(action) = action {
        crate::library::command(action, true)?
    } else if uri {
        let (program, mut args) = crate::library::command(
            &Launch::Uri {
                uri: target.to_owned(),
            },
            true,
        )?;
        args.extend(words(command_arguments(line)));
        (program, args)
    } else {
        ("/bin/sh".into(), vec!["-c".to_owned(), line.to_owned()])
    };
    let raw = (action.is_none() && !uri).then(|| words(command_arguments(line)));
    let (binary, arguments) = raw.as_ref().map_or((program.as_path(), &args), |words| {
        (Path::new(target), words)
    });
    let direct = crate::library::target(binary, arguments).context("Missing game command")?;
    ensure!(
        !direct.ends_with(".desktop")
            && !matches!(direct, "gio" | "xdg-open" | "kioclient" | "gtk-launch"),
        "Gamescope needs a direct game command"
    );
    let store = crate::library::store(binary, arguments);
    if let Some(name) = store {
        ensure!(
            !crate::process::session_processes()?
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(name)
                    || name == "steam" && p.name == "steamwebhelper"),
            "Close {name} on the desktop before starting it in gamescope"
        );
    }
    Ok((program, args, store == Some("steam")))
}

impl Process {
    pub fn gamescope_reservation(&self) -> Option<&Reservation> {
        self.gamescope.as_ref()
    }

    pub fn is_gamescope(&self) -> bool {
        self.gamescope.is_some()
    }

    pub fn gamescope(
        app: &App,
        action: Option<&Launch>,
        directory: Option<&Path>,
        environment: &BTreeMap<String, String>,
        cancel: Option<&CommandCancellation>,
    ) -> Result<Self> {
        let reservation = Reservation::pending(app.id())?;
        let (sink, pipewire) = crate::audio_route::game_sink(&reservation)?;
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute() && dir.is_dir())
            .context("Gamescope needs XDG_RUNTIME_DIR")?;
        ensure!(
            crate::runtime_dir()? == runtime.join("rubylight")
                && environment
                    .get("XDG_RUNTIME_DIR")
                    .is_none_or(|dir| Path::new(dir) == runtime),
            "Gamescope needs this login's private XDG_RUNTIME_DIR"
        );
        let gamescope = find_program("gamescope").context("Install gamescope to start this app")?;
        let value = |key| {
            environment
                .get(key)
                .context("Missing gamescope display mode")
        };
        let width: u32 = value("SUNSHINE_CLIENT_WIDTH")?.parse()?;
        let height: u32 = value("SUNSHINE_CLIENT_HEIGHT")?.parse()?;
        let fps = Rate::parse(value("SUNSHINE_CLIENT_FPS")?)?.0.div_ceil(1000);
        ensure!(
            (1..=16384).contains(&width) && (1..=16384).contains(&height) && fps > 0,
            "Invalid gamescope display mode"
        );
        let mode = (width, height, fps);
        // A second vblank gives low-rate games another chance to finish before capture.
        let refresh = if fps <= 60 { fps * 2 } else { fps };
        let (width, height, fps) = (width.to_string(), height.to_string(), fps.to_string());
        let job = Job::gamescope()?;
        let (program, args, steam) = game(&app.cmd, action)?;
        let mut command = Command::new(gamescope);
        command
            .args(["--backend", "headless", "--expose-wayland"])
            .args(["-W", &width, "-H", &height, "-w", &width, "-h", &height])
            .args(["-r", &refresh.to_string(), "--framerate-limit", &fps]);
        if steam {
            command.arg("-e");
        }
        // The game cannot supply messages on the compositor's discovery pipe. Pass every
        // argument literally, including ROM names and imported commands.
        command.args(["--", "/bin/sh", "-c", "exec \"$@\" 2>&1", "rubylight"]);
        // Scope the output to the game, leaving gamescope's video node and the desktop alone.
        command
            .arg("/usr/bin/env")
            .arg(format!("PULSE_SINK={sink}"))
            .arg(format!("PIPEWIRE_NODE={sink}"));
        command.arg(program).args(args);
        for key in ["DXVK_FRAME_RATE", "VKD3D_FRAME_RATE"] {
            if !environment.contains_key(key) && std::env::var_os(key).is_none() {
                command.env(key, &fps);
            }
        }
        let (mut child, (_, _, output)) = Self::start(
            command,
            directory,
            environment,
            Lifetime::Gamescope(job),
            Stdio::null,
        )?;
        let mut output = output.context("Missing gamescope startup pipe")?;
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("gamescope-log".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                let _ = send.send(endpoints(&mut output));
                let _ = std::io::copy(&mut output, &mut std::io::sink());
            })?;
        let deadline = Instant::now() + Duration::from_secs(15);
        let (node, display) = loop {
            ensure!(
                !cancel.is_some_and(CommandCancellation::requested),
                "Gamescope launch cancelled"
            );
            ensure!(
                Instant::now() < deadline,
                "Gamescope did not start in time. {PIPEWIRE}"
            );
            match receive.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(endpoints)) => break endpoints,
                Ok(Err(remedy)) => bail!("Gamescope did not expose a private stream. {remedy}"),
                Err(mpsc::RecvTimeoutError::Timeout) if child.exit_code()?.is_none() => continue,
                _ => bail!("Gamescope exited before the game started. {GPU}"),
            }
        };
        reservation.publish(
            child.handle.try_clone()?,
            pipewire.game_video(node, child.pid)?,
            runtime.join(format!("{display}-ei")),
            mode,
        )?;
        child.gamescope = Some(reservation);
        Ok(child)
    }
}

#[test]
fn gamescope_requires_both_endpoints_on_a_local_display() {
    let mut log =
        &b"stream available on node ID: 37\nRunning compositor on wayland display 'gamescope-1'\n"
            [..];
    assert_eq!(endpoints(&mut log), Ok((37, "gamescope-1".into())));
    let mut bad =
        &b"Running compositor on wayland display '../desk'\nstream available on node ID: 9\n"[..];
    assert_eq!(endpoints(&mut bad), Err(GPU));
    let mut error = &b"PipeWire error: private argument\n"[..];
    assert_eq!(endpoints(&mut error), Err(PIPEWIRE));
}
