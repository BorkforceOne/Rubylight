//! Worker-side launch of one locally approved desktop executable with no
//! parameters in the already verified limited child worker's own session.
//!
//! [`ApprovedExecutable::pin`] is a local, trusted-allowlist constructor: no
//! path or command comes from a remote protocol. It accepts only an absolute
//! local fixed-drive `.exe` path, rejects network/UNC/device/verbatim paths,
//! alternate data streams, traversal and malformed components, opens every
//! ancestor without following reparse points and keeps it open, and holds the
//! executable open read-only without write or delete sharing. Only that keeps
//! Windows from replacing the file or moving its folders; an open ancestor
//! alone keeps nobody from anything. The handle's file identity and final path
//! are verified before every use.
//!
//! [`WorkerIdentity::prepare_application`] creates one inert suspended child
//! with `CreateProcessW` using the worker's own limited token, a quoted
//! program path and no arguments, no inherited handles, no shell or
//! activation attributes, no console window, no alternate token and no
//! desktop override. It requires inherited membership in the worker's job.
//! The broker owns that job's lifetime and keeps running apps alive when the
//! worker exits.
//!
//! An app from the Store is the one exception, and only the host can mark a
//! program as one, after Windows named its package. Windows puts each copy of
//! such an app into a group of its own, which is a job too. Were it inside
//! ours, Windows would refuse Work's copy while the app is open at the PC, or
//! put the person's own copy into Work's job. So the worker creates it outside
//! its job and puts it into none. Before it runs it has to be in a job, but
//! not in the worker's. It ends with Work's sign-out like every other app.
//!
//! The returned process is pinned through
//! [`WorkerIdentity::bind_process`]/[`WorkerIdentity::recheck_process`] and
//! checked for the exact process object and executable before the primary
//! thread is resumed. Dropping a prepared application aborts only this owned
//! still-suspended child; a running process is never terminated. Errors and
//! diagnostics contain no paths or identifiers.

mod provision;

use super::{
    BoundProcess, WorkerIdentity, ensure_no_thread_impersonation, owned, package, process_creation,
    raw, token_evidence, valid_process_pid,
};
use crate::process::{ApplicationJob, own_job_process_ids};
use crate::workstation::store_apps::Found;
use anyhow::{Context, Result, bail, ensure};
use butterpollo_session::workstation::store_app::StoreProgram;
use std::{
    ffi::OsStr, mem::size_of, os::windows::io::OwnedHandle, path::Path, sync::Arc, time::Instant,
};
use windows::{
    Win32::{
        Foundation::WAIT_OBJECT_0,
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
            FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FILE_STANDARD_INFO, FILE_TYPE_DISK, FileBasicInfo, FileIdInfo,
            FileStandardInfo, GETFINALPATHNAMEBYHANDLE_FLAGS, GetDriveTypeW,
            GetFileInformationByHandleEx, GetFileType, GetFinalPathNameByHandleW, OPEN_EXISTING,
            SYNCHRONIZE, VOLUME_NAME_NT,
        },
        System::{
            JobObjects::IsProcessInJob,
            Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateProcessW,
                EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetProcessId,
                PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_NAME_NATIVE,
                QueryFullProcessImageNameW, ResumeThread, STARTUPINFOW, SuspendThread,
                TerminateProcess, WaitForSingleObject,
            },
            WindowsProgramming::DRIVE_FIXED,
        },
    },
    core::{BOOL, PCWSTR, PWSTR},
};

const MAX_PATH_UNITS: usize = 32767;

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    volume: u64,
    id: [u8; 16],
}

/// Tells two looks at one path apart: another file, or the same one written
/// in between. It grants nothing, it only says that something changed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workstation) struct FileStamp {
    identity: FileIdentity,
    size: i64,
    written: i64,
}

impl FileStamp {
    pub(in crate::workstation) fn same_file(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}

struct PinnedExecutable {
    _ancestors: Vec<OwnedHandle>,
    file: OwnedHandle,
    drive_root: String,
    launch_path: String,
    nt_path: Vec<u16>,
    identity: FileIdentity,
    /// An app from the Store, by the word of the host.
    store: bool,
}

/// One executable explicitly approved by the local trusted allowlist. The
/// held handles prevent replacement, in-place writes, deletion and ancestor
/// renames for the lifetime of the pin.
#[derive(Clone)]
pub struct ApprovedExecutable {
    inner: Arc<PinnedExecutable>,
}

/// One inspected, inert, suspended child process belonging to a verified
/// worker. It becomes a normal [`BoundProcess`] only through
/// [`PreparedApplication::start`]. Dropping it without a successful start
/// aborts only the still-suspended owned child; it never terminates a
/// running process.
pub struct PreparedApplication {
    worker: WorkerIdentity,
    image: ApprovedExecutable,
    bound: Option<BoundProcess>,
    process: Option<OwnedHandle>,
    thread: Option<OwnedHandle>,
    /// `None` for an app from the Store: no job of ours may be around it.
    rollback: Option<ApplicationJob>,
    shell: Option<ApprovedExecutable>,
    suspended: bool,
}

impl ApprovedExecutable {
    /// Two catalog IDs pointing at hard links to the same executable must
    /// not bypass the single running instance check.
    pub fn same_file(&self, other: &Self) -> bool {
        self.inner.identity == other.inner.identity
    }

    /// This flag is covered by the digest of the program provisioned by the host.
    pub fn is_store_app(&self) -> bool {
        self.inner.store
    }

    pub(in crate::workstation) fn path(&self) -> &Path {
        Path::new(&self.inner.launch_path)
    }

    pub(in crate::workstation) fn stamp(&self) -> Result<FileStamp> {
        let (basic, standard) = file_information(&self.inner.file)?;
        Ok(FileStamp {
            identity: self.inner.identity,
            size: standard.EndOfFile,
            written: basic.LastWriteTime,
        })
    }

