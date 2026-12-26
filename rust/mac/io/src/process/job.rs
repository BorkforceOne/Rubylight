//! Everything one command started, as Windows' job objects group it.
//!
//! A command's first process leads a login session (`setsid`) of its own. A process belongs to
//! the command when it is in that session, when the kernel says a known member started it, or when
//! it carries the command's environment marker. A session has no identity but its leader's process
//! id, which another program may get later, so it counts only while it is provably this one.
//!
//! A process whose parent ended before this host looked and that hides its environment, as macOS'
//! own programs do, is missed once it left the session or no known member is left in it. It then
//! runs on; a stranger is never ended.
use super::{
    control::wait_fd,
    handle::Handle,
    inspect::{Record, environment, pids, record, variable},
    launch::Child,
};
use std::{
    collections::BTreeSet,
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// The variable that marks the processes of a command. Its value names the host process and the
/// command.
pub(super) const MARKER: &str = "RUBYLIGHT_JOB";

/// Members seen so far, by the kernel's unique ids, which are never given twice.
#[derive(Default)]
struct Known {
    processes: BTreeSet<u64>,
    /// Each version a member had: a child keeps its parent's when the parent is gone.
    versions: BTreeSet<u32>,
    /// The members the leader left when it ended were looked for.
    left: bool,
    /// The leader's status was collected, so its process id may be another program's.
    collected: bool,
}

/// A read-only membership check for a particular launch. Holding one for a process lookup cannot
/// keep the command alive.
#[derive(Clone)]
pub struct Group {
    pub(super) marker: String,
    leader: Option<(u32, Arc<Handle>)>,
    known: Arc<Mutex<Known>>,
}

impl Group {
    /// The live processes of the command.
    pub fn members(&self) -> Vec<u32> {
        self.select(pids(true).unwrap_or_default())
    }
    /// The caller already has this login's process list.
    pub fn members_in(&self, processes: &[butterpollo_session::steam::Process]) -> Vec<u32> {
        self.select(processes.iter().map(|process| process.pid).collect())
    }
    /// Whether the process that has the id `pid` now is the command's.
    pub fn contains(&self, pid: u32) -> bool {
        self.members().contains(&pid)
    }

    /// The leader's exit code once it ended. Collecting it frees the leader's process id, so what
    /// is in its session is noted first, and nobody looks for members meanwhile.
    pub(super) fn collect(&self, child: &Child) -> std::io::Result<Option<u32>> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if !known.left {
            self.select_known(&mut known, pids(true).unwrap_or_default());
            known.left = true;
        }
        let code = child.try_wait();
        known.collected = !matches!(code, Ok(None));
        code
    }

    fn select(&self, pids: Vec<u32>) -> Vec<u32> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        self.select_known(&mut known, pids)
    }
    fn select_known(&self, known: &mut Known, pids: Vec<u32>) -> Vec<u32> {
        let Some((leader, handle)) = &self.leader else {
            return vec![];
        };
        let mut found: Vec<(u32, Record)> = pids
            .into_iter()
            .filter_map(|pid| Some((pid, record(pid)?)))
            .filter(|(_, process)| process.unique >= handle.unique())
            .collect();
        // Unique ids only grow, so every parent comes before its children.
        found.sort_by_key(|(_, process)| process.unique);
        // No process id is given away while its process was not collected or a session has it, and
        // nothing can enter another's session. So the session is the command's while the leader
        // was not collected, and as long as a known member is in it. Otherwise it may be a
        // stranger's, and a member that only the session shows is rather missed.
        let session = !known.collected
            || found.iter().any(|(pid, process)| {
                known.processes.contains(&process.unique)
                    && in_session(*pid, process.unique, *leader)
            });
        found.retain(|(pid, process)| {
            let member = process.unique == handle.unique()
                || known.processes.contains(&process.unique)
                || known.processes.contains(&process.parent)
                || known.versions.contains(&process.parent_version)
                || (session && in_session(*pid, process.unique, *leader))
                || environment(*pid)
                    .is_some_and(|raw| variable(&raw, MARKER) == Some(self.marker.as_str()));
            if member {
                known.processes.insert(process.unique);
                known.versions.insert(process.version);
            }
            member
        });
        found.into_iter().map(|(pid, _)| pid).collect()
    }
}
/// Whether this very process is in the login session of `leader`.
fn in_session(pid: u32, unique: u64, leader: u32) -> bool {
    // SAFETY: getsid takes no pointers.
    let session = unsafe { libc::getsid(pid as libc::pid_t) };
    u32::try_from(session) == Ok(leader) && record(pid).is_some_and(|now| now.unique == unique)
}

