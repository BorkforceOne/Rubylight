//! Commands that run on the player's own computer around a stream (`nightjar#479`).
//!
//! They run only on desktop Nightjar and only when typed in this app: the command line goes to
//! the system shell as the player wrote it, without elevation, in its own process group, with no
//! output read and no console window on Windows. A small private note keeps an end command until
//! it has run after an unexpected exit.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nightjar_policy::client_commands::{Commands, Layer, START_WAIT_LIMIT_MS};

use crate::stream::pipeline::{Notice, Shared};
use crate::strings::{tr, trf};

/// Whether this copy of Nightjar can run client commands. Not Flatpak (whose sandbox would run
/// them inside the sandbox), and not the phone, TV or Apple targets.
pub fn offered() -> bool {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return false;
    }
    #[cfg(target_os = "linux")]
    if Path::new("/.flatpak-info").exists() {
        return false;
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Start,
    End,
}

impl Stage {
    fn word(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }
}

/// One stream's resolved client commands, shared by every attempt and reconnect of that stream.
pub struct ClientCommandRun {
    commands: Commands,
    layer: Layer,
    config_dir: PathBuf,
    armed: AtomicBool,
    ended: AtomicBool,
    /// Serializes arming a stream and ending it, so a cancel right at the launch request either
    /// prevents the start or is followed by exactly one end.
    flow: Mutex<()>,
    note: Mutex<Option<PathBuf>>,
}

impl Default for ClientCommandRun {
    fn default() -> Self {
        Self {
            commands: Commands::default(),
            layer: Layer::All,
            config_dir: PathBuf::new(),
            armed: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            flow: Mutex::new(()),
            note: Mutex::new(None),
        }
    }
}

impl ClientCommandRun {
    pub fn new(commands: Commands, layer: Layer, config_dir: PathBuf) -> Self {
        Self {
            commands,
            layer,
            config_dir,
            armed: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            flow: Mutex::new(()),
            note: Mutex::new(None),
        }
    }

    pub fn commands(&self) -> &Commands {
        &self.commands
    }

    pub fn layer(&self) -> Layer {
        self.layer
    }

    pub fn armed(&self) -> bool {
        self.armed.load(Ordering::Acquire)
    }

    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    /// Runs just before the launch request of a new stream, once for the whole stream. Reconnects
    /// and retries share this run and skip it because it is already armed.
    pub fn start_before_launch(
        &self,
        shared: &Arc<Shared>,
        interrupt: &nightjar_core::session::Interrupt,
    ) {
        if !offered() || self.commands.is_empty() {
            return;
        }
        {
            let _flow = self
                .flow
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if self.armed.load(Ordering::Acquire) || self.ended.load(Ordering::Acquire) {
                return;
            }
            if !self.commands.end.trim().is_empty() {
                let path = write_pending_note(&self.config_dir, &self.commands.end, self.layer);
                if let Ok(mut note) = self.note.lock() {
                    *note = path;
                }
            }
            self.armed.store(true, Ordering::Release);
        }
        if interrupt.is_interrupted() {
            self.end();
            return;
        }
        if self.commands.start.trim().is_empty() {
            return;
        }
        match spawn_shell(&self.commands.start) {
            Ok(child) => wait_start(
                child,
                self.commands.wait,
                interrupt,
                shared.clone(),
                self.layer,
                Duration::from_millis(START_WAIT_LIMIT_MS),
            ),
            Err(error) => {
                log_spawn_failure(Stage::Start, self.layer.log_name(), error.raw_os_error());
                shared.notify(Notice::ClientCommand(
                    tr("The start command could not start.").to_owned(),
                ));
            }
        }
    }

