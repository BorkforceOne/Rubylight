//! Process inspection through libproc and sysctl, command-line parsing, and bulk termination.
use super::{
    control::wait_fd,
    handle::Handle,
    session::{current_session, process_session, uid},
};
use anyhow::Result;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// A verified process for window and audio capture, told apart from a later process with the
/// same numeric id.
#[derive(Clone)]
pub struct PinnedProcess {
    pub identity: butterpollo_session::audio_scope::Identity,
    handle: std::sync::Arc<Handle>,
}
impl PinnedProcess {
    pub fn open(identity: butterpollo_session::audio_scope::Identity) -> Result<Self> {
        let handle = Handle::open(identity.pid)?;
        anyhow::ensure!(
            identity.started != 0
                && handle
                    .record()
                    .is_some_and(|now| now.started == identity.started),
            "game process identity changed"
        );
        anyhow::ensure!(
            process_session(identity.pid)? == current_session()?,
            "game process belongs to another user"
        );
        let target = Self {
            identity,
            handle: std::sync::Arc::new(handle),
        };
        anyhow::ensure!(target.alive(), "game process has already exited");
        Ok(target)
    }
    pub fn alive(&self) -> bool {
        self.handle.alive()
    }
}

/// The program a command line starts: its first argument, without quotes.
pub fn command_target(command: &str) -> &str {
    let command = command.trim_start();
    for quote in ['"', '\''] {
        if let Some(rest) = command.strip_prefix(quote) {
            return rest.split(quote).next().unwrap_or(rest);
        }
    }
    command.split(char::is_whitespace).next().unwrap_or("")
}
/// What a command line passes its program: everything after [`command_target`], trimmed.
pub fn command_arguments(command: &str) -> &str {
    let command = command.trim_start();
    for quote in ['"', '\''] {
        if let Some(rest) = command.strip_prefix(quote) {
            return rest.split_once(quote).map_or("", |(_, rest)| rest).trim();
        }
    }
    command
        .split_once(char::is_whitespace)
        .map_or("", |(_, rest)| rest)
        .trim()
}
/// The words of a command line with a shell's quoting, and nothing else of a shell's.
pub(crate) fn words(line: &str) -> Vec<String> {
    let mut words = vec![];
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut characters = line.chars();
    while let Some(c) = characters.next() {
        match (quote, c) {
            (None, ' ' | '\t' | '\n') => words.extend(word.take()),
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (Some(open), _) if c == open => quote = None,
            (None | Some('"'), '\\') => {
                if let Some(next) = characters.next() {
                    word.get_or_insert_default().push(next);
                }
            }
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}
/// Whether macOS must open the target through its handler: a URL (`steam://`, `heroic://`).
fn is_link(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}
/// `text` as one word of a shell command.
pub(crate) fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}
/// The link that `cmd /c start "" <link>` opens. Any other use of `cmd` stays as it is.
fn windows_start(command: &str) -> Option<&str> {
    let target = command_target(command);
    if !["cmd", "cmd.exe"]
        .iter()
        .any(|cmd| target.eq_ignore_ascii_case(cmd))
    {
        return None;
    }
    let mut rest = command_arguments(command);
    for word in ["/c", "start", "\"\""] {
        let (head, tail) = rest.split_at_checked(word.len())?;
        if !head.eq_ignore_ascii_case(word) || !tail.starts_with(char::is_whitespace) {
            return None;
        }
        rest = tail.trim_start();
    }
    is_link(command_target(rest)).then_some(rest)
}
/// The command for the shell. A URL goes to the app that handles it, which outlives the command.
/// An application (`Game.app`) is a folder: its own program is started, so that it belongs to the
/// command and ends with it.
///
/// Synced libraries keep the command Windows starts a game with, `cmd /c start "" steam://...`:
/// what it opens is opened here.
pub fn shell_command(command: &str) -> String {
    let command = windows_start(command).unwrap_or(command);
    let target = command_target(command);
    let rest = command_arguments(command);
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(" {rest}")
    };
    if is_link(target) {
        return format!("/usr/bin/open {}{rest}", quoted(target));
    }
    if let Some(program) = bundle_program(Path::new(target)) {
        return format!("{}{rest}", quoted(&program.to_string_lossy()));
    }
    command.to_owned()
}

