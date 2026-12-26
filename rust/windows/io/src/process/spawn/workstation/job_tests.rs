//! Native job lifetime proof using suspended copies of the test executable.
//! Only the copies that read or judge a job run, and nothing else of them.
//! No desktop or service settings are changed.

use super::super::{JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_BREAKAWAY_OK};
use super::*;
use crate::workstation::refusal::status;
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use windows::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, WAIT_OBJECT_0},
    System::{
        JobObjects::QueryInformationJobObject,
        Threading::{
            CreateProcessW, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, OpenProcessToken,
            PROC_THREAD_ATTRIBUTE_PARENT_PROCESS,
        },
    },
};

struct Suspended(OwnedHandle);

impl Drop for Suspended {
    fn drop(&mut self) {
        // SAFETY: this test created the suspended process itself and owns
        // the original handle. The primary thread has never been resumed.
        unsafe {
            if WaitForSingleObject(raw(&self.0), 0) == WAIT_TIMEOUT {
                let _ = TerminateProcess(raw(&self.0), 0);
                let _ = WaitForSingleObject(raw(&self.0), 5000);
            }
        }
    }
}

fn pending_copy(job: &ApplicationJob) -> Result<Suspended> {
    let exe = wide(std::env::current_exe()?.as_os_str())?;
    let mut info = PROCESS_INFORMATION::default();
    job.with_startup(|startup| {
        // SAFETY: the path and job attribute list live across creation.
        // No command, alternate token or inherited handle is supplied.
        unsafe {
            CreateProcessW(
                PCWSTR(exe.as_ptr()),
                None,
                None,
                None,
                false,
                CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
                None,
                PCWSTR::null(),
                startup,
                &mut info,
            )?;
        }
        Ok(())
    })?;
    let child = Suspended(owned(info.hProcess));
    drop(owned(info.hThread));
    ensure!(job.holds(&child.0)?, "missing pending application job");
    Ok(child)
}

#[test]
#[ignore = "Windows local process lifetime check, creates two suspended test copies"]
fn dropping_a_pending_job_discards_only_its_own_suspended_copy() -> Result<()> {
    let committed = ApplicationJob::new()?;
    let first = pending_copy(&committed)?;
    committed.preserve()?;
    drop(committed);
    let pending = ApplicationJob::new()?;
    // It is in a job, but not in this one.
    assert!(lifetime::in_a_job(raw(&first.0))?);
    assert!(!pending.holds(&first.0)?);
    let second = pending_copy(&pending)?;
    drop(pending);
    // SAFETY: the test owns both process handles and performs bounded waits.
    unsafe {
        assert_eq!(WaitForSingleObject(raw(&second.0), 5000), WAIT_OBJECT_0);
        assert_eq!(WaitForSingleObject(raw(&first.0), 0), WAIT_TIMEOUT);
    }
    Ok(())
}

#[test]
#[ignore = "Windows local process lifetime check, creates two suspended test copies"]
fn ending_a_hung_helper_keeps_the_programs_in_its_job() -> Result<()> {
    let job = ApplicationJob::new()?;
    let helper = pending_copy(&job)?;
    let program = pending_copy(&job)?;
    job.preserve()?;
    let helper = Process {
        // SAFETY: the owned handle is live, and the call has no other input.
        pid: unsafe { windows::Win32::System::Threading::GetProcessId(raw(&helper.0)) },
        handle: helper.0.try_clone()?,
        job: job.0,
    };
    assert!(helper.exit_code()?.is_none());
    helper.stop_alone()?;
    assert!(helper.exit_code()?.is_some());
    helper.stop_alone()?;
    drop(helper);
    // SAFETY: the test owns this handle and performs one bounded wait.
    unsafe { assert_eq!(WaitForSingleObject(raw(&program.0), 0), WAIT_TIMEOUT) };
    Ok(())
}

/// Tells a copy of this test program that the jobs it needs are around it.
const INSIDE: &str = "RUBYLIGHT_TEST_IN_PARENT_JOB";
/// The limits of the job that the service keeps the host in.
const SERVICE: JOB_OBJECT_LIMIT =
    JOB_OBJECT_LIMIT(JOB_OBJECT_LIMIT_BREAKAWAY_OK.0 | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE.0);

fn only(test: &str) -> Vec<OsString> {
    let name = format!("process::spawn::workstation::job_tests::{test}");
    ["--exact", "--ignored", "--nocapture", &name]
        .map(OsString::from)
        .into()
}

