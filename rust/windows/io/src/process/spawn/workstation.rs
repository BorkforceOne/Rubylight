//! Narrow SYSTEM-console launch of the fixed workstation helper in a verified
//! signed-in user's session, and the jobs around it and its programs.
//!
//! The worker's own job lets a process leave it if its creator asks for that. Only the worker does,
//! for an app from the Store: Windows puts every copy of one into a group of its own, and a job of
//! ours around it would be in the way (see `identity::launch`). Every other program starts in a job
//! of its own inside the worker's, which never allows it. Windows goes by that innermost job, so
//! neither such a program nor what it starts leaves it on its own. The job is there to clean up,
//! not to hold a program against its own account, which can name the worker as a parent too.

use super::super::{Process, owned, raw, wide};
use super::{AttributeList, command_line, environment, environment_block, job_object};
use crate::process::{console_session, current_session, is_system, process_session};
use crate::user_folder::Impersonation;
use crate::workstation::supervisor::{LaunchTarget, valid_pipe_id};
use crate::workstation::{
    identity::{self, TokenEvidence},
    query_session_connection,
};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_session::workstation::supervisor::RefusalStep;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    mem::size_of,
    os::windows::io::OwnedHandle,
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_TIMEOUT},
        Security::{DuplicateTokenEx, SecurityIdentification, TOKEN_ALL_ACCESS, TokenPrimary},
        System::{
            JobObjects::{
                AssignProcessToJobObject, IsProcessInJob, JOB_OBJECT_LIMIT,
                JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            RemoteDesktop::{WTS_CONNECTSTATE_CLASS, WTSActive, WTSQueryUserToken},
            Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CREATE_SUSPENDED,
                CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, DETACHED_PROCESS,
                PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
                ResumeThread, STARTF_USESHOWWINDOW, STARTUPINFOEXW, STARTUPINFOW, TerminateProcess,
                WaitForSingleObject,
            },
        },
    },
    core::{BOOL, PCWSTR, PWSTR},
};

const PROTOCOL_CONSOLE: u16 = 0;

#[cfg(test)]
mod job_tests;
pub(crate) mod lifetime;

/// A process just created, before anything vouches for it.
struct Started {
    process: OwnedHandle,
    thread: OwnedHandle,
    pid: u32,
}

impl Process {
    /// Duplicate into the pinned process object, never a PID reopened by name.
    pub(crate) fn provision_workstation_image(
        &self,
        image: &crate::workstation::identity::ApprovedExecutable,
    ) -> Result<(u64, [u8; 32])> {
        use std::os::windows::io::AsHandle;
        image.duplicate_for_worker(self.handle.as_handle())
    }

    /// Only for the worker's job from [`helper_job`]. Keep all processes in
    /// the job. A broker crash must not discard the user's work once an app
    /// can run. An app from the Store may go on leaving it.
    pub(crate) fn preserve_workstation_applications(&self) -> Result<()> {
        keep_worker_job(&self.job)
    }
}

/// A pending app belongs to the worker job and to its own short-lived
/// rollback job. Even after an earlier app started, a crash while waiting
/// for a new confirmation must discard this suspended instance only.
pub(crate) struct ApplicationJob(OwnedHandle);

impl ApplicationJob {
    pub(crate) fn new() -> Result<Self> {
        job_object(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE).map(Self)
    }

    pub(crate) fn with_startup(
        &self,
        create: impl FnOnce(*const STARTUPINFOW) -> Result<()>,
    ) -> Result<()> {
        let jobs = [raw(&self.0)];
        let mut attributes = AttributeList(Vec::new());
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                ..Default::default()
            },
            lpAttributeList: attributes.initialize(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?,
        };
        // STARTUPINFOEXW starts with STARTUPINFOW; cast from the full struct so
        // provenance covers `lpAttributeList` when `EXTENDED_STARTUPINFO_PRESENT`
        // reads past `StartupInfo`. Both the attribute buffer and its job handle
        // array outlive the creation call.
        create((&raw const startup).cast::<STARTUPINFOW>())
    }

    /// Whether `process` is in this very job. That it is in some job proves nothing: Windows
    /// can have one of its own around every process.
    pub(crate) fn holds(&self, process: &OwnedHandle) -> Result<bool> {
        let mut held = BOOL::default();
        // SAFETY: both owned handles and the output live through the query.
        unsafe { IsProcessInJob(raw(process), Some(raw(&self.0)), &mut held) }
            .context("cannot verify workstation job membership")?;
        Ok(held.as_bool())
    }

    pub(crate) fn process_ids(&self) -> Result<Vec<u32>> {
        crate::process::control::job_process_ids(&self.0)
    }

    /// The program goes on when this handle closes. It stays in the job.
    pub(crate) fn preserve(&self) -> Result<()> {
        set_limits(&self.0, JOB_OBJECT_LIMIT(0))
    }
}