/// The program inside the application bundle `path`, as its `Info.plist` names it.
pub(crate) fn bundle_program(path: &Path) -> Option<PathBuf> {
    use std::{ffi::c_void, os::unix::ffi::OsStrExt};
    type Ref = *const c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: Ref,
            path: *const u8,
            length: isize,
            folder: u8,
        ) -> Ref;
        fn CFBundleCopyInfoDictionaryInDirectory(url: Ref) -> Ref;
        fn CFDictionaryGetValue(dictionary: Ref, key: Ref) -> Ref;
        fn CFGetTypeID(value: Ref) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFStringGetFileSystemRepresentation(
            text: Ref,
            out: *mut libc::c_char,
            size: isize,
        ) -> u8;
        fn CFRelease(value: Ref);
        static kCFBundleExecutableKey: Ref;
    }
    if !path.is_absolute() || path.extension().is_none_or(|kind| kind != "app") || !path.is_dir() {
        return None;
    }
    let bytes = path.as_os_str().as_bytes();
    let mut name = [0u8; libc::PATH_MAX as usize];
    // SAFETY: the path and buffer are live and passed with their sizes, only a string is read as
    // one, and each object created here is released once.
    let named = unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(
            std::ptr::null(),
            bytes.as_ptr(),
            bytes.len() as isize,
            1,
        );
        if url.is_null() {
            return None;
        }
        let info = CFBundleCopyInfoDictionaryInDirectory(url);
        CFRelease(url);
        if info.is_null() {
            return None;
        }
        let value = CFDictionaryGetValue(info, kCFBundleExecutableKey);
        let named = !value.is_null()
            && CFGetTypeID(value) == CFStringGetTypeID()
            && CFStringGetFileSystemRepresentation(
                value,
                name.as_mut_ptr().cast(),
                name.len() as isize,
            ) != 0;
        CFRelease(info);
        named
    };
    let name = std::ffi::CStr::from_bytes_until_nul(&name)
        .ok()?
        .to_str()
        .ok()?;
    // A name with a folder in it could lead out of the bundle.
    if !named || name.is_empty() || name.contains('/') || name == ".." {
        return None;
    }
    find_program(path.join("Contents/MacOS").join(name).to_str()?)
}

/// `name` on this process's `PATH`.
pub fn find_program(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &PathBuf| {
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if Path::new(name).is_absolute() {
        return Some(PathBuf::from(name)).filter(executable);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(name))
        .find(executable)
}

/// 100 ns between 1601 and 1970, the epoch the host's process times count from.
const EPOCH: u64 = 116_444_736_000_000_000;

/// The current time on the clock of [`creation_time`] (100 ns since 1601). The kernel stamps a
/// process with the wall clock once, so a later clock step does not change its identity.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(EPOCH, |since| EPOCH + (since.as_nanos() / 100) as u64)
}

/// One of `proc_pidinfo`'s records, or none for a process that ended or may not be read.
///
/// # Safety
/// `T` must be the plain structure the kernel fills for `flavor`.
unsafe fn info<T>(pid: u32, flavor: libc::c_int) -> Option<T> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let size = size_of::<T>() as libc::c_int;
    // SAFETY: the caller says `T` is plain data of this flavor; it is used only when the kernel
    // filled all of it.
    unsafe {
        let mut out: T = std::mem::zeroed();
        (libc::proc_pidinfo(pid, flavor, 0, (&raw mut out).cast(), size) == size).then_some(out)
    }
}

/// `proc_uniqidentifierinfo` of the kernel's `proc_info_private.h`.
#[repr(C)]
struct Unique {
    _image: [u8; 16],
    /// Never given to another process of this boot, and kept when it starts another program.
    unique: u64,
    parent: u64,
    /// The version of the process id, new with each process and each program it starts.
    version: u32,
    /// The parent's version when it started this process. It outlives the parent.
    parent_version: u32,
    _reserved: [u64; 2],
}
const PROC_PIDUNIQIDENTIFIERINFO: libc::c_int = 17;
/// `PROC_FLAG_INEXIT`: the process is ending and runs nothing any more.
const ENDING: u32 = 4;