    /// An existing process must still match the approved image and be
    /// independently pinned by the worker. The path alone cannot prove
    /// that a process created before approval ran this version of the file, and an app from
    /// the Store must also run as its approved package.
    pub fn verify_instance(&self, bound: &BoundProcess) -> Result<()> {
        self.verify()?;
        validate_exact_image(&self.inner.nt_path, &process_native_path(&bound.process)?)?;
        package::verify(&bound.process, &self.inner.launch_path)
    }

    /// Pin an absolute local `.exe` path already selected by the local trusted
    /// allowlist. Network, UNC, device, verbatim, relative and alternate-data
    /// stream paths, traversal, reparse redirects and non-regular files are
    /// refused. The returned pin holds read-only handles that deny writes,
    /// deletes and ancestor renames and verifies path/file identity before use.
    pub fn pin(path: &Path) -> Result<Self> {
        Self::open(path, false, false)
    }

    /// [`Self::pin`] for a program Rubylight just looked up. Only here a program gets the mark of
    /// an app from the Store.
    pub(in crate::workstation) fn pin_found(found: &Found) -> Result<Self> {
        Self::open(found.path(), found.is_store_app(), false)
    }

    /// `closed_store`: a limited account may open what is in the folder `WindowsApps`, but not the
    /// folder itself. The worker passes over that one for a Store app. The program is held open as
    /// always, and that is what keeps every folder above it in place.
    fn open(path: &Path, store: bool, closed_store: bool) -> Result<Self> {
        ensure_no_thread_impersonation("launcher")?;
        let text = path
            .to_str()
            .context("workstation executable path is invalid")?;
        let (drive_root, components) = parse_executable_path(text)?;
        validate_fixed_drive(drive_root)?;
        ensure!(
            !store || StoreProgram::parse(text).is_some(),
            "workstation executable is not in a package"
        );
        let (_, directories) = components
            .split_last()
            .context("workstation executable path is invalid")?;
        let mut ancestors = Vec::with_capacity(directories.len());
        for (folder, prefix) in folders(drive_root, directories) {
            if store && closed_store && folder == Folder::Store {
                continue;
            }
            ancestors.push(open_pinned_directory(&verbatim_z(&prefix))?);
        }
        let handle = open_readonly_file(&verbatim_z(text))?;
        let (identity, win32, nt_path) = inspect_regular_file(&handle)?;
        ensure!(
            same_path(&win32, text),
            "workstation executable path does not match its file"
        );
        let pinned = Self {
            inner: Arc::new(PinnedExecutable {
                _ancestors: ancestors,
                file: handle,
                drive_root: drive_root.to_owned(),
                launch_path: win32,
                nt_path,
                identity,
                store,
            }),
        };
        pinned.verify()?;
        Ok(pinned)
    }

    /// Verify the held file handle, the path it currently resolves from, and
    /// both the path identity and file identity before use.
    fn verify(&self) -> Result<()> {
        let inner = &self.inner;
        validate_fixed_drive(&inner.drive_root)?;
        let (identity, win32, nt_path) = inspect_regular_file(&inner.file)?;
        ensure!(
            identity == inner.identity,
            "workstation executable identity changed"
        );
        ensure!(
            same_path(&win32, &inner.launch_path),
            "workstation executable path changed"
        );
        ensure!(
            nt_path == inner.nt_path,
            "workstation executable path changed"
        );
        let reopened = open_readonly_file(&verbatim_z(&inner.launch_path))?;
        let (fresh_identity, fresh_win32, fresh_nt) = inspect_regular_file(&reopened)?;
        ensure!(
            fresh_identity == inner.identity
                && same_path(&fresh_win32, &inner.launch_path)
                && fresh_nt == inner.nt_path,
            "workstation executable path changed"
        );
        Ok(())
    }
}

impl WorkerIdentity {
    /// Create one inert suspended child of the pinned executable in this
    /// worker's own session and desktop, with no parameters. The worker,
    /// executable and job membership are checked around creation; the child
    /// is bound to this worker and verified as the exact process object and
    /// executable before this returns. Call [`PreparedApplication::start`] to
    /// resume it.
    pub fn prepare_application(&self, image: &ApprovedExecutable) -> Result<PreparedApplication> {
        self.prepare_image(image, None)
    }

