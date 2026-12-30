//! Typed game launches, distinguishing a persistent store from the game's own process.
use crate::process::{Process, Target, bundle_program, words};
use anyhow::{Context, Result, ensure};
use butterpollo_session::library::Launch;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Store clients can start games outside our job. Their install folder is useful for
/// finding the new game only when it does not also hold the desktop's shared programs.
pub fn game_folder(folder: &str) -> Option<String> {
    let path = Path::new(folder);
    if !path.is_absolute() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    if !path.is_dir()
        || path.parent().is_none_or(|parent| parent == Path::new("/"))
        || std::env::home_dir().is_some_and(|home| home.starts_with(&path))
        || std::env::var_os("PATH")
            .is_some_and(|search| std::env::split_paths(&search).any(|bin| bin.starts_with(&path)))
        || path == Path::new("/Applications/Utilities")
        || path.starts_with("/System")
        || std::env::home_dir().is_some_and(|home| home.join("Applications") == path)
    {
        return None;
    }
    Some(path.to_str()?.to_owned())
}

/// Whether the program is a store's client, which can start a game outside the process that
/// received the command.
fn store(program: &str) -> bool {
    Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            matches!(
                name,
                "Steam.app" | "steam_osx" | "Heroic.app" | "Heroic" | "Epic Games Launcher.app"
            )
        })
}

pub fn shared(action: &Launch) -> bool {
    match action {
        Launch::Uri { .. } => true,
        Launch::Program { program, .. } => store(program),
    }
}

/// Gives something to the program that macOS has for it, as a double click does. The program is
/// macOS' to start and nobody's child here.
fn open(arguments: &[String]) -> Result<bool> {
    let opened = Process::spawn(
        Path::new("/usr/bin/open"),
        &arguments.iter().map(Into::into).collect::<Vec<_>>(),
        None,
        Target::User { elevated: false },
        &Default::default(),
        false,
    )?;
    Ok(opened.wait(Duration::from_secs(20))? == 0)
}

pub fn launch(
    action: &Launch,
    directory: Option<&Path>,
    elevated: bool,
    environment: &std::collections::BTreeMap<String, String>,
) -> Result<Option<Process>> {
    match action {
        Launch::Uri { uri } => {
            let (scheme, _) = uri.split_once(':').context("Invalid launcher URI")?;
            let launcher = match scheme {
                "steam" => "Steam",
                "heroic" => "Heroic",
                "com.epicgames.launcher" => "Epic Games",
                _ => anyhow::bail!("The {scheme} launcher is unavailable on macOS."),
            };
            ensure!(
                open(std::slice::from_ref(uri))?,
                "The {launcher} launcher is unavailable. Install or repair the launcher."
            );
            Ok(None)
        }
        Launch::Program { program, arguments } if store(program) => {
            let mut list = vec!["-a".to_owned(), program.clone()];
            let own = words(arguments);
            if !own.is_empty() {
                list.push("--args".to_owned());
                list.extend(own);
            }
            ensure!(open(&list)?, "{program} could not be opened.");
            Ok(None)
        }
        Launch::Program { program, arguments } => {
            // The application's own program, so that it and its children are this launch's.
            let program = PathBuf::from(program);
            let program = bundle_program(&program).unwrap_or(program);
            let arguments: Vec<_> = words(arguments).into_iter().map(Into::into).collect();
            Process::spawn(
                &program,
                &arguments,
                directory,
                Target::User { elevated },
                environment,
                false,
            )
            .map(Some)
        }
    }
}