/// What `spawn_helper` does with a worker, with this process's own token.
fn copy(args: &[OsString], flags: PROCESS_CREATION_FLAGS) -> Result<Started> {
    let program = std::env::current_exe()?;
    let line = command_line(&program, args)?;
    let mut line = wide(OsStr::new(&line))?;
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: the command line and the startup information are live locals across the call,
    // `info` is writable, and no handle is inherited.
    unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            None,
            PCWSTR::null(),
            &startup,
            &mut info,
        )
    }?;
    Ok(Started {
        process: owned(info.hProcess),
        thread: owned(info.hThread),
        pid: info.dwProcessId,
    })
}

#[test]
fn a_refused_start_and_a_refused_job_each_name_their_step() -> Result<()> {
    let step = |error: &anyhow::Error| {
        assert!(status(error).is_some(), "no Windows error in {error:?}");
        error.downcast_ref::<RefusalStep>().copied()
    };
    let mut token = HANDLE::default();
    // SAFETY: the pseudo handle needs no closing, and `token` is a writable local that is owned
    // once below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut token) }?;
    let missing = std::env::temp_dir().join("no such program of Rubylight's tests.exe");
    let env = environment_block(environment(None)?, &BTreeMap::new())?;
    let start = start(&owned(token), &missing, &[], &env, helper_flags(false));
    let start = start.err().context("a missing program was started")?;
    assert_eq!(step(&start), Some(RefusalStep::HelperStart));

    // Windows puts no job around a process that has ended.
    let ended = Suspended(copy(&[], CREATE_NO_WINDOW | CREATE_SUSPENDED)?.process);
    // SAFETY: this test started the copy, which never ran, and owns its handle.
    unsafe {
        TerminateProcess(raw(&ended.0), 0)?;
        assert_eq!(WaitForSingleObject(raw(&ended.0), 5000), WAIT_OBJECT_0);
    }
    let job = job_object(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
    let job = enclose(&job, &ended.0)
        .err()
        .context("an ended process was taken")?;
    assert_eq!(step(&job), Some(RefusalStep::HelperJob));
    Ok(())
}

#[test]
#[ignore = "the reader that judge_workers_inside_the_jobs starts"]
fn read_the_job_around_this_copy() {
    if std::env::var_os(INSIDE).is_some() {
        std::process::exit(lifetime::read_job() as i32);
    }
}

#[test]
#[ignore = "the host that a_worker_is_refused_only_in_a_job_that_can_end_it starts"]
fn judge_workers_inside_the_jobs() -> Result<()> {
    if std::env::var_os(INSIDE).is_none() {
        return Ok(());
    }
    // The parent puts its jobs around this process before it says go.
    std::io::stdin().read_line(&mut String::new())?;
    let left = helper_flags(true);
    let stayed = PROCESS_CREATION_FLAGS(left.0 & !CREATE_BREAKAWAY_FROM_JOB.0);
    for (name, flags) in [("left", left), ("stayed", stayed)] {
        // It never runs, so its arguments don't matter.
        let worker = Suspended(copy(&[], flags)?.process);
        assert!(lifetime::in_a_job(raw(&worker.0))?);
        let running = PROCESS_CREATION_FLAGS(flags.0 & !CREATE_SUSPENDED.0);
        let judged = lifetime::check(|| copy(&only("read_the_job_around_this_copy"), running));
        match judged {
            Ok(()) => println!("@{name} accepted@"),
            Err(error) => println!(
                "@{name} {:?} {:?}@",
                error.downcast_ref::<RefusalStep>(),
                status(&error)
            ),
        }
    }
    Ok(())
}

/// The host as the service starts it, inside an outer job with the limits `outer`.
fn judged_inside(outer: JOB_OBJECT_LIMIT) -> Result<String> {
    let jobs = [job_object(outer)?, job_object(SERVICE)?];
    let mut host = std::process::Command::new(std::env::current_exe()?)
        .args(only("judge_workers_inside_the_jobs"))
        .env(INSIDE, "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    for job in &jobs {
        // SAFETY: both handles are open for the call.
        let held = unsafe { AssignProcessToJobObject(raw(job), HANDLE(host.as_raw_handle())) };
        if let Err(error) = held {
            let _ = host.kill();
            let _ = host.wait();
            bail!("cannot put the test host in its jobs: {error}");
        }
    }
    writeln!(host.stdin.take().context("no input")?, "go")?;
    let mut said = String::new();
    host.stdout
        .take()
        .context("no output")?
        .read_to_string(&mut said)?;
    ensure!(host.wait()?.success(), "the test host failed: {said}");
    let answers: Vec<_> = said.split('@').skip(1).step_by(2).collect();
    Ok(answers.join(", "))
}

#[test]
fn a_worker_is_refused_only_in_a_job_that_can_end_it() -> Result<()> {
    let service = "stayed Some(WorkerJob) Some(10240)";
    // As with Modern Standby: a job without limits that nobody can leave (#364).
    assert_eq!(
        judged_inside(JOB_OBJECT_LIMIT(0))?,
        format!("left accepted, {service}")
    );
    // Out of the service's job, but still in somebody's who can end it.
    assert_eq!(
        judged_inside(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?,
        format!("left Some(WorkerJob) Some(8192), {service}")
    );
    Ok(())
}

fn limits(job: &OwnedHandle) -> Result<JOB_OBJECT_LIMIT> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: the job is owned and the sized output lives through the call.
    unsafe {
        QueryInformationJobObject(
            Some(raw(job)),
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            None,
        )?;
    }
    Ok(limits.BasicLimitInformation.LimitFlags)
}

/// A suspended copy that Windows takes for a child of `parent`, so `parent`'s job decides. This is
/// how a program that never runs here can still start one.
fn child_of(parent: &Suspended, flags: PROCESS_CREATION_FLAGS) -> windows::core::Result<Suspended> {
    let exe = wide(std::env::current_exe().unwrap().as_os_str()).unwrap();
    let parents = [raw(&parent.0)];
    let mut attributes = AttributeList(Vec::new());
    let startup = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            ..Default::default()
        },
        lpAttributeList: attributes
            .initialize(PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, &parents)
            .unwrap(),
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: the path, the attribute list and the parent's handle live across creation.
    unsafe {
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            None,
            None,
            None,
            false,
            CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT | flags,
            None,
            PCWSTR::null(),
            (&raw const startup).cast::<STARTUPINFOW>(),
            &mut info,
        )?;
    }
    drop(owned(info.hThread));
    Ok(Suspended(owned(info.hProcess)))
}