/// What the kernel says about one running process of this user.
#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub started: u64,
    pub unique: u64,
    pub version: u32,
    pub parent: u64,
    pub parent_version: u32,
    #[cfg(test)]
    pub status: u32,
}
/// None for a process that ended, also one nobody has waited for yet, and for another user's.
pub(crate) fn record(pid: u32) -> Option<Record> {
    let unique = || {
        // SAFETY: the structure is the one of this flavor.
        unsafe { info::<Unique>(pid, PROC_PIDUNIQIDENTIFIERINFO) }
    };
    // The two reads are of one process when its identity is the same on both sides.
    for _ in 0..16 {
        let before = unique()?;
        // SAFETY: the structure is the one of this flavor.
        let process = unsafe { info::<libc::proc_bsdinfo>(pid, libc::PROC_PIDTBSDINFO) }?;
        let after = unique()?;
        if before.unique != after.unique || before.version != after.version {
            continue;
        }
        if process.pbi_status == libc::SZOMB || process.pbi_flags & ENDING != 0 {
            return None;
        }
        return Some(Record {
            started: EPOCH + process.pbi_start_tvsec * 10_000_000 + process.pbi_start_tvusec * 10,
            unique: after.unique,
            version: after.version,
            parent: after.parent,
            parent_version: after.parent_version,
            #[cfg(test)]
            status: process.pbi_status,
        });
    }
    None
}
/// A process's creation time (100 ns since 1601), 0 when it cannot be read or has exited.
pub fn creation_time(pid: u32) -> u64 {
    record(pid).map_or(0, |process| process.started)
}
fn short(pid: u32) -> Option<libc::proc_bsdshortinfo> {
    // SAFETY: the structure is the one of this flavor.
    unsafe { info(pid, libc::PROC_PIDT_SHORTBSDINFO) }
}
/// The user a process runs as.
pub(super) fn owner(pid: u32) -> Option<u32> {
    short(pid).map(|process| process.pbsi_uid)
}

/// A process's sampled CPU and resident memory usage.
pub struct Usage {
    pub started: u64,
    /// Kernel and user CPU time in 100 ns units.
    pub cpu_time: u64,
    pub working_set: u64,
}
pub fn usage(pid: u32) -> Option<Usage> {
    // SAFETY: the structure is the one of this flavor.
    let task = unsafe { info::<libc::proc_taskinfo>(pid, libc::PROC_PIDTASKINFO) }?;
    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_timebase_info(info: *mut Timebase) -> libc::c_int;
    }
    let mut base = Timebase { numer: 0, denom: 0 };
    // SAFETY: the out-pointer is a live local.
    unsafe { mach_timebase_info(&mut base) };
    // The kernel counts in ticks of the processor's clock, which are not nanoseconds here.
    let ticks = u128::from(task.pti_total_user) + u128::from(task.pti_total_system);
    let time = ticks * u128::from(base.numer) / u128::from(base.denom.max(1)) / 100;
    Some(Usage {
        started: record(pid)?.started,
        cpu_time: time as u64,
        working_set: task.pti_resident_size,
    })
}

