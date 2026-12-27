//! Report process startup before accepting the stream, then forward window problems
//! over the same nonblocking, PID-checked pipe. No game paths in the command line.
use super::{Pair, Process, Target};
use crate::{ipc::Pipe, process::CommandCancellation};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const PIPE: &str = r"\\.\pipe\rubylight-two-games-";
const STARTUP: Duration = Duration::from_secs(10);

pub struct Notices(Pipe);

impl Notices {
    pub fn next_message(&self) -> Option<String> {
        let message = self.0.receive::<String>().ok()??;
        butterpollo_session::launch_warning::message(&message)
    }
}

/// The calling job owns the helper. Dropping it on any failed handshake
/// also ends both games. Never wait for window creation or a first frame.
pub fn start(
    program: &std::path::Path,
    pair: &Pair,
    display: &str,
    environment: &BTreeMap<String, String>,
    cancel: Option<&CommandCancellation>,
) -> Result<(Process, Notices)> {
    let (pipe, name) = Pipe::server(PIPE)?;
    let child = Process::spawn(
        program,
        &[
            "--split-games".into(),
            serde_json::to_string(&(std::process::id(), name))?.into(),
        ],
        program.parent(),
        Target::User { elevated: false },
        environment,
        true,
    )?;
    let deadline = Instant::now() + STARTUP;
    let mut sent = false;
    loop {
        if !sent && pipe.connected(child.pid)? {
            pipe.send(&(pair, display))
                .context("Could not send both game paths to the launcher")?;
            sent = true;
        }
        // Check for exit first. A failed launch can write its reason and
        // close between polls, so always drain that last response.
        let closed = child.exit_code()?.is_some();
        if sent && let Some(started) = pipe.receive::<Result<(), String>>()? {
            started.map_err(|message| {
                anyhow::Error::msg(
                    butterpollo_session::launch_warning::message(&message)
                        .unwrap_or_else(|| "The games could not start.".into()),
                )
            })?;
            return Ok((child, Notices(pipe)));
        }
        ensure!(
            !closed,
            "The game launcher closed before starting both games."
        );
        ensure!(
            !cancel.is_some_and(CommandCancellation::requested),
            "The game launch was stopped."
        );
        ensure!(
            Instant::now() < deadline,
            "The game launcher did not respond."
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn run(request: &str) -> Result<()> {
    let (parent, name): (u32, String) = serde_json::from_str(request)?;
    let pipe = Pipe::client(&name, parent, PIPE)?;
    let deadline = Instant::now() + STARTUP;
    let (pair, output) = loop {
        if let Some(request) = pipe.receive::<(Pair, String)>()? {
            break request;
        }
        ensure!(Instant::now() < deadline, "No game pair was received.");
        std::thread::sleep(Duration::from_millis(10));
    };
    let launch = super::prepare(&pair, &output);
    pipe.send(&launch.as_ref().map(|_| ()).map_err(ToString::to_string))?;
    let (games, halves) = launch?;
    super::watch(&pair, &output, games, halves, |text| {
        let _ = pipe.send(&text);
    })
}