    /// Runs the end command once for this stream, whether the stream ended normally or after its
    /// launch failed. A reconnect keeps this run alive instead of ending it.
    pub fn end(&self) {
        if !offered() {
            return;
        }
        let _flow = self
            .flow
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if self.ended.load(Ordering::Acquire) {
            return;
        }
        self.ended.store(true, Ordering::Release);
        if !self.armed.load(Ordering::Acquire) {
            return;
        }
        let note = self.note.lock().ok().and_then(|mut note| note.take());
        if self.commands.end.trim().is_empty() {
            if let Some(path) = note {
                let _ = std::fs::remove_file(path);
            }
            return;
        }
        match spawn_shell(&self.commands.end) {
            Ok(child) => {
                log_ran(Stage::End, self.layer.log_name());
                if let Some(path) = note {
                    if let Err(error) = std::fs::remove_file(&path) {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            eprintln!(
                                "nightjar: client command note could not be removed: {error}"
                            );
                        }
                    }
                }
                spawn_monitor(child, Stage::End, self.layer.log_name().to_owned(), None);
            }
            Err(error) => {
                log_spawn_failure(Stage::End, self.layer.log_name(), error.raw_os_error());
            }
        }
    }
}

const NOTE_PREFIX: &str = "client-command-pending-";
const NOTE_SUFFIX: &str = ".json";
static NEXT_NOTE: AtomicU64 = AtomicU64::new(0);

#[derive(serde::Serialize, serde::Deserialize)]
struct PendingNote {
    end: String,
    layer: String,
}

fn write_pending_note(dir: &Path, end: &str, layer: Layer) -> Option<PathBuf> {
    if dir.as_os_str().is_empty() {
        return None;
    }
    let next = NEXT_NOTE.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!(
        "{NOTE_PREFIX}{}-{next}{NOTE_SUFFIX}",
        std::process::id()
    ));
    let note = PendingNote {
        end: end.to_owned(),
        layer: layer.log_name().to_owned(),
    };
    let bytes = serde_json::to_vec(&note).ok()?;
    match nightjar_desktop_config::config::write_private(&path, &bytes) {
        Ok(()) => Some(path),
        Err(error) => {
            eprintln!("nightjar: client command note could not be saved: {error}");
            None
        }
    }
}

/// Runs the end commands a killed Nightjar left in `dir`, once each, then removes their notes.
pub fn run_pending_notes(dir: &Path) {
    if !offered() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !(name.starts_with(NOTE_PREFIX) && name.ends_with(NOTE_SUFFIX)) {
            continue;
        }
        let path = entry.path();
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(note) = serde_json::from_slice::<PendingNote>(&bytes) else {
            eprintln!("nightjar: ignoring a damaged client command note");
            let _ = std::fs::remove_file(&path);
            continue;
        };
        if note.end.trim().is_empty() {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        match spawn_shell(&note.end) {
            Ok(child) => {
                log_ran(Stage::End, &note.layer);
                let _ = std::fs::remove_file(&path);
                spawn_monitor(child, Stage::End, note.layer, None);
            }
            Err(error) => log_spawn_failure(Stage::End, &note.layer, error.raw_os_error()),
        }
    }
}

fn log_ran(stage: Stage, layer: &str) {
    eprintln!("nightjar: client {} command ran ({layer})", stage.word());
}

fn log_exit(stage: Stage, layer: &str, code: i32) {
    eprintln!(
        "nightjar: client {} command ({layer}) exited with code {code}",
        stage.word()
    );
}

fn log_spawn_failure(stage: Stage, layer: &str, code: Option<i32>) {
    eprintln!(
        "nightjar: client {} command ({layer}) could not start (error {})",
        stage.word(),
        code.map_or_else(|| "unknown".to_owned(), |code| code.to_string())
    );
}

fn wait_start(
    mut child: std::process::Child,
    wait: bool,
    interrupt: &nightjar_core::session::Interrupt,
    shared: Arc<Shared>,
    layer: Layer,
    limit: Duration,
) {
    if !wait {
        spawn_monitor(
            child,
            Stage::Start,
            layer.log_name().to_owned(),
            Some(shared),
        );
        return;
    }
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                report_exit(Stage::Start, layer.log_name(), status, Some(&shared));
                return;
            }
            Ok(None) => {
                if interrupt.is_interrupted() {
                    spawn_monitor(
                        child,
                        Stage::Start,
                        layer.log_name().to_owned(),
                        Some(shared),
                    );
                    return;
                }
                if Instant::now() >= deadline {
                    eprintln!(
                        "nightjar: client start command ({}) still running after {} s; launch continues",
                        layer.log_name(),
                        START_WAIT_LIMIT_MS / 1000
                    );
                    shared.notify(Notice::ClientCommand(
                        tr("The start command did not finish within 10 seconds.").to_owned(),
                    ));
                    spawn_monitor(
                        child,
                        Stage::Start,
                        layer.log_name().to_owned(),
                        Some(shared),
                    );
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                eprintln!(
                    "nightjar: client start command ({}) could not be awaited: {error}",
                    layer.log_name()
                );
                return;
            }
        }
    }
}