/// The job of a helper of ours, ended with the host. Only the worker starts programs.
fn helper_job(is_worker: bool) -> Result<OwnedHandle> {
    job_object(if is_worker {
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK
    } else {
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    })
}

fn keep_worker_job(job: &OwnedHandle) -> Result<()> {
    set_limits(job, JOB_OBJECT_LIMIT_BREAKAWAY_OK)
}

fn set_limits(job: &OwnedHandle, flags: JOB_OBJECT_LIMIT) -> Result<()> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: the job is owned and the sized limits live through the call.
    unsafe {
        SetInformationJobObject(
            raw(job),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )?;
    }
    Ok(())
}

pub(super) fn spawn_helper(target: &LaunchTarget, pipe_id: &str) -> Result<Process> {
    ensure!(valid_pipe_id(pipe_id), "invalid workstation helper pipe id");
    target.recheck()?;
    validate_host()?;

    let token = limited_token(target)?;
    let program =
        std::env::current_exe().context("cannot locate the workstation helper executable")?;
    let is_worker = target.is_worker();
    let args = helper_arguments(is_worker, std::process::id(), pipe_id);
    let flags = helper_flags(is_worker);
    let env = environment_block(environment(Some(&token))?, &BTreeMap::new())?;
    let job = helper_job(is_worker)?;
    let started = start(&token, &program, &args, &env, flags)
        .context("cannot start the workstation helper")?;
    let process = Process {
        handle: started.process,
        job,
        pid: started.pid,
    };
    let thread = started.thread;
    let launched = (|| -> Result<()> {
        // Ask before our own job is around it.
        let left_in_a_job = is_worker && lifetime::in_a_job(raw(&process.handle))?;
        enclose(&process.job, &process.handle)?;
        if left_in_a_job {
            // The service host normally has its own kill-on-close job, which the worker left.
            // Refuse to nest it inside a surviving outer job that could still discard user
            // documents, during host teardown or whenever its owner likes.
            lifetime::check(|| {
                let args = [OsString::from(lifetime::READ_JOB)];
                let running = PROCESS_CREATION_FLAGS(flags.0 & !CREATE_SUSPENDED.0);
                start(&token, &program, &args, &env, running)
                    .context("cannot start the reader of the workstation worker's job")
            })?;
        }
        verify_launched_process(&process.handle, process.pid, target)?;
        target.recheck()?;
        validate_host()?;
        // SAFETY: `thread` is this suspended child's owned primary thread handle.
        if unsafe { ResumeThread(raw(&thread)) } != 1 {
            bail!("cannot resume the workstation helper process");
        }
        Ok(())
    })();
    if let Err(error) = launched {
        // SAFETY: `process.handle` is this child's owned process handle; terminating it
        // cleans up the suspended or unverified child.
        unsafe {
            let _ = TerminateProcess(raw(&process.handle), 1);
        }
        return Err(error);
    }
    Ok(process)
}

/// A copy of a program at the PC that never runs. It ends with this.
pub(crate) struct SuspendedCopy(Option<Started>);