fn within(process: &Suspended, job: &OwnedHandle) -> bool {
    let mut assigned = BOOL::default();
    // SAFETY: both owned handles and the output are live.
    unsafe { IsProcessInJob(raw(&process.0), Some(raw(job)), &mut assigned) }.unwrap();
    assigned.as_bool()
}

#[test]
fn only_the_workers_own_job_ever_lets_a_process_leave() -> Result<()> {
    let kill = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    assert_eq!(limits(&helper_job(false)?)?, kill);
    let worker = helper_job(true)?;
    assert_eq!(limits(&worker)?, kill | JOB_OBJECT_LIMIT_BREAKAWAY_OK);
    keep_worker_job(&worker)?;
    assert_eq!(limits(&worker)?, JOB_OBJECT_LIMIT_BREAKAWAY_OK);
    let app = ApplicationJob::new()?;
    assert_eq!(limits(&app.0)?, kill);
    app.preserve()?;
    assert_eq!(limits(&app.0)?, JOB_OBJECT_LIMIT(0));
    Ok(())
}

/// Suspended copies of the test program stand for the worker, an ordinary program and an app from
/// the Store. None of them ever runs.
#[test]
fn a_store_app_leaves_the_workers_job_and_an_ordinary_programs_child_can_not() -> Result<()> {
    let job = helper_job(true)?;
    let outside = ApplicationJob::new()?;
    let worker = pending_copy(&outside)?;
    // SAFETY: both handles are owned and live for the synchronous assignment.
    unsafe { AssignProcessToJobObject(raw(&job), raw(&worker.0)) }?;
    let away = CREATE_BREAKAWAY_FROM_JOB;
    let same = PROCESS_CREATION_FLAGS(0);
    let app = ApplicationJob::new()?;
    let ordinary = child_of(&worker, same)?;
    // SAFETY: as above.
    unsafe { AssignProcessToJobObject(raw(&app.0), raw(&ordinary.0)) }?;
    // As before a program ever ran, and as from the first one on.
    for kept in [false, true] {
        if kept {
            keep_worker_job(&job)?;
            app.preserve()?;
        }
        let store = child_of(&worker, away)?;
        assert!(!within(&store, &job), "kept: {kept}");
        assert!(within(&child_of(&worker, same)?, &job), "kept: {kept}");
        let child = child_of(&ordinary, same)?;
        assert!(within(&child, &job) && within(&child, &app.0));
        match child_of(&ordinary, away) {
            Err(error) => assert_eq!(error.code(), ERROR_ACCESS_DENIED.to_hresult()),
            Ok(child) => assert!(within(&child, &job) && within(&child, &app.0)),
        }
    }
    Ok(())
}
