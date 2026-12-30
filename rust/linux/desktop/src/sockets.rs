//! Recover session sockets after a compositor restart. Use the actual connection
//! so a probe never consumes a second slot in the compositor's listen queue.
use socket2::{Domain, SockAddr, Socket, Type};
use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
};

fn open(path: &Path) -> io::Result<UnixStream> {
    let socket = Socket::new(Domain::UNIX, Type::STREAM, None)?;
    // A stalled compositor can have a full backlog. Never wait for a slot.
    socket.set_nonblocking(true)?;
    socket.connect(&SockAddr::unix(path)?)?;
    socket.set_nonblocking(false)?;
    Ok(OwnedFd::from(socket).into())
}

/// Never guess between two live sessions, or redirect when the chosen socket
/// is busy or inaccessible. A dead socket file survives an unclean shutdown.
pub(super) fn resolve(
    preferred: Option<&Path>,
    alternatives: impl FnOnce() -> Vec<PathBuf>,
) -> Option<UnixStream> {
    if let Some(path) = preferred {
        match open(path) {
            Ok(socket) => return Some(socket),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(_) => return None,
        }
    }
    let mut live = alternatives()
        .into_iter()
        .filter(|path| Some(path.as_path()) != preferred)
        .filter_map(|path| open(&path).ok());
    let first = live.next()?;
    live.next().is_none().then_some(first)
}

pub(super) fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

/// Window queries, virtual displays and focus changes must follow the same socket.
pub fn compositor_ipc(path: &Path, timeout: std::time::Duration) -> anyhow::Result<UnixStream> {
    use anyhow::Context;
    let socket = resolve(Some(path), || {
        let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else {
            return vec![];
        };
        if path.file_name().is_some_and(|file| file == ".socket.sock") {
            entries(&runtime.join("hypr"))
                .map(|dir| dir.join(".socket.sock"))
                .collect()
        } else if std::env::var_os("SWAYSOCK").is_some() && !crate::x11::native() {
            entries(&runtime)
                .filter(|entry| {
                    entry
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("sway-ipc.") && n.ends_with(".sock"))
                })
                .collect()
        } else {
            vec![]
        }
    })
    .with_context(|| format!("no unique compositor socket for {}", path.display()))?;
    socket.set_read_timeout(Some(timeout))?;
    socket.set_write_timeout(Some(timeout))?;
    Ok(socket)
}