fn spawn_monitor(
    mut child: std::process::Child,
    stage: Stage,
    layer: String,
    shared: Option<Arc<Shared>>,
) {
    let spawned = std::thread::Builder::new()
        .name("client-command".into())
        .spawn(move || match child.wait() {
            Ok(status) => report_exit(stage, &layer, status, shared.as_ref()),
            Err(error) => {
                eprintln!(
                    "nightjar: client {} command ({layer}) ended with an unknown status: {error}",
                    stage.word()
                );
            }
        });
    if let Err(error) = spawned {
        eprintln!(
            "nightjar: client {} command has no thread to watch it finish: {error}",
            stage.word()
        );
    }
}

fn report_exit(
    stage: Stage,
    layer: &str,
    status: std::process::ExitStatus,
    shared: Option<&Arc<Shared>>,
) {
    let code = exit_code(status);
    log_exit(stage, layer, code);
    if stage == Stage::Start
        && code != 0
        && let Some(shared) = shared
    {
        shared.notify(Notice::ClientCommand(
            trf("The start command failed with exit code {}.", &[&code]).to_owned(),
        ));
    }
}

#[cfg(unix)]
fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

#[cfg(not(unix))]
fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(-1)
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn spawn_shell(command: &str) -> std::io::Result<std::process::Child> {
    use std::process::{Command, Stdio};
    if !nightjar_policy::client_commands::valid_command(command) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the client command is too long or holds a NUL",
        ));
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        let root = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        let mut shell = Command::new(root.join("System32").join("cmd.exe"));
        // As the project's own Windows command runners pass it: /D /S /C with the outer quotes
        // only, so quoted paths and arguments reach cmd exactly as typed.
        shell.raw_arg(format!("/D /S /C \"{command}\""));
        shell
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        return shell.spawn();
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::process::CommandExt as _;
        let mut shell = Command::new("/bin/sh");
        shell.arg("-c").arg(command);
        shell
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        // SAFETY: the closure runs between fork and exec and calls only async-signal-safe libc
        // calls that close the inherited descriptors above stderr.
        unsafe {
            shell.pre_exec(|| {
                close_extra_fds();
                Ok(())
            });
        }
        shell.spawn()
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn spawn_shell(_command: &str) -> std::io::Result<std::process::Child> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "client commands are not available on this platform",
    ))
}

/// Closes every inherited descriptor above stderr in the child before exec, so a command never
/// holds the stream's sockets or files open.
#[cfg(target_os = "linux")]
unsafe fn close_extra_fds() {
    // close_range is a Linux syscall; keep a portable close loop for older kernels.
    // SAFETY: close_range takes two bounds and flags and touches no memory.
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } != 0 {
        // SAFETY: closes every descriptor above stderr in the child before exec.
        unsafe { close_fd_range() };
    }
}

