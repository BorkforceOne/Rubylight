//! Small, private fault records for encoder recovery and the console. The system
//! keeps responsibility for its own crash reports. A failing helper never counts as a host crash.
use anyhow::{Context, Result};
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::Read,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};

pub use butterpollo_session::state::crash::{CrashPlace, Crashed, Fault};
mod signal;

const SIGNALS: [i32; 6] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGABRT,
    libc::SIGTRAP,
];
const KEEP: usize = 5;
static PATH: std::sync::OnceLock<std::ffi::CString> = std::sync::OnceLock::new();
static CRASHED: AtomicBool = AtomicBool::new(false);

/// The console recognizes the same filenames on each platform.
pub fn initialize(directory: &Path) -> Result<()> {
    start(directory, false)
}

pub fn initialize_helper(directory: &Path) -> Result<()> {
    start(directory, true)
}

fn start(directory: &Path, helper: bool) -> Result<()> {
    let dir = directory.join("crashes");
    DirBuilder::new().mode(0o700).recursive(true).create(&dir)?;
    anyhow::ensure!(dir.symlink_metadata()?.is_dir(), "invalid crash directory");
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let prefix = if helper {
        "butterpollo.helper"
    } else {
        "butterpollo"
    };
    let path = dir.join(format!("{prefix}.{}.{started}.dmp", std::process::id()));
    let _ = PATH.set(std::ffi::CString::new(path.as_os_str().as_bytes())?);
    signal::watch(&SIGNALS).context("watch for crashes")
}

pub fn reporter() -> Result<()> {
    anyhow::bail!("the crash reporter process is not used on macOS")
}

fn identity(path: &Path) -> Option<(u32, bool)> {
    let name = path
        .file_name()?
        .to_str()?
        .strip_prefix("butterpollo.")?
        .strip_suffix(".dmp")?;
    let (pid, start) = name
        .strip_prefix("helper.")
        .unwrap_or(name)
        .split_once('.')?;
    start.parse::<u128>().ok()?;
    Some((pid.parse().ok()?, name.starts_with("helper.")))
}

pub fn crash_of_helper(path: &Path, _: Option<&CrashPlace>) -> Option<bool> {
    identity(path).map(|(_, helper)| helper)
}

/// Never include an address or an absolute path, even for an older record.
pub fn crash_place(path: &Path) -> Option<CrashPlace> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(4096).read_to_string(&mut text).ok()?;
    let mut lines = text.lines();
    let first = lines.next()?.strip_prefix("Rubylight ")?;
    let (version, signal) = first.split_once(" signal ")?;
    let signal = signal
        .split_ascii_whitespace()
        .next()?
        .parse::<i32>()
        .ok()?;
    if !SIGNALS.contains(&signal) {
        return None;
    }
    let version = version.strip_suffix(" stopped on").unwrap_or(version);
    let version = (version.len() <= 32 && version.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .then(|| version.to_owned());
    let mut location = CrashPlace {
        rubylight: version,
        code: Some(format!("signal {signal}")),
        module: None,
        module_version: None,
        offset: None,
        own: false,
    };
    if let Some(line) = lines.next() {
        let (name, offset) = if let Some((name, offset)) = line.split_once('(') {
            (
                Path::new(name).file_name()?.to_str()?,
                offset.split(')').next()?.strip_prefix("+0x"),
            )
        } else {
            let (name, offset) = line.split_once(' ')?;
            (name, Some(offset))
        };
        if !name.is_empty()
            && name.len() <= 255
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
        {
            location.own = matches!(name, "butterpollo" | "rubylight");
            location.module = Some(name.to_owned());
            location.offset = offset
                .and_then(|s| u64::from_str_radix(s, 16).ok())
                .map(|n| format!("0x{n:x}"));
        }
    }
    Some(location)
}

struct Dump {
    path: PathBuf,
    pid: u32,
    helper: bool,
    stamp: u64,
}

fn stamp(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

fn reports(dir: &Path) -> impl Iterator<Item = Dump> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let (pid, helper) = identity(&path)?;
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            Some(Dump {
                path,
                pid,
                helper,
                stamp: stamp(metadata.modified().ok()?)?,
            })
        })
}

pub fn fault(directory: &Path, pid: u32, since_ms: u64) -> Fault {
    let Some(dump) = reports(&directory.join("crashes"))
        .filter(|dump| !dump.helper && dump.pid == pid && dump.stamp >= since_ms)
        .max_by_key(|dump| dump.stamp)
    else {
        return Fault::NoReport;
    };
    crash_place(&dump.path)
        .and_then(|place| place.module)
        .map_or(Fault::Unknown, |module| Fault::Modules(vec![module]))
}

pub fn log_earlier(directory: &Path, tell: impl FnOnce(Crashed) + Send + 'static) {
    let dir = directory.join("crashes");
    if let Err(error) = std::thread::Builder::new()
        .name("earlier-crashes".into())
        .spawn(move || {
            let note = dir.join(".logged");
            let last = note
                .symlink_metadata()
                .ok()
                .filter(|meta| meta.is_file())
                .and_then(|meta| meta.modified().ok())
                .and_then(stamp)
                .unwrap_or(0);
            let mut reports = reports(&dir).collect::<Vec<_>>();
            reports.sort_by_key(|d| std::cmp::Reverse(d.stamp));
            let mut newest = None;
            for dump in reports.iter().take_while(|d| d.stamp > last) {
                let place = crash_place(&dump.path);
                tracing::warn!(
                    pid = dump.pid,
                    helper = dump.helper,
                    ?place,
                    "earlier process stopped on a signal"
                );
                if !dump.helper && newest.is_none() {
                    newest = Some(Crashed {
                        stamp: dump.stamp,
                        place,
                    });
                }
            }
            if reports.first().is_some_and(|d| d.stamp > last) {
                let _ = fs::remove_file(&note);
                let _ = fs::File::create_new(note);
            }
            for old in reports.iter().skip(KEEP) {
                let _ = fs::remove_file(&old.path);
            }
            if let Some(crash) = newest {
                tell(crash);
            }
        })
    {
        tracing::debug!(%error, "earlier crashes could not be looked up");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that crashes leaves a record of the signal and the module, and the system still
    /// sees the signal.
    #[test]
    fn a_crash_leaves_its_module_and_no_path() {
        let folder = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--ignored", "crash::tests::crashes"])
            .env("RUBYLIGHT_CRASH_TEST", folder.path())
            .status()
            .unwrap();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(libc::SIGTRAP)
        );
        let report = reports(&folder.path().join("crashes")).next().unwrap();
        assert!(!report.helper);
        let text = fs::read_to_string(&report.path).unwrap();
        assert!(!text.contains('/'), "{text}");
        let place = crash_place(&report.path).unwrap();
        assert_eq!(place.code.as_deref(), Some("signal 5"));
        let own = std::env::current_exe().unwrap();
        assert_eq!(
            place.module.as_deref(),
            own.file_name().and_then(|name| name.to_str())
        );
        assert!(place.offset.is_some_and(|offset| offset != "0x0"));
        assert!(matches!(
            fault(folder.path(), report.pid, 0),
            Fault::Modules(_)
        ));
    }
    #[test]
    #[ignore = "started by the test above"]
    fn crashes() {
        if let Some(folder) = std::env::var_os("RUBYLIGHT_CRASH_TEST") {
            initialize(Path::new(&folder)).unwrap();
            // SAFETY: a breakpoint with no debugger only raises the signal under test.
            unsafe { std::arch::asm!("brk #1") };
        }
    }
}