pub(super) struct Job {
    pub group: Group,
}
impl Job {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        static STARTED: LazyLock<u64> = LazyLock::new(|| super::creation_time(std::process::id()));
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Self {
            group: Group {
                marker: format!("{}.{:x}.{id}", std::process::id(), *STARTED),
                leader: None,
                known: Arc::default(),
            },
        }
    }
    pub fn lead(&mut self, pid: u32, handle: Arc<Handle>) {
        self.group.leader = Some((pid, handle));
    }
    pub fn members(&self) -> Vec<u32> {
        self.group.members()
    }
    pub fn wait_empty(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while let Some(pid) = self.members().into_iter().next() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            // A game saving on exit can take seconds. Wait for a member to leave before looking
            // at every process again.
            match Handle::open(pid) {
                Ok(handle) if self.group.contains(pid) => {
                    if !wait_fd(&handle, left) {
                        return false;
                    }
                }
                // It is just ending, or cannot be watched.
                _ => std::thread::sleep(left.min(Duration::from_millis(10))),
            }
        }
        true
    }
    pub fn signal(&self, number: i32) -> bool {
        let mut sent = false;
        for pid in self.members() {
            sent |= self.signal_one(pid, number);
        }
        sent
    }
    /// The id is looked at again with the process held: it may be another's by now.
    pub fn signal_one(&self, pid: u32, number: i32) -> bool {
        Handle::open(pid)
            .is_ok_and(|handle| self.group.contains(pid) && handle.signal(number).is_ok())
    }
    /// End every process. One that starts another while this runs is caught on the next pass.
    pub fn kill(&self) {
        for _ in 0..8 {
            if !self.signal(libc::SIGKILL) {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Process;
    use super::*;
    use std::collections::BTreeMap;

    fn leaving(command: &str) -> Process {
        let process =
            Process::shell_leaving_children(command, None, false, &BTreeMap::new()).unwrap();
        assert_eq!(process.wait(Duration::from_secs(5)).unwrap(), 0);
        process
    }

    /// As when the kernel gives the id of a command's ended leader to a stranger that makes itself
    /// a session, starts programs in it and ends.
    #[test]
    fn a_strangers_session_with_the_leaders_id_is_not_the_commands() {
        let ended = leaving("exit 0");
        let stranger = leaving("sleep 42 & exit 0");
        let theirs = stranger.process_ids().unwrap();
        assert_eq!(theirs.len(), 1);
        let mut group = ended.group();
        group.leader = Some((stranger.pid, ended.handle.clone()));
        assert!(in_session(
            theirs[0],
            record(theirs[0]).unwrap().unique,
            stranger.pid
        ));
        assert!(group.members().is_empty());
        assert!(!group.contains(theirs[0]));
        stranger.stop().unwrap();
    }

    #[test]
    fn a_program_started_after_the_leader_ended_is_still_the_commands() {
        // What starts `sleep 43` is gone before anybody looks.
        let process = leaving("(sleep 0.3; (sleep 43 &); exec sleep 44) & exit 0");
        std::thread::sleep(Duration::from_millis(500));
        let end = Instant::now() + Duration::from_secs(5);
        while process.active_processes().unwrap() != 2 {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
        process.stop().unwrap();
        assert_eq!(process.active_processes().unwrap(), 0);
    }
}