impl SuspendedCopy {
    /// As the PC's signed-in user would start `program`, but suspended and in no job of ours.
    ///
    /// The host acts as that user while Windows creates it. SYSTEM itself may open every program
    /// from the Store, and Windows then starts it as an ordinary one, without its package.
    pub(crate) fn create(target: &LaunchTarget, program: &Path) -> Result<Self> {
        ensure!(!target.is_worker(), "not the PC's own session");
        target.recheck()?;
        validate_host()?;
        let token = limited_token(target)?;
        let flags = suspended_flags() | CREATE_BREAKAWAY_FROM_JOB;
        let env = environment_block(environment(Some(&token))?, &BTreeMap::new())?;
        let started = start_as(&token, program, &[], &env, flags, Some(&token))?;
        Ok(Self(Some(started)))
    }

    pub(crate) fn verified_process(&self, target: &LaunchTarget) -> Result<&OwnedHandle> {
        let copy = self.0.as_ref().context("missing rehearsal process")?;
        verify_launched_process(&copy.process, copy.pid, target)?;
        Ok(&copy.process)
    }

    pub(crate) fn end(&mut self) -> Result<()> {
        if let Some(copy) = self.0.take() {
            identity::end_suspended_copy(&copy.thread, &copy.process)?;
        }
        Ok(())
    }
}

impl Drop for SuspendedCopy {
    fn drop(&mut self) {
        // Last resort if the worker connection disappears before the explicit check.
        let _ = self.end();
    }
}

/// The token of the user `target` names, never an elevated one.
fn limited_token(target: &LaunchTarget) -> Result<OwnedHandle> {
    let session = target.session();
    let account_sid = target.account_sid();
    let logon_luid = target.logon_luid();
    validate_expected_identity(session, account_sid, logon_luid)?;

    let queried = query_user_token(session)?;
    let queried_facts = identity::read_token(&queried)?;
    validate_token_facts(&queried_facts, session, account_sid, logon_luid)?;
    let token = duplicate_primary(&queried)?;
    drop(queried);
    let duplicated_facts = identity::read_token(&token)?;
    validate_token_facts(&duplicated_facts, session, account_sid, logon_luid)?;
    Ok(token)
}

/// Put our own job around a helper that has not run yet.
fn enclose(job: &OwnedHandle, helper: &OwnedHandle) -> Result<()> {
    // SAFETY: both handles are owned and live for the synchronous job assignment.
    unsafe { AssignProcessToJobObject(raw(job), raw(helper)) }.context(RefusalStep::HelperJob)
}