    /// The caller can supply neither a command nor an executable. Only the
    /// signed-in limited child can create this independently owned console.
    pub fn prepare_terminal(&self) -> Result<(ApprovedExecutable, PreparedApplication)> {
        self.require_supervised_child()?;
        let mut path = [0u16; 32768];
        // SAFETY: the OS fills at most the length of the live slice.
        let n = unsafe {
            windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut path))
        } as usize;
        ensure!(n > 0 && n < path.len());
        let dir = String::from_utf16(&path[..n])?;
        // Launch the system console host explicitly. CREATE_NEW_CONSOLE for cmd
        // alone can be redirected to Windows Terminal and a hidden pseudoconsole.
        let host = ApprovedExecutable::pin(&Path::new(&dir).join("conhost.exe"))?;
        let shell = ApprovedExecutable::pin(&Path::new(&dir).join("cmd.exe"))?;
        let instance = self.prepare_image(&host, Some(shell))?;
        Ok((host, instance))
    }

    /// Only Windows' refusal is retryable. Once created, even a rejected copy
    /// must be confirmed gone before the host may try the app again.
    pub fn prepare_rehearsal(
        &self,
        image: &ApprovedExecutable,
    ) -> Result<Result<PreparedApplication>> {
        ensure!(image.is_store_app(), "not a Store application");
        let (copy, pid, tid) = match self.create_image(image, None) {
            Ok(created) => created,
            Err(error) => return Ok(Err(error)),
        };
        check_rehearsal(
            copy,
            |copy| self.verify_created(copy, pid, tid),
            PreparedApplication::end_rehearsal,
        )
    }

    fn prepare_image(
        &self,
        image: &ApprovedExecutable,
        shell: Option<ApprovedExecutable>,
    ) -> Result<PreparedApplication> {
        let (mut prepared, pid, tid) = self.create_image(image, shell)?;
        self.verify_created(&mut prepared, pid, tid)?;
        Ok(prepared)
    }

    fn create_image(
        &self,
        image: &ApprovedExecutable,
        shell: Option<ApprovedExecutable>,
    ) -> Result<(PreparedApplication, u32, u32)> {
        ensure_no_thread_impersonation("launcher")?;
        self.recheck()?;
        image.verify()?;
        ensure!(
            current_process_in_job()?,
            "workstation worker is not in its job"
        );
        let inner = &image.inner;
        // Our jobs and a Store app must never meet, whoever forgot the mark.
        ensure!(
            inner.store == StoreProgram::parse(&inner.launch_path).is_some(),
            "workstation application was not looked up as a package"
        );
        let application = wide_z(&inner.launch_path);
        let directory = Path::new(&inner.launch_path)
            .parent()
            .and_then(Path::to_str)
            .context("workstation application directory is invalid")?;
        let directory = wide_z(directory);
        let mut command = quoted_command_line(&inner.launch_path);
        if let Some(shell) = &shell {
            shell.verify()?;
            command.pop();
            command.push(u16::from(b' '));
            command.extend(quoted_command_line(&shell.inner.launch_path));
            command.pop();
            // Disable command processor AutoRun. Both executable paths are pinned.
            command.extend(wide_z(" /d"));
        }
        let rollback = (!inner.store).then(ApplicationJob::new).transpose()?;
        let mut info = PROCESS_INFORMATION::default();
        let mut create = |startup: *const STARTUPINFOW, how: PROCESS_CREATION_FLAGS| {
            // SAFETY: application, directory and command are live NUL-terminated UTF-16
            // buffers, startup is sized and references the live job attribute list if `how`
            // announces one, `info` is a writable local, handles are not inherited, no
            // custom environment or desktop are passed, and the creation flags only create
            // a suspended process in the worker's own token, session and desktop.
            unsafe {
                CreateProcessW(
                    PCWSTR(application.as_ptr()),
                    Some(PWSTR(command.as_mut_ptr())),
                    None,
                    None,
                    false,
                    CREATE_SUSPENDED | CREATE_NO_WINDOW | how,
                    None,
                    PCWSTR(directory.as_ptr()),
                    startup,
                    &mut info,
                )
            }
            .context("cannot start workstation application")
        };
        match &rollback {
            Some(job) => job.with_startup(|startup| create(startup, EXTENDED_STARTUPINFO_PRESENT)),
            None => {
                let startup = STARTUPINFOW {
                    cb: size_of::<STARTUPINFOW>() as u32,
                    ..Default::default()
                };
                create(&startup, CREATE_BREAKAWAY_FROM_JOB)
            }
        }?;

        let process = owned(info.hProcess);
        let thread = owned(info.hThread);
        let prepared = PreparedApplication {
            worker: self.clone(),
            image: image.clone(),
            bound: None,
            process: Some(process),
            thread: Some(thread),
            rollback,
            shell,
            suspended: true,
        };
        Ok((prepared, info.dwProcessId, info.dwThreadId))
    }

    fn verify_created(
        &self,
        prepared: &mut PreparedApplication,
        process_id: u32,
        thread_id: u32,
    ) -> Result<()> {
        let image = &prepared.image;
        ensure!(
            valid_process_pid(process_id) && valid_process_pid(thread_id),
            "workstation application process identity is invalid"
        );
        ensure_no_thread_impersonation("launcher")?;
        self.recheck()?;
        image.verify()?;
        image.require_job(
            prepared.rollback.as_ref(),
            prepared
                .process
                .as_ref()
                .context("workstation application process is unavailable")?,
        )?;
        {
            let process = prepared
                .process
                .as_ref()
                .context("workstation application process is unavailable")?;
            // SAFETY: `process` is the live returned handle for the just
            // created suspended child.
            let pid = unsafe { GetProcessId(raw(process)) };
            ensure!(
                pid == process_id,
                "workstation application process identity changed"
            );
        }
        let bound = self.bind_process(process_id)?;
        verify_launched_process(
            &bound,
            image,
            prepared
                .process
                .as_ref()
                .context("workstation application process is unavailable")?,
        )?;
        self.recheck_process(&bound)?;
        ensure_no_thread_impersonation("launcher")?;
        self.recheck()?;
        image.verify()?;
        image.require_job(
            prepared.rollback.as_ref(),
            prepared
                .process
                .as_ref()
                .context("workstation application process is unavailable")?,
        )?;
        self.recheck_process(&bound)?;
        prepared.bound = Some(bound);
        Ok(())
    }
}

fn check_rehearsal<T>(
    mut copy: T,
    verify: impl FnOnce(&mut T) -> Result<()>,
    end: impl FnOnce(T) -> Result<()>,
) -> Result<Result<T>> {
    if let Err(refusal) = verify(&mut copy) {
        end(copy)?;
        return Ok(Err(refusal));
    }
    Ok(Ok(copy))
}

impl PreparedApplication {
    /// End the worker's inert Store copy before the next rehearsal. A failed check
    /// leaves an unexpectedly running copy alone and stops the rehearsal.
    pub fn end_rehearsal(mut self) -> Result<()> {
        ensure!(
            self.suspended && self.rollback.is_none(),
            "not a suspended Store copy"
        );
        self.suspended = false;
        end_suspended_copy(
            self.thread.as_ref().context("missing rehearsal thread")?,
            self.process.as_ref().context("missing rehearsal process")?,
        )
    }

    /// The pinned process identity created by `prepare_application`. Call
    /// [`WorkerIdentity::recheck_process`] before using it.
    pub fn process(&self) -> &BoundProcess {
        self.bound
            .as_ref()
            .expect("prepared application has a bound process")
    }

    /// Recheck worker, executable, job membership, process binding and exact
    /// executable identity immediately before resuming the primary thread.
    /// Any failure before the resume aborts only the still-suspended owned
    /// child. If the process was already running or the resume succeeded, no
    /// terminating action is taken and the running process is left in the
    /// worker's job.
    pub fn start(mut self, until: Instant) -> Result<BoundProcess> {
        ensure!(self.shell.is_none());
        self.resume(until)
    }

