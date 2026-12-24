//! What RTSS's processes do while a stream uses RTSS, for the log (#361): one that ends or starts
//! again during a game would explain the game's crashes, and nothing else in a support bundle
//! shows it. A thread of its own waits on the handles of both, opened to wait and to read the
//! exit code, no more. It looks at the process list only for one it has no handle of, since
//! Windows tells nobody that a program started. Also which RTSS this host started or closed.

use butterpollo_session::steam::Process;
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Duration,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use windows::{
    Win32::{Foundation::*, System::Threading::*},
    core::PCWSTR,
};

/// RTSS itself, and the process that brings its hooks into games.
const NAMES: [&str; 2] = ["RTSS.exe", "RTSSHooksLoader64.exe"];
/// How often the list is read while a process has no handle.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The RTSS this host started last, and the one it closed last.
static STARTED: Mutex<Option<u32>> = Mutex::new(None);
static CLOSED: Mutex<Option<u32>> = Mutex::new(None);
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

pub(crate) fn host_started(pid: u32) {
    *STARTED.lock().unwrap() = Some(pid);
    tracing::info!(pid, "Rubylight started RTSS");
}

/// Before the host ends an RTSS it started.
pub(crate) fn host_closes(pid: u32) {
    if CLOSED.lock().unwrap().replace(pid) != Some(pid) {
        tracing::info!(pid, "Rubylight closes the RTSS it started");
    }
}

/// A process id and the time the process was created, in Windows' 100 ns since 1601.
type Seen = Option<(u32, u64)>;

fn seen(list: &[Process], name: &str) -> Seen {
    list.iter()
        .find(|process| process.name.eq_ignore_ascii_case(name))
        .map(|process| (process.pid, process.started))
}

fn told(seen: Seen) -> String {
    let Some((pid, created)) = seen else {
        return "not running".into();
    };
    // 1601 to 1970 in the same 100 ns steps.
    let since_1970 = i128::from(created) - 116_444_736_000_000_000;
    let started = (created > 0)
        .then(|| OffsetDateTime::from_unix_timestamp_nanos(since_1970 * 100).ok())
        .flatten()
        .and_then(|at| at.replace_nanosecond(0).ok())
        .and_then(|at| at.format(&Rfc3339).ok());
    let ours = STARTED.lock().unwrap().is_some_and(|ours| ours == pid);
    let by = if ours { ", by Rubylight" } else { "" };
    match started {
        Some(started) => format!("pid {pid}, started {started}{by}"),
        None => format!("pid {pid}{by}"),
    }
}

fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: callers pass a handle they have just created and nothing else closes.
    unsafe { OwnedHandle::from_raw_handle(handle.0) }
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

/// One of the two processes: what was seen of it, and its handle while it runs.
#[derive(Default)]
struct One {
    seen: Seen,
    handle: Option<OwnedHandle>,
}

impl One {
    fn found(seen: Seen) -> Self {
        let handle = seen.and_then(|(pid, _)| {
            // SAFETY: a new handle with these two rights, owned once; it changes nothing.
            unsafe {
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    pid,
                )
            }
            .inspect_err(|error| tracing::debug!(pid, %error, "RTSS process cannot be waited on"))
            .ok()
            .map(owned)
        });
        Self { seen, handle }
    }

    /// Its exit code, once it has ended.
    fn exit_code(&self) -> Option<u32> {
        let handle = raw(self.handle.as_ref()?);
        // SAFETY: the handle is open while `self` lives; zero timeout never blocks.
        unsafe {
            if WaitForSingleObject(handle, 0) != WAIT_OBJECT_0 {
                return None;
            }
            let mut code = 0;
            GetExitCodeProcess(handle, &mut code).ok()?;
            Some(code)
        }
    }
}

/// Writes what happened to `name` since the last look. `list`: None when it cannot be read.
fn follow(name: &str, one: &mut One, list: Option<&[Process]>) {
    if let (Some(code), Some((pid, _))) = (one.exit_code(), one.seen) {
        let by_rubylight = CLOSED.lock().unwrap().is_some_and(|closed| closed == pid);
        tracing::warn!(
            process = name,
            pid,
            exit_code = code,
            by_rubylight,
            "RTSS process ended during the stream"
        );
        *one = One::default();
    }
    let Some(list) = list else {
        return;
    };
    if one.handle.is_some() {
        return;
    }
    let now = seen(list, name);
    if now == one.seen {
        return;
    }
    // Without a handle its end shows only here.
    if let Some((pid, _)) = one.seen {
        tracing::warn!(process = name, pid, "RTSS process ended during the stream");
    }
    if now.is_some() {
        tracing::warn!(process = name, now = %told(now), "RTSS process started during the stream");
    }
    *one = One::found(now);
}

fn list() -> Option<Vec<Process>> {
    crate::process::processes()
        .inspect_err(|error| tracing::debug!(%error, "RTSS processes not listed"))
        .ok()
}

fn summary(at: &str, watched: &[One; 2]) {
    tracing::info!(
        at,
        rtss = %told(watched[0].seen),
        hooks_loader = %told(watched[1].seen),
        "RTSS processes"
    );
}

