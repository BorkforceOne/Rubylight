//! Pin each approved executable for a session, and reopen local policy
//! paths at the next sign-in so upgrades between sessions take effect.
//! Only the platform launcher can turn an opened image into a worker grant.
use anyhow::Result;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

/// Platform checks stay with the native executable handle. A stamp can
/// describe an update to a file without changing its identity.
pub trait Image<S>: Sized {
    fn describe(&self) -> Result<(&Path, S)>;
    fn reopen(path: &Path, until: Instant) -> Result<Self>;
    fn same_file(a: &S, b: &S) -> bool;
    fn status(error: &anyhow::Error) -> Option<i32> {
        error.downcast_ref::<std::io::Error>()?.raw_os_error()
    }
}

/// One approved file: what it was at the last look, and the hold on it.
#[derive(Clone)]
pub struct Program<I, S> {
    path: PathBuf,
    seen: S,
    pub held: Option<I>,
}

/// What opening a program for a session found.
#[derive(Debug, PartialEq, Eq)]
pub enum Opened {
    AsBefore,
    /// Another file, or the same one written since the last look.
    Changed,
}

impl<I: Image<S>, S: PartialEq> Program<I, S> {
    pub fn seen(image: &I) -> Result<Self> {
        let (path, seen) = image.describe()?;
        Ok(Self {
            path: path.into(),
            seen,
            held: None,
        })
    }

    pub fn same_file(&self, other: &Self) -> bool {
        I::same_file(&self.seen, &other.seen)
    }

    /// Every native eligibility check runs again. A file that is
    /// only in use at the moment is worth waiting for until `until`.
    pub fn open(&mut self, until: Instant) -> Result<Opened> {
        self.held = None;
        let image = I::reopen(&self.path, until)?;
        let (_, seen) = image.describe()?;
        let before = std::mem::replace(&mut self.seen, seen);
        self.held = Some(image);
        Ok(if before == self.seen {
            Opened::AsBefore
        } else {
            Opened::Changed
        })
    }
}

/// Keep the first approval of each distinct file. One missing program
/// cannot keep the other programs from starting.
pub fn open_programs<'a, I: Image<S> + 'a, S: PartialEq + 'a>(
    programs: impl Iterator<Item = (u64, &'a mut Program<I, S>)>,
    until: Instant,
) -> Vec<u64> {
    let mut open: Vec<&Program<I, S>> = vec![];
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
            Err(error) => I::status(&error),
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