    /// Keep the private launch job and both system image pins through
    /// discovery. An unrelated cmd.exe cannot become our console client.
    pub fn start_terminal(mut self, until: Instant) -> Result<BoundProcess> {
        let shell = self.shell.take().context("missing console client")?;
        let host = self.resume(until)?;
        let job = self.rollback.as_ref().context("missing launch job")?;
        loop {
            ensure!(Instant::now() < until, "console unavailable");
            self.worker.recheck_process(&host)?;
            for pid in job.process_ids()? {
                if pid != host.pid() {
                    let client = self.worker.bind_process(pid)?;
                    shell.verify_instance(&client)?;
                    ensure!(client.creation_stamp() >= host.creation_stamp());
                    return Ok(client);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }

    fn resume(&mut self, until: Instant) -> Result<BoundProcess> {
        let bound = self
            .bound
            .clone()
            .context("workstation application is not prepared")?;
        ensure_no_thread_impersonation("launcher")?;
        self.worker.recheck()?;
        self.image.verify()?;
        self.worker.recheck_process(&bound)?;
        let process = self
            .process
            .as_ref()
            .context("workstation application process is unavailable")?;
        verify_launched_process(&bound, &self.image, process)?;
        self.image.require_job(self.rollback.as_ref(), process)?;
        ensure_no_thread_impersonation("launcher")?;
        self.worker.recheck()?;
        self.image.verify()?;
        self.worker.recheck_process(&bound)?;
        let thread = self
            .thread
            .as_ref()
            .context("workstation application thread is unavailable")?;
        if let Some(job) = &self.rollback {
            job.preserve()?;
        }
        ensure!(
            Instant::now() < until,
            "workstation application approval expired"
        );
        // SAFETY: `thread` is this prepared child's owned primary thread
        // handle, created suspended exactly once with suspend count one.
        let previous = unsafe { ResumeThread(raw(thread)) };
        match classify_resume(previous) {
            ResumeState::Resumed => {
                self.suspended = false;
                Ok(bound)
            }
            ResumeState::AlreadyRunning => {
                // The process is already executing: never terminate it.
                self.suspended = false;
                bail!("workstation application was already running")
            }
            ResumeState::StillSuspended => {
                bail!("workstation application suspension state changed")
            }
            ResumeState::Failed => bail!("cannot resume workstation application"),
        }
    }
}

impl Drop for PreparedApplication {
    fn drop(&mut self) {
        if !self.suspended {
            return;
        }
        self.suspended = false;
        if let (Some(thread), Some(process)) = (&self.thread, &self.process) {
            // On an orderly cancellation use the exact process and thread
            // handles so an unexpectedly resumed instance is left alone.
            if let Some(job) = &self.rollback {
                let _ = job.preserve();
            }
            let _ = abort_still_suspended(thread, process);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResumeState {
    Resumed,
    AlreadyRunning,
    StillSuspended,
    Failed,
}

fn classify_resume(previous: u32) -> ResumeState {
    match previous {
        1 => ResumeState::Resumed,
        0 => ResumeState::AlreadyRunning,
        u32::MAX => ResumeState::Failed,
        _ => ResumeState::StillSuspended,
    }
}

/// Require proof of exit on both sides before Windows is asked to create another copy.
pub(crate) fn end_suspended_copy(thread: &OwnedHandle, process: &OwnedHandle) -> Result<()> {
    abort_still_suspended(thread, process)?;
    // SAFETY: this is the same owned handle used to request termination.
    let wait = unsafe { WaitForSingleObject(raw(process), 2000) };
    ensure!(
        wait == WAIT_OBJECT_0,
        "Store rehearsal exit was not confirmed"
    );
    Ok(())
}

fn abort_still_suspended(thread: &OwnedHandle, process: &OwnedHandle) -> Result<()> {
    // SAFETY: `thread` is the live owned primary thread handle of this child.
    // SuspendThread returns the previous suspend count; zero means the thread
    // was running, so immediately restore it and never terminate the process.
    let previous = unsafe { SuspendThread(raw(thread)) };
    abort_if_suspended(
        previous,
        || {
            // SAFETY: the probe just suspended this running thread once. Restore that count.
            let _ = unsafe { ResumeThread(raw(thread)) };
        },
        || {
            // SAFETY: a positive previous count proves this owned child was still suspended.
            unsafe { TerminateProcess(raw(process), 1) }.context("could not end suspended process")
        },
    )
}

fn abort_if_suspended(
    previous: u32,
    restore: impl FnOnce(),
    terminate: impl FnOnce() -> Result<()>,
) -> Result<()> {
    match previous {
        0 => {
            restore();
            bail!("workstation application was already running")
        }
        u32::MAX => bail!("cannot establish application suspension"),
        _ => terminate(),
    }
}

fn verify_launched_process(
    bound: &BoundProcess,
    image: &ApprovedExecutable,
    process: &OwnedHandle,
) -> Result<()> {
    // SAFETY: `process` is a live returned process handle.
    let pid = unsafe { GetProcessId(raw(process)) };
    let created = process_creation(process)?;
    validate_launch_identity(pid, created, bound.pid(), bound.evidence.process.created)?;
    ensure!(
        token_evidence(raw(process))? == bound.evidence.token,
        "workstation application process identity changed"
    );
    validate_exact_image(&image.inner.nt_path, &process_native_path(process)?)?;
    validate_exact_image(
        &image.inner.nt_path,
        &process_native_path(bound.process.as_ref())?,
    )?;
    package::verify(process, &image.inner.launch_path)
}

fn validate_launch_identity(
    returned_pid: u32,
    returned_created: u64,
    bound_pid: u32,
    bound_created: u64,
) -> Result<()> {
    ensure!(
        valid_process_pid(returned_pid) && returned_pid == bound_pid,
        "workstation application process identity changed"
    );
    ensure!(
        returned_created != 0 && returned_created == bound_created,
        "workstation application creation time changed"
    );
    Ok(())
}

fn validate_exact_image(expected: &[u16], actual: &[u16]) -> Result<()> {
    ensure!(
        !expected.is_empty() && expected == actual,
        "workstation application executable changed"
    );
    Ok(())
}

fn validate_job_membership(worker_in_job: bool, child_in_job: bool) -> Result<()> {
    ensure!(
        worker_in_job && child_in_job,
        "workstation application is not in the worker job"
    );
    Ok(())
}

/// Windows groups every copy of a Store app itself. Without that group it does not run as an app
/// of its package, and in the worker's job the person's own copy could end up there too.
fn validate_store_job(own: &[u32], worker: u32, child: u32, child_in_job: bool) -> Result<()> {
    ensure!(
        own.contains(&worker) && child_in_job && !own.contains(&child),
        "workstation Store app is not in a group of its own"
    );
    Ok(())
}

impl ApprovedExecutable {
    /// Where the suspended program has to be before it may run.
    fn require_job(&self, launch: Option<&ApplicationJob>, process: &OwnedHandle) -> Result<()> {
        if !self.inner.store {
            return validate_job_membership(
                current_process_in_job()?,
                launch.context("missing launch job")?.holds(process)?,
            );
        }
        // SAFETY: `process` is a live returned process handle.
        let child = unsafe { GetProcessId(raw(process)) };
        validate_store_job(
            &own_job_process_ids()?,
            std::process::id(),
            child,
            process_in_job(raw(process))?,
        )
    }
}

fn current_process_in_job() -> Result<bool> {
    // SAFETY: GetCurrentProcess returns a pseudo handle for this process and
    // has no preconditions.
    process_in_job(unsafe { GetCurrentProcess() })
}

fn process_in_job(process: windows::Win32::Foundation::HANDLE) -> Result<bool> {
    let mut in_job = BOOL(0);
    // SAFETY: `process` is a live process or current-process pseudo handle for
    // this call and `in_job` is a writable local BOOL.
    unsafe { IsProcessInJob(process, None, &mut in_job) }
        .context("cannot verify workstation job membership")?;
    Ok(in_job.as_bool())
}

fn process_native_path(handle: &OwnedHandle) -> Result<Vec<u16>> {
    let mut capacity = 1024usize;
    loop {
        let mut buffer = vec![0u16; capacity];
        let mut size = buffer.len() as u32;
        // SAFETY: `handle` is a live query-capable process handle, `buffer` is
        // writable for `size` UTF-16 code units, and `size` is a live local.
        match unsafe {
            QueryFullProcessImageNameW(
                raw(handle),
                PROCESS_NAME_NATIVE,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
        } {
            Ok(()) => {
                let length = size as usize;
                ensure!(
                    length > 0 && length < buffer.len() && !buffer[..length].contains(&0),
                    "workstation application executable path is invalid"
                );
                buffer.truncate(length);
                return Ok(buffer);
            }
            Err(_) if capacity < 32768 => capacity = (capacity * 2).min(32768),
            Err(_) => bail!("cannot read workstation application executable"),
        }
    }
}

fn quoted_command_line(path: &str) -> Vec<u16> {
    let mut command = Vec::with_capacity(path.encode_utf16().count() + 3);
    command.push(u16::from(b'"'));
    command.extend(path.encode_utf16());
    command.push(u16::from(b'"'));
    command.push(0);
    command
}

fn wide_z(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn verbatim_z(text: &str) -> Vec<u16> {
    let mut value = String::with_capacity(text.len() + 4);
    value.push_str(r"\\?\");
    value.push_str(text);
    wide_z(&value)
}

fn validate_fixed_drive(drive_root: &str) -> Result<()> {
    let root = wide_z(drive_root);
    // SAFETY: `root` is a NUL-terminated local fixed-drive root path that
    // outlives this read-only query.
    let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    ensure!(
        kind == DRIVE_FIXED,
        "workstation executable must be on a local fixed drive"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Folder {
    /// `WindowsApps`, where Windows keeps the packages.
    Store,
    Other,
}

/// Every folder on the way to a program, from the drive on. Inside a package a folder may have
/// any name, so only the first `WindowsApps` is the one.
fn folders<'a>(
    drive_root: &'a str,
    names: &'a [&'a str],
) -> impl Iterator<Item = (Folder, String)> + 'a {
    let store = names
        .iter()
        .position(|name| name.eq_ignore_ascii_case("WindowsApps"));
    let mut path = String::from(drive_root);
    names.iter().enumerate().map(move |(index, name)| {
        path.push_str(name);
        path.push('\\');
        let folder = if Some(index) == store {
            Folder::Store
        } else {
            Folder::Other
        };
        (folder, path.clone())
    })
}

fn open_pinned_directory(wide: &[u16]) -> Result<OwnedHandle> {
    // SAFETY: `wide` is a live NUL-terminated verbatim path; the returned
    // handle is owned once and opened for its attributes only, without
    // following reparse points. That does not stop a rename of the folder.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .context("cannot pin workstation executable directory")?;
    let handle = owned(handle);
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: `handle` is open and `basic` is a writable local of the exact
    // size passed.
    unsafe {
        GetFileInformationByHandleEx(
            raw(&handle),
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .context("cannot inspect workstation executable directory")?;
    ensure!(
        basic.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
            && basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "workstation executable directory is invalid"
    );
    Ok(handle)
}

fn open_readonly_file(wide: &[u16]) -> Result<OwnedHandle> {
    // SAFETY: `wide` is a live NUL-terminated verbatim path; the returned
    // handle is owned once, read-only, without following a final reparse
    // point, sharing only read access and denying write and delete.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_READ_DATA.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
            FILE_SHARE_READ,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .context("cannot pin workstation executable")?;
    Ok(owned(handle))
}

fn file_information(handle: &OwnedHandle) -> Result<(FILE_BASIC_INFO, FILE_STANDARD_INFO)> {
    let mut basic = FILE_BASIC_INFO::default();
    let mut standard = FILE_STANDARD_INFO::default();
    // SAFETY: `handle` is open and `basic` and `standard` are writable locals
    // of the exact sizes passed.
    unsafe {
        GetFileInformationByHandleEx(
            raw(handle),
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
        .context("cannot inspect workstation executable")?;
        GetFileInformationByHandleEx(
            raw(handle),
            FileStandardInfo,
            (&raw mut standard).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
        .context("cannot inspect workstation executable")?;
    }
    Ok((basic, standard))
}

fn inspect_regular_file(handle: &OwnedHandle) -> Result<(FileIdentity, String, Vec<u16>)> {
    // SAFETY: `handle` is a live open file handle; GetFileType only reads its type.
    let file_type = unsafe { GetFileType(raw(handle)) };
    ensure!(
        file_type == FILE_TYPE_DISK,
        "workstation executable is not a regular file"
    );
    let (basic, standard) = file_information(handle)?;
    let mut id = FILE_ID_INFO::default();
    // SAFETY: `handle` is open and `id` is a writable local of the exact size
    // passed.
    unsafe {
        GetFileInformationByHandleEx(
            raw(handle),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
        .context("cannot inspect workstation executable")?;
    }
    ensure!(
        basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && basic.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
            && !standard.Directory
            && !standard.DeletePending,
        "workstation executable is not a regular file"
    );
    let final_dos = final_path_wide(
        handle,
        GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0),
    )?;
    let final_dos = String::from_utf16(&final_dos)
        .map_err(|_| anyhow::anyhow!("workstation executable path is invalid"))?;
    let win32 = strip_verbatim_final_path(&final_dos)?.to_owned();
    validate_executable_path(&win32)?;
    let nt_path = final_path_wide(
        handle,
        GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_NT.0),
    )?;
    let nt_text = String::from_utf16(&nt_path)
        .map_err(|_| anyhow::anyhow!("workstation executable path is invalid"))?;
    validate_native_path_text(&nt_text)?;
    Ok((
        FileIdentity {
            volume: id.VolumeSerialNumber,
            id: id.FileId.Identifier,
        },
        win32,
        nt_path,
    ))
}

fn final_path_wide(
    handle: &OwnedHandle,
    flags: GETFINALPATHNAMEBYHANDLE_FLAGS,
) -> Result<Vec<u16>> {
    let mut capacity = 512usize;
    loop {
        let mut buffer = vec![0u16; capacity];
        // SAFETY: `handle` is open and `buffer` is a writable UTF-16 buffer of
        // the length passed.
        let length = unsafe { GetFinalPathNameByHandleW(raw(handle), &mut buffer, flags) } as usize;
        if length == 0 {
            bail!("workstation executable path is invalid");
        }
        if length < buffer.len() {
            ensure!(
                !buffer[..length].contains(&0),
                "workstation executable path is invalid"
            );
            buffer.truncate(length);
            return Ok(buffer);
        }
        ensure!(
            length <= MAX_PATH_UNITS + 1,
            "workstation executable path is invalid"
        );
        capacity = length.max(capacity + 1);
    }
}

fn same_path(left: &str, right: &str) -> bool {
    crate::user_folder::same_name(OsStr::new(left), OsStr::new(right))
}

fn parse_executable_path(path: &str) -> Result<(&str, Vec<&str>)> {
    let bytes = path.as_bytes();
    ensure!(
        !path.is_empty()
            && path.encode_utf16().count() <= MAX_PATH_UNITS
            && bytes.len() >= 4
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\',
        "workstation executable path must be an absolute local drive path"
    );
    ensure!(
        !path.contains('\0') && !path.contains('/'),
        "workstation executable path is invalid"
    );
    let components: Vec<&str> = path[3..].split('\\').collect();
    for component in &components {
        ensure!(
            !component.is_empty(),
            "workstation executable path is invalid"
        );
        ensure!(
            *component != "." && *component != "..",
            "workstation executable path is invalid"
        );
        ensure!(
            !component.ends_with('.') && !component.ends_with(' '),
            "workstation executable path is invalid"
        );
        ensure!(
            !component.chars().any(invalid_component_char),
            "workstation executable path is invalid"
        );
        ensure!(
            !reserved_device_name(component),
            "workstation executable path is invalid"
        );
    }
    let filename = components
        .last()
        .context("workstation executable path is invalid")?;
    let (stem, extension) = filename
        .rsplit_once('.')
        .context("workstation executable must be an .exe file")?;
    ensure!(
        !stem.is_empty() && extension.eq_ignore_ascii_case("exe"),
        "workstation executable must be an .exe file"
    );
    Ok((&path[..3], components))
}

fn validate_executable_path(path: &str) -> Result<()> {
    parse_executable_path(path).map(|_| ())
}

fn invalid_component_char(ch: char) -> bool {
    ch == ':' || matches!(ch, '"' | '<' | '>' | '|' | '?' | '*') || ch.is_control()
}

fn reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) || upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn strip_verbatim_final_path(path: &str) -> Result<&str> {
    let rest = path
        .strip_prefix(r"\\?\")
        .context("workstation executable path is invalid")?;
    let bytes = rest.as_bytes();
    ensure!(
        bytes.len() >= 4 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\',
        "workstation executable path is invalid"
    );
    Ok(rest)
}

fn validate_native_path_text(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty() && !path.contains('\0') && !path.contains('/'),
        "workstation application executable path is invalid"
    );
    let prefix = path
        .get(..8)
        .context("workstation application executable path is invalid")?;
    ensure!(
        prefix.eq_ignore_ascii_case(r"\Device\"),
        "workstation application executable path is invalid"
    );
    let rest = &path[8..];
    ensure!(
        !rest.is_empty(),
        "workstation application executable path is invalid"
    );
    let mut parts = 0usize;
    for component in rest.split('\\') {
        ensure!(
            !component.is_empty() && component != "." && component != "..",
            "workstation application executable path is invalid"
        );
        parts += 1;
    }
    ensure!(
        parts >= 2,
        "workstation application executable path is invalid"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_executable_path_requires_clean_local_exe() {
        for valid in [
            r"C:\Program Files\App\app.exe",
            r"c:\Games\Test.EXE",
            r"D:\a\b.exe",
            r"C:\Windows\System32\notepad.exe",
            r"C:\app.exe",
        ] {
            validate_executable_path(valid).unwrap_or_else(|error| {
                panic!("valid path rejected: {error}");
            });
            assert_eq!(
                quoted_command_line(valid),
                std::iter::once(u16::from(b'"'))
                    .chain(valid.encode_utf16())
                    .chain([u16::from(b'"'), 0])
                    .collect::<Vec<_>>()
            );
        }
        for invalid in [
            "",
            "app.exe",
            r"App\app.exe",
            r"C:app.exe",
            r"C:",
            r"C:\",
            r"\Windows\app.exe",
            r"\\server\share\app.exe",
            r"//server/share/app.exe",
            r"\\.\C:\app.exe",
            r"\\?\C:\app.exe",
            r"C:/Program Files/app.exe",
            r"C:\app.exe:stream",
            r"C:\dir:name\app.exe",
            r"C:\dir\\app.exe",
            r"C:\dir\app.exe\",
            r"C:\dir\.\app.exe",
            r"C:\dir\..\app.exe",
            r"C:\dir\app.dll",
            r"C:\dir\.exe",
            r"C:\dir\app.exe.",
            r"C:\dir\app.exe ",
            r"C:\dir \app.exe",
            "C:\\dir\\a\0b.exe",
            r"C:\dir\NUL.exe",
            r"C:\dir\COM1.exe",
            r"C:\dir\COM¹.exe",
            r"C:\dir\lpt².exe",
            r"C:\dir\CONIN$.exe",
            r"C:\dir\NUL .exe",
            r"C:\dir\LPT9.log.exe",
            r"C:\dir\*.exe",
            "C:\\dir\\a\"b.exe",
            r"C:\dir\a|b.exe",
            r"1:\app.exe",
        ] {
            assert!(
                validate_executable_path(invalid).is_err(),
                "unsafe path accepted: {invalid:?}"
            );
        }
    }

    #[test]
    fn final_paths_must_strip_to_a_local_drive_path() {
        assert_eq!(
            strip_verbatim_final_path(r"\\?\C:\Program Files\App\app.exe").unwrap(),
            r"C:\Program Files\App\app.exe"
        );
        for invalid in [
            r"\\?\UNC\server\share\app.exe",
            r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\app.exe",
            r"C:\App\app.exe",
            r"\Device\HarddiskVolume3\App\app.exe",
            r"\\?\",
            r"\\?\C:",
        ] {
            assert!(
                strip_verbatim_final_path(invalid).is_err(),
                "bad final path accepted: {invalid:?}"
            );
        }
    }

    #[test]
    fn native_process_paths_require_device_namespace() {
        validate_native_path_text(r"\Device\HarddiskVolume3\Program Files\App\app.exe").unwrap();
        validate_native_path_text(r"\device\harddiskvolume3\app.exe").unwrap();
        for invalid in [
            "",
            r"C:\Program Files\App\app.exe",
            r"\Device\",
            r"\Device",
            r"\Device\HarddiskVolume3",
            r"\Device\Single",
            r"\Device\HarddiskVolume3\app.exe\",
            r"\Device\HarddiskVolume3\\app.exe",
            r"\Device\HarddiskVolume3\.\app.exe",
            r"\Device\HarddiskVolume3\..\app.exe",
            r"\Device\HarddiskVolume3/app.exe",
            "\\Device\\HarddiskVolume3\\app.exe\0",
        ] {
            assert!(
                validate_native_path_text(invalid).is_err(),
                "bad native path accepted: {invalid:?}"
            );
        }
    }

    #[test]
    fn launch_identity_and_job_checks_reject_mismatch_and_escape() {
        validate_launch_identity(5050, 0x1234, 5050, 0x1234).unwrap();
        for (returned_pid, returned_created, bound_pid, bound_created) in [
            (0, 0x1234, 5050, 0x1234),
            (u32::MAX, 0x1234, 5050, 0x1234),
            (5051, 0x1234, 5050, 0x1234),
            (5050, 0, 5050, 0x1234),
            (5050, 0x1235, 5050, 0x1234),
        ] {
            assert!(
                validate_launch_identity(returned_pid, returned_created, bound_pid, bound_created)
                    .is_err()
            );
        }
        let expected: Vec<u16> = r"\Device\HarddiskVolume3\App\app.exe"
            .encode_utf16()
            .collect();
        validate_exact_image(&expected, &expected).unwrap();
        let changed: Vec<u16> = r"\Device\HarddiskVolume3\App\other.exe"
            .encode_utf16()
            .collect();
        assert!(validate_exact_image(&expected, &changed).is_err());
        assert!(validate_exact_image(&expected, &expected[..expected.len() - 1]).is_err());
        assert!(validate_exact_image(&[], &[]).is_err());

        validate_job_membership(true, true).unwrap();
        assert!(validate_job_membership(false, true).is_err());
        assert!(validate_job_membership(true, false).is_err());

        // The worker is 7, an ordinary program of Work is 8, the Store app is 9.
        validate_store_job(&[7, 8], 7, 9, true).unwrap();
        assert!(validate_store_job(&[7, 8], 7, 9, false).is_err());
        assert!(validate_store_job(&[7, 8, 9], 7, 9, true).is_err());
        // An answer without the worker is about another job.
        assert!(validate_store_job(&[], 7, 9, true).is_err());
        assert!(validate_store_job(&[8], 7, 9, true).is_err());
    }

    #[test]
    fn only_the_folder_of_all_packages_is_passed_over() {
        let kinds = |path: &str| {
            let (root, names) = parse_executable_path(path).unwrap();
            folders(root, &names[..names.len() - 1]).collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(r"C:\Program Files\WindowsApps\A_1.0.0.0_x64__1234567890abc\WindowsApps\a.exe"),
            [
                (Folder::Other, r"C:\Program Files\".to_owned()),
                (Folder::Store, r"C:\Program Files\WindowsApps\".to_owned()),
                (
                    Folder::Other,
                    r"C:\Program Files\WindowsApps\A_1.0.0.0_x64__1234567890abc\".to_owned()
                ),
                (
                    Folder::Other,
                    r"C:\Program Files\WindowsApps\A_1.0.0.0_x64__1234567890abc\WindowsApps\"
                        .to_owned()
                ),
            ]
        );
        assert!(
            kinds(r"C:\Program Files\App\app.exe")
                .iter()
                .all(|(folder, _)| *folder == Folder::Other)
        );
    }

    /// The mark alone makes no Store app, and a path of one needs it.
    #[test]
    fn a_program_outside_the_package_folder_never_gets_the_mark() -> Result<()> {
        let path = std::env::current_exe()?;
        let path = path.to_str().context("test image path unavailable")?;
        let path = Path::new(path.strip_prefix(r"\\?\").unwrap_or(path));
        assert!(ApprovedExecutable::open(path, true, false).is_err());
        assert!(ApprovedExecutable::open(path, true, true).is_err());
        assert!(!ApprovedExecutable::pin(path)?.inner.store);
        Ok(())
    }

    #[test]
    fn a_rejected_worker_copy_is_retryable_only_after_its_exit_is_confirmed() {
        let rejected = |_: &mut u32| bail!("package mismatch");
        let unconfirmed = check_rehearsal(42, rejected, |copy| {
            assert_eq!(copy, 42);
            bail!("exit unconfirmed")
        });
        assert_eq!(unconfirmed.unwrap_err().to_string(), "exit unconfirmed");
        let confirmed = check_rehearsal(42, rejected, |_| Ok(())).unwrap();
        assert_eq!(confirmed.unwrap_err().to_string(), "package mismatch");
        assert_eq!(
            check_rehearsal(42, |_| Ok(()), |_| panic!("still needed"))
                .unwrap()
                .unwrap(),
            42
        );
    }

    #[test]
    fn cleanup_requires_a_suspended_thread_and_successful_termination() {
        let mut restored = false;
        assert!(abort_if_suspended(0, || restored = true, || panic!("running")).is_err());
        assert!(restored);
        assert!(abort_if_suspended(u32::MAX, || panic!("unknown"), || panic!("unknown")).is_err());
        assert!(abort_if_suspended(1, || panic!("suspended"), || bail!("refused")).is_err());
        assert!(abort_if_suspended(1, || panic!("suspended"), || Ok(())).is_ok());
    }

    #[test]
    fn resume_outcome_distinguishes_running_from_still_suspended() {
        assert_eq!(classify_resume(0), ResumeState::AlreadyRunning);
        assert_eq!(classify_resume(1), ResumeState::Resumed);
        assert_eq!(classify_resume(2), ResumeState::StillSuspended);
        assert_eq!(classify_resume(u32::MAX), ResumeState::Failed);
    }

    #[test]
    fn launch_errors_do_not_echo_paths_or_identifiers() {
        let error = validate_executable_path(r"C:\SecretWorkstationDir\SecretApp.dll")
            .unwrap_err()
            .to_string();
        assert!(!error.contains("Secret"));
        let error = validate_launch_identity(0x2468_1357, 1, 0x1357_2468, 1)
            .unwrap_err()
            .to_string();
        assert!(!error.contains("2468"));
        assert!(!error.contains("1357"));
        let error = validate_exact_image(&[1, 2, 3], &[4, 5, 6])
            .unwrap_err()
            .to_string();
        assert!(!error.contains("["));
    }

    /// What an app's own updater does to its program: put the new file over
    /// it, move the old one aside, write into it, delete it, or swap the
    /// whole folder. Returns the steps Windows allowed.
    fn allowed_update_steps(folder: &Path) -> Vec<&'static str> {
        let (program, fresh, aside) = (
            folder.join("app.exe"),
            folder.join("new.exe"),
            folder.join("old.exe"),
        );
        let moved = folder.with_file_name("moved");
        let mut allowed = vec![];
        std::fs::write(&fresh, b"MZ new").unwrap();
        if std::fs::rename(&fresh, &program).is_ok() {
            allowed.push("replace");
        }
        if std::fs::rename(&program, &aside).is_ok() {
            allowed.push("move aside");
            std::fs::rename(&aside, &program).unwrap();
        }
        if std::fs::OpenOptions::new()
            .write(true)
            .open(&program)
            .is_ok()
        {
            allowed.push("write");
        }
        if std::fs::rename(folder, &moved).is_ok() {
            allowed.push("move folder");
            std::fs::rename(&moved, folder).unwrap();
        }
        if std::fs::remove_file(&program).is_ok() {
            allowed.push("delete");
        }
        allowed
    }

    /// Two small programs of the test's own. No app is touched or started.
    #[test]
    fn an_update_waits_only_while_a_program_is_held() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = std::fs::canonicalize(temp.path())?;
        let root = Path::new(strip_verbatim_final_path(root.to_str().unwrap())?).to_owned();
        let folder = root.join("app");
        std::fs::create_dir(&folder)?;
        let program = folder.join("app.exe");
        std::fs::write(&program, b"MZ old")?;

        let held = ApprovedExecutable::pin(&program)?;
        assert_eq!(allowed_update_steps(&folder), [""; 0]);
        assert_eq!(std::fs::read(&program)?, b"MZ old");
        held.verify()?;

        drop(held);
        assert_eq!(
            allowed_update_steps(&folder),
            ["replace", "move aside", "write", "move folder", "delete"]
        );
        Ok(())
    }

    /// The folders alone hold nothing: it is the open program in them that
    /// keeps Windows from moving them.
    #[test]
    fn a_held_folder_without_its_program_can_still_be_moved() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let folder = temp.path().join("app");
        std::fs::create_dir(&folder)?;
        let held = open_pinned_directory(&wide_z(folder.to_str().unwrap()))?;
        std::fs::rename(&folder, temp.path().join("moved"))?;
        drop(held);
        Ok(())
    }
}
