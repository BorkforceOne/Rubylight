//! The approved programs of Work, held only while a Work session needs them.
//!
//! The host opens them when a session starts and lets go when it ends, so that
//! an app can update itself while Work is closed. During a session nobody can
//! replace one: the host holds the file, and the worker opens and holds it
//! again under its own limited account. A background game's program is opened
//! once, by the order to start it, and stays open until the game ends.

use super::super::{identity::ApprovedExecutable, identity::FileStamp, refusal};
use super::{LaunchTarget, Login};
use anyhow::{Result, ensure};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{rtsp::Negotiated, workstation::app_video::AppVideo};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;

/// How long a session's start waits for an updater or a virus scanner to finish
/// with a program, for all of them together.
const PATIENCE: Duration = Duration::from_secs(2);

/// An executable approved by trusted local policy. No caller-supplied path,
/// command, environment or remote configuration enters the helper channel.
#[derive(Clone)]
pub struct ApprovedApplication {
    pub(super) console: Login,
    pub(super) id: u64,
    pub(super) program: Program,
    pub(super) video: AppVideo,
}

impl ApprovedApplication {
    /// `image` is only looked at. The next session opens the program again.
    pub fn new(
        id: u64,
        image: &ApprovedExecutable,
        negotiated: &Negotiated,
        config: &Config,
    ) -> Result<Self> {
        ensure!(id != 0, "invalid workstation application");
        Ok(Self {
            console: LaunchTarget::owner()?.console,
            id,
            program: Program::seen(image)?,
            video: AppVideo::project(negotiated, config)?,
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

/// One approved file: what it was at the last look, and the hold on it.
#[derive(Clone)]
pub(super) struct Program {
    path: PathBuf,
    seen: FileStamp,
    pub(super) held: Option<ApprovedExecutable>,
}

/// What opening a program for a session found.
#[derive(Debug, PartialEq, Eq)]
enum Opened {
    AsBefore,
    /// Another file, or the same one written since the last look.
    Changed,
}

impl Program {
    fn seen(image: &ApprovedExecutable) -> Result<Self> {
        Ok(Self {
            path: image.path().into(),
            seen: image.stamp()?,
            held: None,
        })
    }

    pub(super) fn same_file(&self, other: &Self) -> bool {
        self.seen.same_file(&other.seen)
    }

    /// Every check of [`ApprovedExecutable::pin`] runs again. A file that is
    /// only in use at the moment is worth waiting for until `until`.
    fn open(&mut self, until: Instant) -> Result<Opened> {
        self.held = None;
        let image = patiently(&self.path, until)?;
        let seen = image.stamp()?;
        let before = std::mem::replace(&mut self.seen, seen);
        self.held = Some(image);
        Ok(if before == seen {
            Opened::AsBefore
        } else {
            Opened::Changed
        })
    }
}

/// Until when a start that begins now waits for programs that are in use.
pub fn patience_ends() -> Instant {
    Instant::now() + PATIENCE
}

/// [`ApprovedExecutable::pin`], waiting until `until` for a program that is only
/// in use: an updater or a virus scanner has it for a moment.
pub fn patiently(path: &Path, until: Instant) -> Result<ApprovedExecutable> {
    loop {
        match ApprovedExecutable::pin(path) {
            Err(error) if in_use(&error) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn in_use(error: &anyhow::Error) -> bool {
    refusal::status(error) == Some(ERROR_SHARING_VIOLATION.to_hresult().0)
}

/// Open every program for a new session. Returns those it goes on without.
pub(super) fn open(apps: &mut [ApprovedApplication]) -> Vec<u64> {
    open_programs(apps.iter_mut().map(|app| (app.id, &mut app.program)))
}

fn open_programs<'a>(programs: impl Iterator<Item = (u64, &'a mut Program)>) -> Vec<u64> {
    let until = patience_ends();
    let mut open: Vec<&Program> = vec![];
    let mut missing = vec![];
    for (id, program) in programs {
        let status = match program.open(until) {
            Ok(opened) if !open.iter().any(|other| other.same_file(program)) => {
                if opened == Opened::Changed {
                    tracing::info!(
                        application = id,
                        "an approved program has changed since Work last opened it"
                    );
                }
                open.push(program);
                continue;
            }
            // Two entries that became the same file. One running copy is one entry's.
            Ok(_) => {
                program.held = None;
                None
            }
            Err(error) => refusal::status(&error),
        };
        tracing::warn!(
            application = id,
            status,
            "Work starts without a program it can't open now"
        );
        missing.push(id);
    }
    missing
}

/// Let go, so that the apps can be updated until the next session starts.
pub(super) fn release(apps: &mut [ApprovedApplication]) {
    for app in apps {
        app.program.held = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Installed, WorkerLink};
    use super::*;
    use butterpollo_session::workstation::supervisor::{Launcher, RefusalReason};
    use std::fs;

    struct Folder {
        _temp: tempfile::TempDir,
        path: PathBuf,
    }

    impl Folder {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let path = fs::canonicalize(temp.path()).unwrap();
            let path = path.to_str().unwrap().trim_start_matches(r"\\?\").into();
            Self { _temp: temp, path }
        }

        /// A small file of the test's own. Nothing here is ever started.
        fn program(&self, name: &str) -> (PathBuf, Program) {
            let path = self.path.join(name);
            fs::write(&path, b"MZ old").unwrap();
            let program = Program::seen(&ApprovedExecutable::pin(&path).unwrap()).unwrap();
            (path, program)
        }
    }

    fn update(path: &Path) -> std::io::Result<()> {
        let fresh = path.with_extension("new");
        fs::write(&fresh, b"MZ a newer version")?;
        fs::rename(fresh, path)
    }

    #[test]
    fn a_program_can_be_updated_except_while_a_session_holds_it() {
        let folder = Folder::new();
        let (path, mut program) = folder.program("app.exe");
        update(&path).unwrap();
        for _ in 0..2 {
            assert_eq!(open_programs([(7, &mut program)].into_iter()), [0; 0]);
            assert!(update(&path).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"MZ a newer version");
            program.held = None;
            update(&path).unwrap();
        }
    }

    /// The installed launcher with one program per file, as the host makes it.
    fn installed(programs: Vec<Program>, link: WorkerLink, needs_one: bool) -> Installed {
        let console = Login {
            session: 1,
            time: 23,
            sid: "account".into(),
            luid: 19,
        };
        let negotiated = Negotiated {
            whole_frames: true,
            ..Default::default()
        };
        let config = Config::parse("encoder = qsv").unwrap();
        let video = AppVideo::project(&negotiated, &config).unwrap();
        let apps = (7..)
            .zip(programs)
            .map(|(id, program)| ApprovedApplication {
                console: console.clone(),
                id,
                program,
                video: video.clone(),
            });
        Installed {
            apps: apps.collect(),
            link,
            playback: false,
            microphone: false,
            needs_one,
        }
    }

    #[test]
    fn work_holds_its_programs_from_the_start_to_the_end_of_each_session() {
        let folder = Folder::new();
        let (mail, first) = folder.program("mail.exe");
        let (notes, second) = folder.program("notes.exe");
        let link = WorkerLink::default();
        let mut work = installed(vec![first, second], link.clone(), true);
        for _ in 0..2 {
            work.open_programs().unwrap();
            assert_eq!(link.left_out(), [0; 0]);
            assert!(update(&mail).is_err() && update(&notes).is_err());
            work.finish_applications();
            update(&mail).unwrap();
            update(&notes).unwrap();
        }

        fs::remove_file(&mail).unwrap();
        work.open_programs().unwrap();
        assert_eq!(link.left_out(), [7]);
        assert!(update(&notes).is_err());
        work.finish_applications();

        // Nothing to show: refused by name, unless the whole desktop is asked for.
        fs::remove_file(&notes).unwrap();
        let refused = Err(RefusalReason::Application.into_error());
        assert_eq!(work.open_programs(), refused);
        work.needs_one = false;
        assert_eq!(work.open_programs(), Ok(()));
        assert_eq!(link.left_out(), [7, 8]);
    }

    #[test]
    fn a_game_keeps_the_file_its_order_opened_until_it_ends() {
        let folder = Folder::new();
        let (path, mut program) = folder.program("game.exe");
        program.held = Some(ApprovedExecutable::pin(&path).unwrap());
        let mut game = installed(vec![program], WorkerLink::default().for_game(7), true);
        game.open_programs().unwrap();
        assert!(update(&path).is_err());
        game.finish_applications();
        update(&path).unwrap();
    }

    #[test]
    fn a_program_that_is_gone_or_doubled_is_left_out_and_the_others_open() {
        let folder = Folder::new();
        let (_, mut mail) = folder.program("mail.exe");
        let (gone, mut notes) = folder.program("notes.exe");
        let (twin, mut paint) = folder.program("paint.exe");
        fs::remove_file(&gone).unwrap();
        fs::remove_file(&twin).unwrap();
        fs::hard_link(&mail.path, &twin).unwrap();
        let mut session = || {
            let programs = [(1, &mut mail), (2, &mut notes), (3, &mut paint)];
            let missing = open_programs(programs.into_iter());
            let held = [&mail, &notes, &paint].map(|program| program.held.is_some());
            for program in [&mut mail, &mut notes, &mut paint] {
                program.held = None;
            }
            (missing, held)
        };
        assert_eq!(session(), (vec![2, 3], [true, false, false]));
        // The update is through: the next session has it again.
        fs::write(&gone, b"MZ new").unwrap();
        fs::remove_file(&twin).unwrap();
        fs::write(&twin, b"MZ new").unwrap();
        assert_eq!(session(), (vec![], [true; 3]));
    }

    #[test]
    fn a_changed_program_is_noticed_once_also_when_written_in_place() {
        let folder = Folder::new();
        let (path, mut program) = folder.program("app.exe");
        let mut look = || {
            let found = program.open(Instant::now()).unwrap();
            program.held = None;
            found
        };
        assert_eq!(look(), Opened::AsBefore);
        fs::write(&path, b"MZ written into the same file").unwrap();
        assert_eq!([look(), look()], [Opened::Changed, Opened::AsBefore]);
        update(&path).unwrap();
        assert_eq!([look(), look()], [Opened::Changed, Opened::AsBefore]);
    }

    #[test]
    fn a_file_in_use_is_tried_again_and_a_missing_one_is_not() {
        let folder = Folder::new();
        let (path, mut program) = folder.program("app.exe");
        let writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert!(in_use(&program.open(Instant::now()).unwrap_err()));
        let updater = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(writer);
        });
        program
            .open(Instant::now() + Duration::from_secs(30))
            .unwrap();
        updater.join().unwrap();
        program.held = None;

        fs::remove_file(&path).unwrap();
        let started = Instant::now();
        let error = program.open(started + Duration::from_secs(30)).unwrap_err();
        assert!(!in_use(&error) && started.elapsed() < Duration::from_secs(10));
    }
}
