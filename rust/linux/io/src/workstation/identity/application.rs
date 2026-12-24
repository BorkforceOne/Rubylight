//! Only a worker-local launch ticket can start an approved image. A reserved
//! process waits with no executable descriptor until the second approval.
//! A denied ticket closes its socket and reaps only that process.
use super::WorkerIdentity;
use crate::{
    ipc::WorkstationMedia,
    process::{self, PinnedProcess},
};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_session::audio_scope::Identity;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
        unix::{
            fs::{FileExt, MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(crate) const RUN_APPROVED: &str = "--work-approved-image";
const TERMINAL: &str = "/usr/bin/xterm";

#[derive(Clone)]
pub struct ApprovedExecutable {
    // Only the policy reader knows the path. The worker receives a
    // descriptor and stamp, and cannot ask the host to open another name.
    path: Option<Arc<Path>>,
    image: Arc<File>,
    stamp: [u8; 32],
}

fn fingerprint(meta: &std::fs::Metadata) -> [u8; 32] {
    let mut digest = Sha256::new();
    for field in [
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.ctime() as u64,
        meta.ctime_nsec() as u64,
    ] {
        digest.update(field.to_be_bytes());
    }
    digest.finalize().into()
}

impl butterpollo_session::workstation::supervisor::approved::Image<[u8; 32]>
    for ApprovedExecutable
{
    fn describe(&self) -> Result<(&Path, [u8; 32])> {
        Ok((
            self.path
                .as_deref()
                .context("missing local Work application")?,
            self.fingerprint()?,
        ))
    }
    fn reopen(path: &Path, _: Instant) -> Result<Self> {
        Self::pin(path)
    }
    fn same_file(a: &[u8; 32], b: &[u8; 32]) -> bool {
        a == b
    }
}

impl ApprovedExecutable {
    pub fn terminal_available() -> bool {
        Self::pin(Path::new(TERMINAL)).is_ok()
    }
    pub fn pin(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute());
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)?;
        let mut pinned = Self::from_file(file)?;
        pinned.path = Some(path.into());
        Ok(pinned)
    }
    fn from_file(file: File) -> Result<Self> {
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.mode() & 0o111 != 0 && meta.mode() & 0o6022 == 0,
            "Work needs an unprivileged executable"
        );
        let mut signature = [0; 4];
        file.read_exact_at(&mut signature, 0)?;
        ensure!(&signature == b"\x7fELF", "Work starts native programs only");
        Ok(Self {
            path: None,
            stamp: fingerprint(&meta),
            image: Arc::new(file),
        })
    }
    pub(crate) fn receive(file: OwnedFd, stamp: [u8; 32]) -> Result<Self> {
        let image = Self::from_file(file.into())?;
        ensure!(image.stamp == stamp);
        Ok(image)
    }
    pub(crate) fn fingerprint(&self) -> Result<[u8; 32]> {
        ensure!(
            self.stamp == fingerprint(&self.image.metadata()?),
            "the approved program changed"
        );
        Ok(self.stamp)
    }
    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.image.as_fd()
    }
    pub fn same_file(&self, other: &Self) -> bool {
        self.stamp == other.stamp
    }

    pub fn verify_instance(&self, process: &BoundProcess) -> Result<()> {
        ensure!(!process.exited()?);
        let stamp = self.fingerprint()?;
        if let Some(reservation) = &process.reservation
            && reservation.waiting.load(Ordering::Acquire)
        {
            // The child has received no program yet. Only this reservation
            // owns the sending end, and it can send only this exact image.
            ensure!(stamp == reservation.stamp);
        } else {
            let meta = std::fs::metadata(format!("/proc/{}/exe", process.pid()))?;
            ensure!(
                fingerprint(&meta) == stamp,
                "the program changed its executable"
            );
        }
        ensure!(!process.exited()?);
        Ok(())
    }
}

struct Reservation {
    stamp: [u8; 32],
    waiting: AtomicBool,
}

#[derive(Clone)]
pub struct BoundProcess {
    worker: WorkerIdentity,
    pinned: PinnedProcess,
    reservation: Option<Arc<Reservation>>,
}
impl BoundProcess {
    pub fn creation_stamp(&self) -> u64 {
        self.pinned.identity.started
    }
    pub fn pid(&self) -> u32 {
        self.pinned.identity.pid
    }
    pub fn exited(&self) -> Result<bool> {
        Ok(!self.pinned.alive())
    }
}

/// Only the verifier resolves a launch and its approved program. Keep the
/// original pidfd and exact executable stamp for the last check at release.
#[derive(Clone)]
pub struct PlaybackSource {
    app: u64,
    process: PinnedProcess,
    image: [u8; 32],
    exe: Arc<Path>,
}

impl PartialEq for PlaybackSource {
    fn eq(&self, other: &Self) -> bool {
        self.app == other.app
            && self.process.identity == other.process.identity
            && self.image == other.image
    }
}