/// A process's arguments and environment as it was started with them. macOS leaves out the
/// environment of its own programs.
struct Start {
    raw: Vec<u8>,
    arguments: std::ops::Range<usize>,
}
impl Start {
    fn of(pid: u32) -> Option<Self> {
        let mut name = [
            libc::CTL_KERN,
            libc::KERN_PROCARGS2,
            libc::c_int::try_from(pid).ok()?,
        ];
        let mut raw = vec![0u8; 64 * 1024];
        loop {
            let mut size = raw.len();
            // SAFETY: the name and buffer are live and passed with their sizes.
            let result = unsafe {
                libc::sysctl(
                    name.as_mut_ptr(),
                    name.len() as u32,
                    raw.as_mut_ptr().cast(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if result != 0 {
                return None;
            }
            // The kernel cuts the text to the buffer without saying so.
            if size < raw.len() || raw.len() >= 2 * 1024 * 1024 {
                raw.truncate(size);
                return Self::parse(raw);
            }
            let larger = raw.len() * 4;
            raw.resize(larger, 0);
        }
    }
    /// The count of arguments, the program's path, zeroes, the arguments, then the environment.
    fn parse(raw: Vec<u8>) -> Option<Self> {
        let count = u32::from_ne_bytes(raw.get(..4)?.try_into().ok()?) as usize;
        let mut at = 4 + raw[4..].iter().position(|b| *b == 0)?;
        at += raw[at..].iter().position(|b| *b != 0)?;
        let start = at;
        for _ in 0..count {
            at += raw[at..].iter().position(|b| *b == 0)? + 1;
        }
        Some(Self {
            raw,
            arguments: start..at,
        })
    }
    fn first(&self) -> Option<&str> {
        let first = self.raw[self.arguments.clone()].split(|b| *b == 0).next()?;
        std::str::from_utf8(first).ok().filter(|s| !s.is_empty())
    }
    fn environment(&self) -> &[u8] {
        &self.raw[self.arguments.end..]
    }
}
/// A Windows path as Wine gives its programs (`Z:\games\game.exe`).
fn is_windows_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// The processes of this user, or of every user.
pub(super) fn pids(own_only: bool) -> std::io::Result<Vec<u32>> {
    const PROC_ALL_PIDS: u32 = 1;
    const PROC_UID_ONLY: u32 = 4;
    let (kind, value) = if own_only {
        (PROC_UID_ONLY, uid())
    } else {
        (PROC_ALL_PIDS, 0)
    };
    let mut found: Vec<u32> = vec![0; 2048];
    loop {
        let size = size_of_val(found.as_slice()) as libc::c_int;
        // SAFETY: the buffer is live and passed with its size in bytes.
        let used = unsafe { libc::proc_listpids(kind, value, found.as_mut_ptr().cast(), size) };
        if used <= 0 {
            return Err(std::io::Error::last_os_error());
        }
        if used < size {
            found.truncate(used as usize / size_of::<u32>());
            found.retain(|pid| *pid != 0);
            return Ok(found);
        }
        let larger = found.len() * 2;
        found.resize(larger, 0);
    }
}

/// Every running process with its parent, creation time and program name. The creation time is 0
/// for a process of another user, which callers use to leave the system's processes alone.
pub fn processes() -> Result<Vec<butterpollo_session::steam::Process>> {
    process_list(false)
}

/// Exclude other logins before reading their program names.
pub fn session_processes() -> Result<Vec<butterpollo_session::steam::Process>> {
    process_list(true)
}

fn process_list(own_only: bool) -> Result<Vec<butterpollo_session::steam::Process>> {
    let me = uid();
    Ok(pids(own_only)?
        .into_iter()
        .filter_map(|pid| {
            let process = short(pid)?;
            let owned = process.pbsi_uid == me;
            if process.pbsi_status == libc::SZOMB || (own_only && !owned) {
                return None;
            }
            let started = if owned { record(pid)?.started } else { 0 };
            Some(butterpollo_session::steam::Process {
                pid,
                parent: process.pbsi_ppid,
                started,
                name: program_name(pid, &process.pbsi_comm),
            })
        })
        .collect())
}
/// The kernel keeps 15 bytes of a program's name; a longer one is completed from its path.
fn program_name(pid: u32, short: &[libc::c_char]) -> String {
    let short: Vec<u8> = short
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    let short = String::from_utf8_lossy(&short).into_owned();
    if short.len() < 15 {
        return short;
    }
    program_path(pid)
        .and_then(|path| path.rsplit('/').next().map(str::to_owned))
        .filter(|name| name.as_bytes().starts_with(&short.as_bytes()[..12]))
        .unwrap_or(short)
}
fn program_path(pid: u32) -> Option<String> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: the buffer is live and passed with its size.
    let used = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    path.truncate(usize::try_from(used).ok().filter(|used| *used > 0)?);
    Some(String::from_utf8_lossy(&path).into_owned())
}

/// `pid`'s initial environment, empty for one of macOS' own programs. Drop it after querying the
/// needed keys.
pub(crate) fn environment(pid: u32) -> Option<Vec<u8>> {
    let mut start = Start::of(pid)?;
    Some(start.raw.split_off(start.arguments.end))
}

pub(crate) fn variable<'a>(raw: &'a [u8], name: &str) -> Option<&'a str> {
    // Ignore any trailing partial value when hitting the read limit.
    raw.split_inclusive(|b| *b == 0).find_map(|entry| {
        let entry = entry.strip_suffix(&[0])?;
        let value = entry.strip_prefix(name.as_bytes())?.strip_prefix(b"=")?;
        std::str::from_utf8(value).ok()
    })
}

pub fn environment_of(pid: u32, name: &str) -> Option<String> {
    variable(&environment(pid)?, name).map(str::to_owned)
}

/// A process's full program path. For a program Wine runs, the Windows program's own file, found
/// through the prefix's drive links.
pub fn image_path(pid: u32) -> Option<String> {
    let path = program_path(pid);
    if let Some(start) = Start::of(pid)
        && let Some(first) = start.first().filter(|first| is_windows_path(first))
    {
        let rest = first[3..].replace('\\', "/");
        let drive = first[..1].to_ascii_lowercase();
        let file = variable(start.environment(), "WINEPREFIX").and_then(|prefix| {
            Path::new(prefix)
                .join("dosdevices")
                .join(format!("{drive}:"))
                .join(&rest)
                .canonicalize()
                .ok()
        });
        if let Some(file) = file {
            return Some(file.to_string_lossy().into_owned());
        }
        if drive == "z" {
            return Some(format!("/{rest}"));
        }
    }
    path
}