/// Start this executable with `args` in the session of `token`, on the user's desktop.
fn start(
    token: &OwnedHandle,
    program: &Path,
    args: &[OsString],
    env: &[u16],
    flags: PROCESS_CREATION_FLAGS,
) -> Result<Started> {
    start_as(token, program, args, env, flags, None)
}
fn start_as(
    token: &OwnedHandle,
    program: &Path,
    args: &[OsString],
    env: &[u16],
    flags: PROCESS_CREATION_FLAGS,
    acting: Option<&OwnedHandle>,
) -> Result<Started> {
    let line = command_line(program, args)?;
    let program = wide(program.as_os_str())?;
    let mut line = wide(OsStr::new(&line))?;
    let mut desktop: Vec<u16> = "winsta0\\default\0".encode_utf16().collect();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: 0,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    let _user = Impersonation::begin(acting)?;
    // SAFETY: `token` is the validated primary user token; `program`, `line`, `env`,
    // `desktop`, and `startup` are NUL-terminated or sized live locals that outlive the
    // call; `info` is a writable local; no handles are inherited and no stdio is set.
    unsafe {
        CreateProcessAsUserW(
            Some(raw(token)),
            PCWSTR(program.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            Some(env.as_ptr().cast()),
            PCWSTR::null(),
            &startup,
            &mut info,
        )
    }
    .context(RefusalStep::HelperStart)?;
    Ok(Started {
        process: owned(info.hProcess),
        thread: owned(info.hThread),
        pid: info.dwProcessId,
    })
}

fn suspended_flags() -> PROCESS_CREATION_FLAGS {
    CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT
}

fn helper_flags(is_worker: bool) -> PROCESS_CREATION_FLAGS {
    let flags = suspended_flags();
    // The existing service job permits an independent lifetime. Only the
    // fixed worker uses it. DETACHED_PROCESS keeps the CUI worker console-free so AttachConsole can
    // inspect an integrated limited-user terminal without ERROR_ACCESS_DENIED.
    if is_worker {
        flags | DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB
    } else {
        flags | CREATE_NO_WINDOW
    }
}

fn helper_arguments(is_worker: bool, parent_pid: u32, pipe_id: &str) -> [OsString; 3] {
    [
        OsString::from(if is_worker {
            "--workstation-worker"
        } else {
            "--workstation-owner"
        }),
        OsString::from(parent_pid.to_string()),
        OsString::from(pipe_id),
    ]
}

fn validate_host() -> Result<()> {
    ensure!(
        is_system(),
        "workstation helpers can only be started by the SYSTEM service"
    );
    identity::ensure_no_thread_impersonation("launcher")?;
    let current = current_session()?;
    let console = console_session();
    let (state, protocol) = query_session_connection(current)?;
    validate_host_console(current, console, state, protocol)
}

fn validate_host_console(
    current: u32,
    console: u32,
    state: WTS_CONNECTSTATE_CLASS,
    protocol: u16,
) -> Result<()> {
    ensure!(
        console != 0 && console != u32::MAX && current == console,
        "workstation helpers start only from the active physical console"
    );
    ensure!(
        state == WTSActive && protocol == PROTOCOL_CONSOLE,
        "workstation helpers start only from the active physical console"
    );
    Ok(())
}

fn query_user_token(session: u32) -> Result<OwnedHandle> {
    let mut token = HANDLE::default();
    // SAFETY: `session` was validated; `token` is a live out-pointer and the returned
    // handle is owned once on success.
    unsafe { WTSQueryUserToken(session, &mut token) }
        .context("cannot query the signed-in user for the workstation session")?;
    Ok(owned(token))
}

fn duplicate_primary(token: &OwnedHandle) -> Result<OwnedHandle> {
    let mut primary = HANDLE::default();
    // SAFETY: `token` is an open validated primary token; Windows writes one owned handle
    // to `primary` on success.
    unsafe {
        DuplicateTokenEx(
            raw(token),
            TOKEN_ALL_ACCESS,
            None,
            SecurityIdentification,
            TokenPrimary,
            &mut primary,
        )
    }?;
    Ok(owned(primary))
}

fn validate_expected_identity(session: u32, account_sid: &str, logon_luid: u64) -> Result<()> {
    ensure!(
        session != 0 && session != u32::MAX,
        "workstation helper target session is invalid"
    );
    ensure!(
        identity::valid_user_sid(account_sid),
        "workstation helper target account is invalid"
    );
    ensure!(
        logon_luid != 0,
        "workstation helper target logon identity is missing"
    );
    Ok(())
}

fn validate_token_facts(
    facts: &TokenEvidence,
    session: u32,
    account_sid: &str,
    logon_luid: u64,
) -> Result<()> {
    identity::validate_limited_token(facts, session, "launcher")?;
    ensure!(
        facts.account_sid == account_sid && facts.authentication_id == logon_luid,
        "workstation helper token does not match the launch target"
    );
    Ok(())
}

fn validate_process_identity(
    actual_session: u32,
    token: &TokenEvidence,
    session: u32,
    account_sid: &str,
    logon_luid: u64,
) -> Result<()> {
    validate_token_facts(token, session, account_sid, logon_luid)?;
    ensure!(
        actual_session == session,
        "workstation helper process session does not match the launch target"
    );
    Ok(())
}

fn verify_launched_process(process: &OwnedHandle, pid: u32, target: &LaunchTarget) -> Result<()> {
    // SAFETY: `process` is this child's owned handle; a zero timeout only observes it.
    let state = unsafe { WaitForSingleObject(raw(process), 0) };
    ensure!(
        state == WAIT_TIMEOUT,
        "workstation helper process exited before resume"
    );
    let actual_session = process_session(pid)?;
    let facts = identity::token_evidence(raw(process))?;
    validate_process_identity(
        actual_session,
        &facts,
        target.session(),
        target.account_sid(),
        target.logon_luid(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::RemoteDesktop::{WTSConnected, WTSDisconnected};

    const SID: &str = "S-1-5-21-1000-2000-3000-1001";

    fn valid_token() -> TokenEvidence {
        TokenEvidence {
            account_sid: SID.into(),
            session_id: 2,
            authentication_id: 0x1234,
            elevated: false,
            primary: true,
        }
    }

    #[test]
    fn only_the_suspended_worker_has_an_independent_job_lifetime() {
        let base = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT;
        assert_eq!(helper_flags(false), base | CREATE_NO_WINDOW);
        assert_eq!(
            helper_flags(true),
            base | DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB
        );
    }

    #[test]
    fn helper_arguments_are_fixed_and_ordered() {
        let worker = helper_arguments(true, 4242, "pipe-1");
        assert_eq!(
            worker,
            [
                OsString::from("--workstation-worker"),
                OsString::from("4242"),
                OsString::from("pipe-1"),
            ]
        );
        let owner = helper_arguments(false, 4242, "pipe-2");
        assert_eq!(
            owner,
            [
                OsString::from("--workstation-owner"),
                OsString::from("4242"),
                OsString::from("pipe-2"),
            ]
        );
    }

    #[test]
    fn host_console_must_be_active_and_physical() {
        assert!(validate_host_console(1, 1, WTSActive, PROTOCOL_CONSOLE).is_ok());
        for (current, console, state, protocol) in [
            (2, 1, WTSActive, PROTOCOL_CONSOLE),
            (1, 1, WTSActive, 2),
            (1, 1, WTSDisconnected, PROTOCOL_CONSOLE),
            (1, 1, WTSConnected, PROTOCOL_CONSOLE),
            (0, 0, WTSActive, PROTOCOL_CONSOLE),
            (u32::MAX, u32::MAX, WTSActive, PROTOCOL_CONSOLE),
        ] {
            assert!(
                validate_host_console(current, console, state, protocol).is_err(),
                "accepted current={current} console={console} state={state:?} protocol={protocol}"
            );
        }
    }

    #[test]
    fn token_must_match_limited_primary_user_identity() {
        assert!(validate_token_facts(&valid_token(), 2, SID, 0x1234).is_ok());

        let mut elevated = valid_token();
        elevated.elevated = true;
        assert!(validate_token_facts(&elevated, 2, SID, 0x1234).is_err());

        let mut impersonated = valid_token();
        impersonated.primary = false;
        assert!(validate_token_facts(&impersonated, 2, SID, 0x1234).is_err());

        for system_sid in ["S-1-5-18", "S-1-5-19", "S-1-5-20", "S-1-5-80-1"] {
            let mut system = valid_token();
            system.account_sid = system_sid.into();
            assert!(
                validate_token_facts(&system, 2, system_sid, 0x1234).is_err(),
                "accepted service account {system_sid}"
            );
        }

        let mut wrong_sid = valid_token();
        wrong_sid.account_sid = "S-1-5-21-1000-2000-3000-1002".into();
        assert!(validate_token_facts(&wrong_sid, 2, SID, 0x1234).is_err());

        let mut wrong_session = valid_token();
        wrong_session.session_id = 3;
        assert!(validate_token_facts(&wrong_session, 2, SID, 0x1234).is_err());

        let mut wrong_logon = valid_token();
        wrong_logon.authentication_id = 0x5678;
        assert!(validate_token_facts(&wrong_logon, 2, SID, 0x1234).is_err());

        let mut zero_logon = valid_token();
        zero_logon.authentication_id = 0;
        assert!(validate_token_facts(&zero_logon, 2, SID, 0).is_err());

        assert!(validate_token_facts(&valid_token(), 0, SID, 0x1234).is_err());
        assert!(validate_token_facts(&valid_token(), 2, "not-a-sid", 0x1234).is_err());
    }

    #[test]
    fn process_session_and_token_must_match_before_resume() {
        assert!(validate_process_identity(2, &valid_token(), 2, SID, 0x1234).is_ok());
        assert!(validate_process_identity(3, &valid_token(), 2, SID, 0x1234).is_err());
        let mut elevated = valid_token();
        elevated.elevated = true;
        assert!(validate_process_identity(2, &elevated, 2, SID, 0x1234).is_err());
    }
}