impl PlaybackSource {
    pub fn approved(app: u64, process: &BoundProcess, program: &ApprovedExecutable) -> Self {
        Self {
            app,
            process: process.pinned.clone(),
            image: program.stamp,
            exe: Path::new(&format!("/proc/{}/exe", process.pid())).into(),
        }
    }
    pub(crate) fn identity(&self) -> Identity {
        self.process.identity
    }
    pub(crate) fn current(&self) -> Result<bool> {
        // exec preserves the PID. Check its image first, then confirm that
        // the pinned process still owns the PID we just observed.
        let current = std::fs::metadata(&self.exe);
        if !self.process.alive() {
            return Ok(false);
        }
        ensure!(
            fingerprint(&current?) == self.image,
            "Work audio source changed its executable"
        );
        Ok(true)
    }
}

impl WorkerIdentity {
    pub fn bind_process(&self, pid: u32) -> Result<BoundProcess> {
        self.recheck()?;
        ensure!(pid > 1 && pid != std::process::id());
        let pinned = PinnedProcess::open(Identity {
            pid,
            started: process::creation_time(pid),
        })?;
        Ok(BoundProcess {
            worker: self.clone(),
            pinned,
            reservation: None,
        })
    }
    pub fn recheck_process(&self, process: &BoundProcess) -> Result<()> {
        self.recheck()?;
        ensure!(self.display() == process.worker.display() && !process.exited()?);
        Ok(())
    }
    pub fn prepare_application(&self, image: &ApprovedExecutable) -> Result<PreparedApplication> {
        self.recheck()?;
        let stamp = image.fingerprint()?;
        let (gate, child_gate) = WorkstationMedia::pair()?;
        let mut child = Command::new("/proc/self/exe")
            .arg(RUN_APPROVED)
            .stdin(Stdio::from(child_gate.into_fd()))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut bound = match self.bind_process(child.id()) {
            Ok(p) => p,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        bound.reservation = Some(Arc::new(Reservation {
            stamp,
            waiting: AtomicBool::new(true),
        }));
        Ok(PreparedApplication {
            child: Some(child),
            bound,
            image: image.clone(),
            gate,
        })
    }
    pub fn prepare_terminal(&self) -> Result<(ApprovedExecutable, PreparedApplication)> {
        let image = ApprovedExecutable::pin(Path::new(TERMINAL))?;
        let prepared = self.prepare_application(&image)?;
        Ok((image, prepared))
    }
}

pub struct PreparedApplication {
    child: Option<Child>,
    bound: BoundProcess,
    image: ApprovedExecutable,
    gate: WorkstationMedia,
}

impl PreparedApplication {
    pub fn process(&self) -> &BoundProcess {
        &self.bound
    }
    pub fn start(self, until: Instant) -> Result<BoundProcess> {
        self.release(until, false)
    }
    pub fn start_terminal(self, until: Instant) -> Result<BoundProcess> {
        self.release(until, true)
    }
    fn release(mut self, until: Instant, terminal: bool) -> Result<BoundProcess> {
        let worker = &self.bound.worker;
        let shell = terminal
            .then(|| ApprovedExecutable::pin(Path::new("/bin/sh")))
            .transpose()?;
        worker.recheck_process(&self.bound)?;
        self.image.verify_instance(&self.bound)?;
        ensure!(Instant::now() < until);
        self.bound
            .reservation
            .as_ref()
            .context("missing Work reservation")?
            .waiting
            .store(false, Ordering::Release);
        ensure!(
            !butterpollo_session::workstation::supervisor::rpc::fenced(),
            "Work launch revoked"
        );
        self.gate
            .transfer(&(terminal, self.image.stamp), self.image.fd(), until)?;
        while Instant::now() < until && !self.bound.exited()? {
            if self.image.verify_instance(&self.bound).is_ok() {
                let started = match &shell {
                    None => Some(self.bound.clone()),
                    Some(shell) => process::pids()?
                        .into_iter()
                        .filter(|&pid| {
                            process::stat(pid).is_some_and(|s| s.parent == self.bound.pid())
                        })
                        .filter_map(|pid| worker.bind_process(pid).ok())
                        .find(|child| shell.verify_instance(child).is_ok()),
                };
                if let Some(started) = started {
                    worker.recheck_process(&started)?;
                    worker
                        .children
                        .lock()
                        .unwrap()
                        .push(self.child.take().unwrap());
                    return Ok(started);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        bail!("the approved Work application did not start")
    }
}

impl Drop for PreparedApplication {
    fn drop(&mut self) {
        if let Some(mut pending) = self.child.take() {
            let _ = pending.kill();
            let _ = pending.wait();
        }
    }
}

/// A short-lived copy of the worker is the process reserved by the shared
/// launch queue. Execute by descriptor, with no path or arguments from a device.
pub(crate) fn run_approved() -> Result<()> {
    let gate = WorkstationMedia::stdin()?;
    let ((terminal, stamp), fd, _) =
        gate.accept::<(bool, [u8; 32])>(Instant::now() + Duration::from_secs(30))?;
    let image = ApprovedExecutable::receive(fd.context("missing Work executable")?, stamp)?;
    let path = format!("/proc/self/fd/{}", image.fd().as_raw_fd());
    let mut command = Command::new(&path);
    command.arg0(std::fs::read_link(path)?);
    if terminal {
        ensure!(image.same_file(&ApprovedExecutable::pin(Path::new(TERMINAL))?));
        command.args(["-e", "/bin/sh", "-i"]);
    }
    Err(command.exec().into())
}