/// Until `stop` is set.
fn watch(stop: &OwnedHandle, names: [&str; 2]) {
    let Some(first) = list() else {
        return;
    };
    let mut watched = names.map(|name| One::found(seen(&first, name)));
    summary("stream start", &watched);
    loop {
        let mut handles = vec![raw(stop)];
        handles.extend(
            watched
                .iter()
                .filter_map(|one| one.handle.as_ref())
                .map(raw),
        );
        let wait = if handles.len() > names.len() {
            INFINITE
        } else {
            LOOK_EVERY.as_millis() as u32
        };
        // SAFETY: every handle stays open in `stop` or `watched` for the whole wait.
        let woke = unsafe { WaitForMultipleObjects(&handles, false, wait) };
        if woke == WAIT_FAILED {
            tracing::debug!(error = %windows::core::Error::from_thread(), "RTSS processes not watched");
            return;
        }
        // One that ended may already run again.
        let ended = watched.iter().any(|one| one.exit_code().is_some());
        let missing = watched.iter().any(|one| one.handle.is_none());
        let now = (ended || missing).then(list).flatten();
        for (name, one) in names.iter().zip(&mut watched) {
            follow(name, one, now.as_deref());
        }
        if woke == WAIT_OBJECT_0 {
            break;
        }
    }
    summary("stream end", &watched);
}

/// The thread that watches, and the event that ends it.
struct Watch {
    stop: Arc<OwnedHandle>,
    thread: JoinHandle<()>,
}

impl Watch {
    fn start() -> anyhow::Result<Self> {
        // SAFETY: an unnamed event with no security attributes, owned once.
        let stop = Arc::new(owned(unsafe {
            CreateEventW(None, true, false, PCWSTR::null())?
        }));
        let waits = stop.clone();
        let thread = std::thread::Builder::new()
            .name("rtss-processes".into())
            .spawn(move || watch(&waits, NAMES))?;
        Ok(Self { stop, thread })
    }

    fn stop(self) {
        // SAFETY: the event is open while `self.stop` lives.
        if unsafe { SetEvent(raw(&self.stop)) }.is_ok() {
            let _ = self.thread.join();
        }
    }
}

fn replace(watch: Option<Watch>) {
    let before = std::mem::replace(&mut *WATCH.lock().unwrap(), watch);
    if let Some(before) = before {
        before.stop();
    }
}

/// A stream started with RTSS in use.
pub(super) fn stream_started() {
    replace(None);
    let watch = Watch::start()
        .inspect_err(|error| tracing::debug!(%error, "RTSS processes not watched"))
        .ok();
    replace(watch);
}

/// The last such stream ends, before the frame limit is given back.
pub(super) fn stream_ended() {
    replace(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, started: u64, name: &str) -> Process {
        Process {
            pid,
            parent: 4,
            started,
            name: name.into(),
        }
    }

    #[test]
    fn a_restarted_or_missing_rtss_reads_differently() {
        // 2026-12-24T00:00:00Z.
        let created = 116_444_736_000_000_000 + 1_798_070_400 * 10_000_000;
        let list = [
            process(10, 1, "explorer.exe"),
            process(20, created, "rtss.exe"),
        ];
        let before = seen(&list, NAMES[0]);
        assert_eq!(before, Some((20, created)));
        assert_eq!(seen(&list, NAMES[1]), None);
        assert_eq!(told(before), "pid 20, started 2026-12-24T00:00:00Z");
        assert_eq!(told(None), "not running");
        assert_eq!(told(Some((7, 0))), "pid 7");
        // The same id, started anew.
        let restarted = seen(&[process(20, created + 1, "RTSS.exe")], NAMES[0]);
        assert_ne!(before, restarted);
    }

    #[test]
    fn the_end_of_a_watched_process_and_its_successor_are_both_seen() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut one = One::found(Some((child.id(), 1)));
        assert!(one.handle.is_some());
        assert_eq!(one.exit_code(), None);
        // A list that has it changes nothing.
        let same = [process(child.id(), 1, "RTSS.exe")];
        follow(NAMES[0], &mut one, Some(&same));
        assert_eq!(one.seen, Some((child.id(), 1)));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(one.exit_code(), Some(1));
        let next = [process(4, 2, "RTSS.exe")];
        follow(NAMES[0], &mut one, Some(&next));
        assert_eq!(one.seen, Some((4, 2)));
    }

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Log {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
        fn wait_for(&self, line: &str) {
            let since = std::time::Instant::now();
            while !self.text().contains(line) {
                assert!(since.elapsed() < Duration::from_secs(10), "{}", self.text());
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    #[test]
    fn a_watch_writes_the_end_and_the_next_start_and_stops_when_told() {
        let directory = tempfile::tempdir().unwrap();
        let name: &'static str = format!("rl-watched-{}.exe", std::process::id()).leak();
        let program = directory.path().join(name);
        let system = std::env::var("SystemRoot").unwrap();
        std::fs::copy(format!("{system}\\System32\\cmd.exe"), &program).unwrap();
        let run = || {
            std::process::Command::new(&program)
                .args(["/c", "pause"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        };
        // SAFETY: an unnamed event with no security attributes, owned once.
        let stop = owned(unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.unwrap());
        let log = Log::default();
        let writer = log.clone();
        let mut first = run();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let subscriber = tracing_subscriber::fmt()
                    .with_ansi(false)
                    .with_writer(move || writer.clone())
                    .finish();
                tracing::subscriber::with_default(subscriber, || {
                    watch(&stop, [name, "rl-never-runs.exe"])
                });
            });
            log.wait_for("stream start");
            first.kill().unwrap();
            first.wait().unwrap();
            log.wait_for("ended during the stream");
            let mut second = run();
            log.wait_for("started during the stream");
            // SAFETY: the event is open while `stop` lives.
            unsafe { SetEvent(raw(&stop)) }.unwrap();
            log.wait_for("stream end");
            second.kill().unwrap();
            second.wait().unwrap();
        });
        let text = log.text();
        assert!(text.contains("exit_code=1"), "{text}");
        assert!(text.contains("by_rubylight=false"), "{text}");
    }
}
