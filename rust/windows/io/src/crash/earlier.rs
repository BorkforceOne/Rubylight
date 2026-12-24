//! One line in the log for each crash of an earlier run, at the next start: when it was, the
//! exception's code, the module it happened in with its version, and the place there. A support
//! file then says where Rubylight crashed without the memory dump, which can hold anything.

use super::fault::{Crash, CrashPlace, Dump, Place, dumps};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// Beside the dumps: the names of those that had their line.
const LOGGED: &str = "logged.txt";
/// The names of many more dumps than are kept.
const LONGEST_NOTE: u64 = 64 << 10;

/// A crash of the host itself that no start had seen before.
pub struct Crashed {
    /// Unix time in milliseconds.
    pub stamp: u64,
    /// None: its dump can't be read.
    pub place: Option<CrashPlace>,
}

/// Writes the lines that the dumps in the profile `directory` have not had yet, on a thread of
/// its own: no start waits for a slow disk or a damaged dump. `tell` then gets the newest of
/// them that ended the host, and nothing about a helper: the host went on without it. Nor about
/// one from before an update that may have been a helper's.
pub fn log_earlier(directory: &Path, tell: impl FnOnce(Crashed) + Send + 'static) {
    let crashes = directory.join("crashes");
    let started = std::thread::Builder::new()
        .name("earlier-crashes".into())
        .spawn(move || {
            if let Some(newest) = log_new(&crashes) {
                tell(newest);
            }
        });
    if let Err(error) = started {
        tracing::debug!(%error, "earlier crashes could not be looked up");
    }
}

fn log_new(crashes: &Path) -> Option<Crashed> {
    let mut dumps = dumps(crashes);
    let present: String = dumps.iter().map(|dump| dump.name() + "\n").collect();
    let note = crashes.join(LOGGED);
    let mut logged = String::new();
    if let Ok(file) = File::open(&note) {
        let _ = file.take(LONGEST_NOTE).read_to_string(&mut logged);
    }
    dumps.retain(|dump| logged.lines().all(|name| name != dump.name()));
    if dumps.is_empty() {
        return None;
    }
    // Before a dump is read: whatever that does to this host, the next start does not repeat it.
    // Removed, not written over: a link of that name must not lead the host to another file.
    let noted = match std::fs::remove_file(&note) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => File::create_new(&note).and_then(|mut file| file.write_all(present.as_bytes())),
    };
    if let Err(error) = noted {
        tracing::debug!(%error, "the next start logs the earlier crashes again");
    }
    let mut newest = None;
    for dump in &dumps {
        let crash = dump.read();
        log(dump, crash.as_ref());
        let version = crash.as_ref().and_then(|crash| crash.version.as_deref());
        if dump.by_helper(version) == Some(false) {
            newest = Some(Crashed {
                stamp: dump.stamp,
                place: crash.as_ref().map(Crash::place),
            });
        }
    }
    newest
}