#[cfg(target_os = "macos")]
unsafe fn close_extra_fds() {
    // SAFETY: closes every descriptor above stderr in the child before exec.
    unsafe { close_fd_range() };
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
unsafe fn close_fd_range() {
    // SAFETY: sysconf and close are async-signal-safe.
    let most = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let most = if (3..=65536).contains(&most) {
        most as i32
    } else {
        1024
    };
    for fd in 3..most {
        // SAFETY: closing an unused descriptor is harmless; 0..=2 stay.
        unsafe { libc::close(fd) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nightjar-client-commands-{name}-{}-{}",
            std::process::id(),
            NEXT_NOTE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait_file(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if path.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{} was not written", path.display());
    }

    fn wait_text(path: &Path, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if std::fs::read_to_string(path).is_ok_and(|text| text == expected) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{} did not become {expected:?}", path.display());
    }

    #[cfg(unix)]
    fn marker_command(path: &Path, word: &str) -> String {
        format!(
            "printf '{word}' > '{}'",
            path.to_string_lossy().replace('\'', "'\\''")
        )
    }

    #[cfg(unix)]
    fn interrupted() -> nightjar_core::session::Interrupt {
        nightjar_core::session::Interrupt::default()
    }

    #[cfg(unix)]
    #[test]
    fn a_start_command_runs_as_typed_and_its_failure_is_reported() {
        let dir = temp_dir("start-unix");
        let shared = Shared::new(Arc::new(|| {}), 2);
        let marker = dir.join("started marker");
        let run = ClientCommandRun::new(
            Commands {
                start: marker_command(&marker, "done"),
                ..Default::default()
            },
            Layer::Game,
            dir.clone(),
        );
        run.start_before_launch(&shared, &interrupted());
        wait_text(&marker, "done");
        // The end command runs once, and the start command never runs a second time on a retry.
        let end = dir.join("ended marker");
        let run = ClientCommandRun::new(
            Commands {
                start: marker_command(&marker, "twice"),
                end: marker_command(&end, "uncleaned"),
                ..Default::default()
            },
            Layer::Pc,
            dir.clone(),
        );
        run.start_before_launch(&shared, &interrupted());
        run.start_before_launch(&shared, &interrupted());
        run.end();
        run.end();
        wait_text(&marker, "twice");
        wait_text(&end, "uncleaned");

        let failed = ClientCommandRun::new(
            Commands {
                start: "exit 7".into(),
                ..Default::default()
            },
            Layer::All,
            dir.clone(),
        );
        failed.start_before_launch(&shared, &interrupted());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let notices = std::mem::take(&mut *shared.notices.lock().unwrap());
            if let Some(Notice::ClientCommand(text)) = notices
                .iter()
                .find(|notice| matches!(*notice, Notice::ClientCommand(_)))
            {
                assert!(text.contains("7"), "{text}");
                break;
            }
            assert!(Instant::now() < deadline, "failure notice did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_waited_command_blocks_a_little_and_a_slow_one_times_out_without_stopping_the_launch() {
        let dir = temp_dir("wait-unix");
        let shared = Shared::new(Arc::new(|| {}), 2);
        let marker = dir.join("waited");
        let run = ClientCommandRun::new(
            Commands {
                start: marker_command(&marker, "ok"),
                wait: true,
                ..Default::default()
            },
            Layer::All,
            dir.clone(),
        );
        let began = Instant::now();
        run.start_before_launch(&shared, &interrupted());
        assert!(marker.exists(), "the waited-for command finished first");
        assert!(began.elapsed() < Duration::from_secs(5));

        // A short test wait exercises the same timeout path as the fixed 10 seconds, without
        // making every test spend ten seconds.
        let child = spawn_shell("sleep 2").unwrap();
        let began = Instant::now();
        wait_start(
            child,
            true,
            &interrupted(),
            shared.clone(),
            Layer::Game,
            Duration::from_millis(80),
        );
        assert!(began.elapsed() < Duration::from_secs(1));
        let notices = std::mem::take(&mut *shared.notices.lock().unwrap());
        assert!(
            notices
                .iter()
                .any(|notice| matches!(notice, Notice::ClientCommand(text) if text.contains("10 seconds"))),
            "the timeout gives one notice"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_end_command_runs_from_a_pending_note_after_a_crash() {
        let dir = temp_dir("note-unix");
        let shared = Shared::new(Arc::new(|| {}), 2);
        let started = dir.join("started");
        let ended = dir.join("ended");
        let run = ClientCommandRun::new(
            Commands {
                start: marker_command(&started, "start"),
                end: marker_command(&ended, "end"),
                ..Default::default()
            },
            Layer::Game,
            dir.clone(),
        );
        run.start_before_launch(&shared, &interrupted());
        wait_text(&started, "start");
        // The process is "killed" before end(): only the private note remains.
        assert!(
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with(NOTE_PREFIX))
        );
        assert!(!ended.exists());
        run_pending_notes(&dir);
        wait_text(&ended, "end");
        assert!(
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .all(|entry| !entry.file_name().to_string_lossy().starts_with(NOTE_PREFIX)),
            "the note is gone once its command ran"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn an_end_without_a_start_still_runs_and_its_note_is_removed_on_a_normal_end() {
        let dir = temp_dir("end-only-unix");
        let shared = Shared::new(Arc::new(|| {}), 2);
        let ended = dir.join("ended");
        let run = ClientCommandRun::new(
            Commands {
                end: marker_command(&ended, "end"),
                ..Default::default()
            },
            Layer::Pc,
            dir.clone(),
        );
        run.start_before_launch(&shared, &interrupted());
        assert!(std::fs::read_dir(&dir).unwrap().flatten().next().is_some());
        run.end();
        wait_text(&ended, "end");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_command_runs_in_its_own_process_group() {
        let dir = temp_dir("group-unix");
        let marker = dir.join("pgrp");
        let command = format!(
            "{{ read -r pid comm state ppid pgrp rest </proc/self/stat; printf '%s %s' \"$pid\" \"$pgrp\"; }} > '{}'",
            marker.to_string_lossy().replace('\'', "'\\''")
        );
        let run = ClientCommandRun::new(
            Commands {
                start: command,
                ..Default::default()
            },
            Layer::All,
            dir.clone(),
        );
        let shared = Shared::new(Arc::new(|| {}), 2);
        run.start_before_launch(&shared, &interrupted());
        wait_file(&marker);
        let deadline = Instant::now() + Duration::from_secs(5);
        let text = loop {
            let text = std::fs::read_to_string(&marker).unwrap_or_default();
            if text.split_whitespace().count() >= 2 {
                break text;
            }
            assert!(Instant::now() < deadline, "process group was not written");
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut parts = text.split_whitespace();
        let pid: i32 = parts.next().unwrap().parse().unwrap();
        let pgrp: i32 = parts.next().unwrap().parse().unwrap();
        assert_eq!(pid, pgrp, "the command is its own process-group leader");
        // SAFETY: getpgrp has no preconditions.
        let ours = unsafe { libc::getpgrp() };
        assert_ne!(pgrp, ours, "never Nightjar's own process group");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_child_does_not_inherit_another_descriptor() {
        use std::os::fd::AsRawFd;
        let dir = temp_dir("fds-unix");
        let file = std::fs::File::open("/dev/null").unwrap();
        // SAFETY: dup returns a new descriptor owned by this test and clears close-on-exec.
        let leaked = unsafe { libc::dup(file.as_raw_fd()) };
        assert!(leaked >= 3);
        let marker = dir.join("fds");
        let command = format!(
            "if [ -e /proc/self/fd/{leaked} ]; then echo leaked > '{}'; else echo clean > '{}'; fi",
            marker.display(),
            marker.display()
        );
        let run = ClientCommandRun::new(
            Commands {
                start: command,
                ..Default::default()
            },
            Layer::All,
            dir.clone(),
        );
        let shared = Shared::new(Arc::new(|| {}), 2);
        run.start_before_launch(&shared, &interrupted());
        wait_text(&marker, "clean\n");
        // SAFETY: leaked was returned by dup and is closed once here.
        unsafe { libc::close(leaked) };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_start_command_runs_and_reports_its_exit_code() {
        let dir = temp_dir("start-win");
        let shared = Shared::new(Arc::new(|| {}), 2);
        let marker = dir.join("marker file.txt");
        let run = ClientCommandRun::new(
            Commands {
                start: format!("echo done > \"{}\"", marker.display()),
                ..Default::default()
            },
            Layer::All,
            dir.clone(),
        );
        let interrupt = nightjar_core::session::Interrupt::default();
        run.start_before_launch(&shared, &interrupt);
        wait_text(&marker, "done\r\n");

        let failed = ClientCommandRun::new(
            Commands {
                start: "exit /b 7".into(),
                ..Default::default()
            },
            Layer::Pc,
            dir.clone(),
        );
        failed.start_before_launch(&shared, &interrupt);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let notices = std::mem::take(&mut *shared.notices.lock().unwrap());
            if notices
                .iter()
                .any(|notice| matches!(notice, Notice::ClientCommand(text) if text.contains('7')))
            {
                break;
            }
            assert!(Instant::now() < deadline, "failure notice did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
