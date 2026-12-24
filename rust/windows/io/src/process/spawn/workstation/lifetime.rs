//! Whether the job a new worker is still in may end the user's programs.
//!
//! The worker is started so that it leaves the service's own job, which ends everything in it
//! with the host. That alone doesn't mean that it is in no job: with Modern Standby, Windows'
//! Desktop Activity Moderator keeps the processes of a sign-in in jobs of its own, which nobody
//! can leave (#364). Such a job has no limits and is no danger. One that ends its programs is,
//! whoever made it, so what counts is the limits of the job and not that there is one.
//!
//! Windows tells a job's limits only to who holds the job, or to a process that is in it. The
//! host holds none of these jobs, and the worker has our private job around it before it runs.
//! So the host starts a copy of itself for a moment, by the same way as the worker: it is left
//! in the same job, reads the limits and ends with them as its exit code. On a PC where the
//! worker is in no job, nothing is started.
//!
//! The copy runs with the worker's token. Who may interfere with it can end the worker as well,
//! and only their own programs are at stake. Only the nearest job answers. Windows names no job
//! further out.

use super::{Started, raw};
use crate::workstation::refusal::{Number, at};
use anyhow::{Context, Result, ensure};
use butterpollo_session::workstation::supervisor::RefusalStep;
use std::{mem::size_of, os::windows::io::OwnedHandle, time::Duration};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        System::{
            JobObjects::*,
            Threading::{
                GetCurrentProcess, GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
            },
        },
    },
    core::BOOL,
};

/// The only argument of the copy that reads the limits.
pub(crate) const READ_JOB: &str = "--workstation-job";
/// Marks an exit code as an answer. Neither a crash nor a refused start ends with it.
const ANSWER: u32 = 0x5200_0000;
const ANSWER_MASK: u32 = 0xff00_0000;
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Limits that end a job's programs, or refuse them processes or memory. The others only slow
/// programs down or allow something.
const HARMFUL: u32 = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.0
    | JOB_OBJECT_LIMIT_PROCESS_TIME.0
    | JOB_OBJECT_LIMIT_JOB_TIME.0
    | JOB_OBJECT_LIMIT_ACTIVE_PROCESS.0
    | JOB_OBJECT_LIMIT_PROCESS_MEMORY.0
    | JOB_OBJECT_LIMIT_JOB_MEMORY.0;

pub(super) fn in_a_job(process: HANDLE) -> Result<bool> {
    let mut in_job = BOOL::default();
    // SAFETY: the caller's process handle and the output live through the query.
    unsafe { IsProcessInJob(process, None, &mut in_job)? };
    Ok(in_job.as_bool())
}

/// Refuse a worker that was left in a job which can end it. `start` starts [`READ_JOB`] with the
/// worker's own token and flags, but running.
pub(super) fn check(start: impl FnOnce() -> Result<Started>) -> Result<()> {
    let reader = Reader(start().context(RefusalStep::WorkerJobUnread)?.process);
    // SAFETY: the owned process handle stays open for the wait and the query, and `code` is a
    // writable local.
    let code = unsafe {
        let ended = WaitForSingleObject(raw(&reader.0), READ_TIMEOUT.as_millis() as u32);
        let mut code = 0;
        if ended == WAIT_OBJECT_0 {
            GetExitCodeProcess(raw(&reader.0), &mut code)?;
        }
        code
    };
    judge(code)
}

fn judge(code: u32) -> Result<()> {
    if code & ANSWER_MASK != ANSWER {
        return Err(at(
            RefusalStep::WorkerJobUnread,
            "the limits of the workstation worker's job are unknown",
        ))
        .context(Number(code as i32));
    }
    let limits = code & !ANSWER_MASK;
    if limits & HARMFUL != 0 {
        return Err(at(
            RefusalStep::WorkerJob,
            "the workstation worker is in a job that can end the user's programs",
        ))
        .context(Number(limits as i32));
    }
    Ok(())
}

/// What the copy started with [`READ_JOB`] ends with.
pub(crate) fn read_job() -> u32 {
    own_limits().map_or(1, |limits| ANSWER | limits)
}

/// The limits of the nearest job this process is in, none without a job.
fn own_limits() -> Result<u32> {
    // SAFETY: GetCurrentProcess returns a pseudo handle and has no preconditions.
    if !in_a_job(unsafe { GetCurrentProcess() })? {
        return Ok(0);
    }
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: a null job asks about this process's own job; `limits` is a writable local of the
    // size passed.
    unsafe {
        QueryInformationJobObject(
            None,
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            None,
        )?;
    }
    let limits = limits.BasicLimitInformation.LimitFlags.0;
    ensure!(limits & ANSWER_MASK == 0, "unknown job limits");
    Ok(limits)
}

/// The copy only reads. Never leave one behind that hangs.
struct Reader(OwnedHandle);

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: this is the owned handle of the copy. Ending one that is over does nothing.
        unsafe {
            let _ = TerminateProcess(raw(&self.0), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workstation::refusal::status;

    fn step(code: u32) -> Option<(RefusalStep, Option<i32>)> {
        let error = judge(code).err()?;
        Some((*error.downcast_ref().unwrap(), status(&error)))
    }

    #[test]
    fn only_a_job_that_can_end_the_users_programs_is_refused() {
        for harmless in [
            0,
            JOB_OBJECT_LIMIT_BREAKAWAY_OK.0,
            JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK.0,
            JOB_OBJECT_LIMIT_PRIORITY_CLASS.0 | JOB_OBJECT_LIMIT_SCHEDULING_CLASS.0,
            JOB_OBJECT_LIMIT_WORKINGSET.0 | JOB_OBJECT_LIMIT_AFFINITY.0,
        ] {
            assert_eq!(step(ANSWER | harmless), None, "{harmless:#x}");
        }
        let service = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.0 | JOB_OBJECT_LIMIT_BREAKAWAY_OK.0;
        for harmful in [
            service,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.0,
            JOB_OBJECT_LIMIT_PROCESS_TIME.0,
            JOB_OBJECT_LIMIT_JOB_TIME.0,
            JOB_OBJECT_LIMIT_ACTIVE_PROCESS.0,
            JOB_OBJECT_LIMIT_PROCESS_MEMORY.0,
            JOB_OBJECT_LIMIT_JOB_MEMORY.0,
        ] {
            let refused = Some((RefusalStep::WorkerJob, Some(harmful as i32)));
            assert_eq!(step(ANSWER | harmful), refused, "{harmful:#x}");
        }
    }

    #[test]
    fn a_copy_that_gave_no_answer_vouches_for_nothing() {
        // Ended by us or somebody else, refused to start, crashed, blocked by Windows.
        for code in [0, 1, 2, 101, 259, 0xc000_0005, 0xc000_0142, 0x4001_0004] {
            let unread = Some((RefusalStep::WorkerJobUnread, Some(code as i32)));
            assert_eq!(step(code), unread, "{code:#x}");
        }
    }
}