/// Text fields are quoted and escaped in the log, so nothing in a damaged dump breaks the line.
fn log(dump: &Dump, crash: Option<&Crash>) {
    let crashed_at = utc(dump.stamp);
    let pid = dump.pid;
    let helper = dump.helper.then_some(true);
    let Some(Crash { version, exception }) = crash else {
        tracing::error!(
            crashed_at,
            pid,
            helper,
            "an earlier Rubylight process crashed; its dump can't be read"
        );
        return;
    };
    let Some(exception) = exception else {
        tracing::error!(
            crashed_at,
            pid,
            helper,
            rubylight = version,
            "an earlier Rubylight process crashed with a panic; the log of that time says where"
        );
        return;
    };
    let code = exception.code_text();
    let callers = exception
        .callers
        .iter()
        .map(Place::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    match &exception.place {
        Some(place) => tracing::error!(
            crashed_at,
            pid,
            helper,
            rubylight = version,
            code,
            module = place.module,
            module_version = place.version,
            offset = place.offset_text(),
            callers,
            "an earlier Rubylight process crashed"
        ),
        None => tracing::error!(
            crashed_at,
            pid,
            helper,
            rubylight = version,
            code,
            address = format!("{:#x}", exception.address),
            callers,
            "an earlier Rubylight process crashed at an address in no module"
        ),
    }
}

/// `2026-12-17T20:15:03.123Z`. A time beyond every calendar stays the number it is.
fn utc(ms: u64) -> String {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .ok()
        .and_then(|time| time.format(&Rfc3339).ok())
        .unwrap_or_else(|| ms.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::fault::tests::{base, dump_of, dump_with};
    use super::*;

    /// 17 December 2026, 20:15:03.123 UTC.
    const EVENING: u64 = 1_797_538_503_123;

    fn paths() -> Vec<String> {
        [
            r"C:\Users\Ann Lee\Rubylight\butterpollo.exe",
            r"C:\Users\Ann Lee\Overlays\overlay.dll",
            r"C:\Windows\System32\nvwgf2umx.dll",
        ]
        .map(str::to_owned)
        .into()
    }
    /// What a start with the folder `crashes` writes into its log.
    fn lines(crashes: &Path) -> Vec<String> {
        start(crashes).0
    }
    /// And the crash it tells the console of.
    fn start(crashes: &Path) -> (Vec<String>, Option<Crashed>) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("log");
        let file = File::create(&path).unwrap();
        let note = crashes.join(LOGGED);
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_target(false)
            .with_ansi(false)
            .with_writer(move || {
                assert!(note.exists(), "a dump was read before it was noted");
                file.try_clone().unwrap()
            })
            .finish();
        let crash = tracing::subscriber::with_default(subscriber, || log_new(crashes));
        let log = std::fs::read_to_string(path).unwrap();
        let lines = log.lines().map(|line| line.trim().to_owned()).collect();
        (lines, crash)
    }

    #[test]
    fn the_console_hears_of_the_newest_crash_that_ended_the_host() {
        let folder = tempfile::tempdir().unwrap();
        let dump = |name: &str, bytes: &[u8]| {
            std::fs::write(folder.path().join(name), bytes).unwrap();
        };
        let driver = dump_with(&paths(), base(2) + 0xd17, &[base(0) + 0x8f0]);
        dump("butterpollo.7.1.dmp", b"MDMP");
        dump("butterpollo.8.2.dmp", &driver);
        dump("butterpollo.helper.9.3.dmp", &driver);
        let (lines, crash) = start(folder.path());
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(!lines[1].contains("helper"), "{lines:?}");
        assert!(lines[2].contains("pid=9 helper=true "), "{lines:?}");
        let crash = crash.unwrap();
        assert_eq!(crash.stamp, 2);
        assert_eq!(
            crash.place,
            Some(CrashPlace {
                rubylight: Some("v8.2.0.0".into()),
                code: Some("0xC0000005".into()),
                module: Some("nvwgf2umx.dll".into()),
                module_version: Some("v32.0.15.9174".into()),
                offset: Some("0xd17".into()),
                own: false,
            })
        );
        // Told once, and a helper's crash alone not at all.
        dump("butterpollo.helper.9.4.dmp", &driver);
        let (lines, crash) = start(folder.path());
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(crash.is_none());
    }

    #[test]
    fn a_crash_before_the_update_is_told_only_if_it_was_surely_the_host() {
        let folder = tempfile::tempdir().unwrap();
        for (stamp, version, told) in [
            (1, [8, 0, 3], false),
            (2, [8, 1, 1], false),
            (3, [8, 1, 2], true),
            (4, [8, 2, 0], true),
            (5, [9, 0, 0], true),
        ] {
            std::fs::write(
                folder.path().join(format!("butterpollo.7.{stamp}.dmp")),
                dump_of(version, &paths(), base(2), &[]),
            )
            .unwrap();
            // The log has its line either way.
            let (lines, crash) = start(folder.path());
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(crash.map(|crash| crash.stamp), told.then_some(stamp));
        }
    }

    #[test]
    fn a_crash_has_one_line_that_says_where_and_only_one() {
        let folder = tempfile::tempdir().unwrap();
        let crashes = folder.path().join("crashes");
        assert!(lines(&crashes).is_empty());
        std::fs::create_dir(&crashes).unwrap();
        assert!(lines(&crashes).is_empty());
        assert!(!crashes.join(LOGGED).exists());
        let dump = |pid: u32, stamp: u64, bytes: &[u8]| {
            std::fs::write(
                crashes.join(format!("butterpollo.{pid}.{stamp}.dmp")),
                bytes,
            )
            .unwrap();
        };
        let driver = dump_with(
            &paths(),
            base(2) + 0xd17,
            &[7, base(1) + 0x20, base(0) + 0x8f0],
        );
        dump(4321, EVENING, &driver);
        let line = concat!(
            "ERROR an earlier Rubylight process crashed ",
            r#"crashed_at="2026-12-17T20:15:03.123Z" pid=4321 rubylight="v8.2.0.0" "#,
            r#"code="0xC0000005" module="nvwgf2umx.dll" module_version="v32.0.15.9174" "#,
            r#"offset="0xd17" callers="overlay.dll+0x20, butterpollo.exe+0x8f0""#,
        );
        assert_eq!(lines(&crashes), [line]);
        assert!(lines(&crashes).is_empty(), "the second start repeats it");

        // Three more until the next start, the oldest first; the clock was set back.
        dump(7, EVENING - 1, b"MDMP");
        dump(99, EVENING - 2, &dump_with(&paths(), 0x10, &[base(0) + 1]));
        // A panic's dump has no exception: here its stream is of a kind nobody knows.
        let mut panic = driver;
        panic[32 + 12] = 0xff;
        dump(5, EVENING - 3, &panic);
        assert_eq!(
            lines(&crashes),
            [
                concat!(
                    "ERROR an earlier Rubylight process crashed with a panic; the log of that ",
                    r#"time says where crashed_at="2026-12-17T20:15:03.12Z" pid=5 rubylight="v8.2.0.0""#,
                ),
                concat!(
                    "ERROR an earlier Rubylight process crashed at an address in no module ",
                    r#"crashed_at="2026-12-17T20:15:03.121Z" pid=99 rubylight="v8.2.0.0" "#,
                    r#"code="0xC0000005" address="0x10" callers="butterpollo.exe+0x1""#,
                ),
                concat!(
                    "ERROR an earlier Rubylight process crashed; its dump can't be read ",
                    r#"crashed_at="2026-12-17T20:15:03.122Z" pid=7"#,
                ),
            ]
        );
        assert!(lines(&crashes).is_empty());
    }

    #[test]
    fn a_damaged_name_stays_in_its_line() {
        let folder = tempfile::tempdir().unwrap();
        let mut paths = paths();
        paths[2] = "C:\\x\\a\r\n2026-12-23T10:00:00Z ERROR \"b".into();
        std::fs::write(
            folder
                .path()
                .join(format!("butterpollo.1.{}.dmp", u64::MAX)),
            dump_with(&paths, base(2), &[]),
        )
        .unwrap();
        let lines = lines(folder.path());
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains(r#"module="a\r\n2026-12-23T10:00:00Z ERROR \"b""#));
        assert!(lines[0].contains(r#"crashed_at="18446744073709551615""#));
    }

    #[test]
    fn the_note_holds_the_dumps_there_are_and_no_others() {
        let folder = tempfile::tempdir().unwrap();
        let note = folder.path().join(LOGGED);
        std::fs::write(&note, "butterpollo.1.1.dmp\nbutterpollo.1.2.dmp\n").unwrap();
        for dump in ["butterpollo.1.2.dmp", "butterpollo.1.3.dmp"] {
            std::fs::write(folder.path().join(dump), "").unwrap();
        }
        assert_eq!(lines(folder.path()).len(), 1);
        assert_eq!(
            std::fs::read_to_string(note).unwrap(),
            "butterpollo.1.2.dmp\nbutterpollo.1.3.dmp\n"
        );
    }

    #[test]
    fn a_file_that_only_has_the_notes_name_is_left_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let (note, other) = (folder.path().join(LOGGED), folder.path().join("other"));
        // Longer than any note, and the dump's name stands past that.
        let text = "x\n".repeat(LONGEST_NOTE as usize / 2) + "butterpollo.1.2.dmp\n";
        std::fs::write(&other, &text).unwrap();
        std::fs::hard_link(&other, &note).unwrap();
        std::fs::write(folder.path().join("butterpollo.1.2.dmp"), "").unwrap();
        assert_eq!(lines(folder.path()).len(), 1);
        assert!(std::fs::read_to_string(other).unwrap() == text);
        assert_eq!(
            std::fs::read_to_string(note).unwrap(),
            "butterpollo.1.2.dmp\n"
        );
    }
}