/// Ask `processes` (pid → creation time) to end, wait up to `timeout` for them to exit, then end
/// the rest. An id that now belongs to another process is left alone.
pub fn stop_processes(processes: &BTreeMap<u32, u64>, timeout: Duration) {
    let handles: Vec<_> = processes
        .iter()
        .filter_map(|(pid, started)| {
            if *pid <= 1 || *pid == std::process::id() || *started == 0 {
                return None;
            }
            let handle = Handle::open(*pid).ok()?;
            (handle.record()?.started == *started
                && process_session(*pid).ok()? == current_session().ok()?)
            .then_some(handle)
        })
        .collect();
    for handle in &handles {
        let _ = handle.signal(libc::SIGTERM);
    }
    let end = std::time::Instant::now() + timeout;
    for handle in &handles {
        if !wait_fd(
            handle,
            end.saturating_duration_since(std::time::Instant::now()),
        ) {
            let _ = handle.signal(libc::SIGKILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lines_open_links_and_applications() {
        assert_eq!(command_target("\"/opt/a b/run\" --x"), "/opt/a b/run");
        assert_eq!(command_arguments("\"/opt/a b/run\"  --x y "), "--x y");
        assert_eq!(shell_command("/usr/bin/true a.b"), "/usr/bin/true a.b");
        assert_eq!(
            shell_command("heroic://launch/x'y"),
            "/usr/bin/open 'heroic://launch/x'\\''y'"
        );
        assert_eq!(
            shell_command("cmd /c start \"\" steam://rungameid/1"),
            "/usr/bin/open 'steam://rungameid/1'"
        );
        for unchanged in ["cmd /c start \"\" notepad", "cmd /c steam://x/1", "cmd"] {
            assert_eq!(shell_command(unchanged), unchanged);
        }
        let folder = tempfile::tempdir().unwrap();
        let app = folder.path().join("My Game.app");
        let programs = app.join("Contents/MacOS");
        std::fs::create_dir_all(&programs).unwrap();
        std::fs::copy("/usr/bin/true", programs.join("game")).unwrap();
        let line = format!("\"{}\" -f", app.display());
        assert_eq!(shell_command(&line), line, "a folder without a description");
        for (name, found) in [("game", true), ("missing", false), ("../MacOS/game", false)] {
            std::fs::write(
                app.join("Contents/Info.plist"),
                format!("<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>{name}</string></dict></plist>"),
            )
            .unwrap();
            let program = programs.join("game");
            let expected = if found {
                format!("'{}' -f", program.display())
            } else {
                line.clone()
            };
            assert_eq!(shell_command(&line), expected, "{name}");
        }
    }

    #[test]
    fn a_process_keeps_one_identity_and_loses_it_on_exit() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "/bin/sleep 0.2; exec /bin/sleep 30"])
            .spawn()
            .unwrap();
        let first = record(child.id()).unwrap();
        let started = creation_time(child.id());
        assert_eq!(first.started, started);
        assert!(started <= now() && now() - started < 50_000_000);
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while image_path(child.id()).as_deref() != Some("/bin/sleep") {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
        let second = record(child.id()).unwrap();
        assert_eq!((second.started, second.unique), (started, first.unique));
        assert_ne!(second.version, first.version);
        let row = processes()
            .unwrap()
            .into_iter()
            .find(|p| p.pid == child.id())
            .unwrap();
        assert_eq!((row.name.as_str(), row.started), ("sleep", started));
        assert_eq!(row.parent, std::process::id());
        // Another process with this id: left alone.
        stop_processes(&[(child.id(), started + 1)].into(), Duration::ZERO);
        assert!(child.try_wait().unwrap().is_none());
        stop_processes(&[(child.id(), started)].into(), Duration::from_secs(5));
        assert!(child.wait().is_ok());
        assert_eq!(creation_time(child.id()), 0);
    }

    #[test]
    fn a_process_shows_its_arguments_environment_and_use() {
        let me = std::process::id();
        let start = Start::of(me).unwrap();
        assert_eq!(start.first(), std::env::args().next().as_deref());
        assert_eq!(environment_of(me, "HOME"), std::env::var("HOME").ok());
        assert_eq!(
            image_path(me).map(PathBuf::from),
            std::env::current_exe().unwrap().canonicalize().ok()
        );
        let before = usage(me).unwrap();
        let spin = std::time::Instant::now();
        while spin.elapsed() < Duration::from_millis(200) {
            std::hint::black_box(0);
        }
        let after = usage(me).unwrap();
        // At least most of what this thread spent, in 100 ns; other tests add theirs.
        assert!(after.cpu_time - before.cpu_time > 1_000_000);
        assert!(after.working_set > 1024 * 1024 && after.started == creation_time(me));
        let init = processes().unwrap().into_iter().find(|p| p.pid == 1);
        assert_eq!(
            init.map(|p| (p.started, p.name)),
            Some((0, "launchd".into()))
        );
        assert!(session_processes().unwrap().iter().all(|p| p.started != 0));
    }
}
