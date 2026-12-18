//! Authenticated worker-only service and emergency pipes. No client can
//! choose an OS handle, desktop, path, executable, or capture target.
pub mod bulk;
use super::*;
use anyhow::bail;
use bulk::{Kind, Payload};
use butterpollo_session::workstation::{
    ClipboardBoundary, DeviceBoundary, InputBoundary, IsolationEvidence, MediaBoundary,
    SessionEvidence, provider::ProviderSession,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setup {
    pub video: Option<butterpollo_media_policy::workstation::app_video::AppVideo>,
    pub playback: bool,
    pub display: Option<(String, String, [u8; 16])>,
    pub pipes: Option<(String, String)>,
}
#[derive(Serialize, Deserialize)]
pub enum Operation {
    Observe,
    Inventory,
    Resize {
        previous: Vec<u8>,
        desired: Vec<u8>,
    },
    First,
    Desktop {
        app: u64,
        generation: u64,
    },
    Terminal {
        app: u64,
        generation: u64,
    },
    Restart {
        generation: u64,
    },
    Clipboard,
    ClearClipboard,
    Read(u32, Kind),
    Write(u32, Payload),
    Playback(u64),
    StopPlayback(u64),
    Close {
        app: u64,
        pid: u32,
        created: u64,
        wait: bool,
    },
    Browser {
        visit: u64,
        app: u64,
        event: [u8; 16],
        wheel: Option<(i16, bool)>,
    },
    ReleaseBrowser(u64),
    Release {
        input: bool,
        media: bool,
    },
}
#[derive(Serialize, Deserialize)]
pub struct Process {
    pub app: u64,
    pub pid: u32,
    pub created: u64,
    pub size: Option<(u32, u32)>,
    pub additional: Vec<u64>,
}
#[derive(Serialize, Deserialize)]
pub enum Answer {
    Sample {
        leases: [u64; 5],
        n: u64,
    },
    Inventory {
        displays: Vec<u8>,
        processes: Vec<Process>,
    },
    Frame(u64),
    Revision(u32, Option<Kind>),
    Data(Payload),
    Audio(Vec<i16>),
    Done,
    Denied,
    Authorize,
}
#[derive(Serialize, Deserialize)]
pub(in crate::workstation) struct Envelope<T> {
    pub generation: u64,
    pub sequence: u64,
    pub body: T,
}

pub(in crate::workstation) fn write<T: Serialize>(
    pipe: &WorkstationMedia,
    message: &T,
) -> Result<()> {
    let bytes = serde_json::to_vec(message)?;
    ensure!(bytes.len() <= 65536 && pipe.try_send(&bytes)?);
    Ok(())
}
pub(super) fn read<T: serde::de::DeserializeOwned>(
    pipe: &WorkstationMedia,
    until: Instant,
) -> Result<T> {
    while Instant::now() < until {
        if let Some(bytes) = pipe.try_receive()? {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        super::wait_for_pipe(Duration::from_micros(500));
    }
    bail!("workstation worker response expired")
}
struct PipeState {
    pipe: WorkstationMedia,
    sequence: u64,
}
struct Client {
    generation: u64,
    target: LaunchTarget,
    stamp: WorkerStamp,
    pin: identity::WorkerProcess,
    state: Mutex<PipeState>,
    fence: WorkstationMedia,
    lost: AtomicBool,
}

#[derive(Clone, Default)]
pub struct WorkerLink(
    Arc<Mutex<Option<Arc<Client>>>>,
    Arc<Mutex<Option<Arc<Owner>>>>,
    pub(super) Option<butterpollo_media_policy::workstation::app_video::AppVideo>,
);
struct Owner {
    keys: Arc<crate::workstation::webauthn::Bridge>,
    pid: u32,
    generation: u64,
    pipe: Mutex<WorkstationMedia>,
}
impl WorkerLink {
    pub fn with_video(
        mut self,
        video: butterpollo_media_policy::workstation::app_video::AppVideo,
    ) -> Self {
        self.2 = Some(video);
        self
    }
    pub(super) fn display_owner(
        &self,
        owner: &Helper,
        generation: u64,
        (pipe, keys): (WorkstationMedia, WorkstationMedia),
    ) -> Result<()> {
        owner.alive()?;
        let pid = owner.process.pid;
        ensure!(!owner.target.is_worker() && pipe.connected(pid)?);
        let mut active = self
            .1
            .lock()
            .map_err(|_| anyhow::anyhow!("display link unavailable"))?;
        ensure!(active.is_none());
        *active = Some(Arc::new(Owner {
            keys: crate::workstation::webauthn::Bridge::connected(keys, pid)?,
            generation,
            pid,
            pipe: Mutex::new(pipe),
        }));
        Ok(())
    }
    pub fn security_keys(
        &self,
        session: &ProviderSession,
    ) -> Option<Arc<crate::workstation::webauthn::Bridge>> {
        self.current().ok()?.verify(session).ok()?;
        let active = self.1.lock().ok()?;
        let owner = active.as_ref()?;
        (owner.generation == session.generation).then(|| owner.keys.clone())
    }
    /// Verified console session ID and user SID pinned to this active
    /// Workstation session, for binding Session 0 file impersonation cleanly.
    pub fn console_user(
        &self,
        session: &ProviderSession,
    ) -> Option<crate::user_folder::ExpectedUser> {
        let client = self.current().ok()?;
        client.verify(session).ok()?;
        Some(crate::user_folder::ExpectedUser {
            session_id: Some(client.target.console.session),
            account_sid: Some(client.target.console.sid.clone()),
        })
    }
    pub fn interrupt_keys(&self) {
        if let Ok(active) = self.1.lock()
            && let Some(owner) = active.as_ref()
        {
            owner.keys.interrupt();
        }
    }
    fn resize(
        &self,
        session: &ProviderSession,
        sequence: u64,
        size: (u32, u32, u16, u32),
        allowed: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let active = self
            .1
            .lock()
            .map_err(|_| anyhow::anyhow!("display link unavailable"))?;
        let owner = active.clone().context("missing display owner")?;
        drop(active);
        let pipe = owner
            .pipe
            .lock()
            .map_err(|_| anyhow::anyhow!("display link unavailable"))?;
        let generation = session.generation;
        ensure!(generation == owner.generation && allowed());
        let (width, height, scale, rotation) = size;
        write(
            &pipe,
            &Envelope {
                generation,
                sequence,
                body: (session.identity.session_id, width, height, scale, rotation),
            },
        )?;
        let reply: Envelope<bool> = read(&pipe, Instant::now() + Duration::from_secs(2))?;
        ensure!(reply.generation == generation && reply.sequence == sequence);
        Ok(reply.body)
    }
    fn current(&self) -> Result<Arc<Client>> {
        self.0
            .lock()
            .ok()
            .and_then(|v| v.clone())
            .context("no supervised workstation")
    }
    pub(super) fn connect(
        &self,
        worker: &Helper,
        generation: u64,
        pipe: WorkstationMedia,
        fence: WorkstationMedia,
    ) -> Result<()> {
        worker.alive()?;
        worker.target.recheck()?;
        let stamp = worker.stamp();
        ensure!(pipe.connected(stamp.pid)? && fence.connected(stamp.pid)?);
        let pin = identity::WorkerProcess::pin(
            stamp,
            worker.target.session(),
            worker.target.account_sid(),
        )?;
        let client = Arc::new(Client {
            generation,
            target: worker.target.clone(),
            stamp,
            pin,
            state: Mutex::new(PipeState { pipe, sequence: 0 }),
            fence,
            lost: AtomicBool::new(false),
        });
        let mut slot = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("worker link unavailable"))?;
        ensure!(slot.is_none());
        *slot = Some(client);
        Ok(())
    }
    pub(super) fn forget(&self, pid: u32) {
        let mut owner = self.1.lock().unwrap_or_else(|e| e.into_inner());
        if owner.as_ref().is_some_and(|o| o.pid == pid) {
            *owner = None;
        }
        drop(owner);
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|c| c.stamp.pid == pid)
            && let Some(c) = slot.take()
        {
            c.lost.store(true, Ordering::Release);
        }
    }
    /// A separate nonblocking message can overtake a blocked request or
    /// control transaction. No coordinator or RPC lock is needed.
    pub fn interrupt(&self) {
        self.interrupt_keys();
        if let Ok(c) = self.current()
            && !matches!(c.fence.try_send(&[1]), Ok(true))
        {
            c.lost.store(true, Ordering::Release)
        }
    }
    pub fn call(
        &self,
        s: &ProviderSession,
        op: Operation,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Answer> {
        let c = self.current()?;
        c.verify(s)?;
        let mut p = c
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("worker unavailable"))?;
        ensure!(!c.lost.load(Ordering::Acquire) && allowed());
        let seq = p
            .sequence
            .checked_add(1)
            .context("worker sequence expired")?;
        let generation = c.generation;
        let resize = if let Operation::Resize { desired, .. } = &op {
            let layout =
                butterpollo_session::workstation::presentation::feed::video::Topology::decode(
                    desired,
                )
                .context("invalid child topology")?;
            let [d] = layout.displays() else {
                bail!("one child display required")
            };
            use butterpollo_session::workstation::presentation::feed::video::Orientation;
            let rotation = match d.orientation {
                Orientation::Landscape => 0,
                Orientation::Portrait => 90,
                Orientation::LandscapeFlipped => 180,
                Orientation::PortraitFlipped => 270,
            };
            Some((d.width, d.height, d.scale_pct, rotation))
        } else {
            None
        };
        let limit = if matches!(op, Operation::Restart { .. }) {
            2 * MAX_APPLICATIONS
        } else {
            1
        };
        let result = (|| -> Result<Answer> {
            write(
                &p.pipe,
                &Envelope {
                    generation,
                    sequence: seq,
                    body: &op,
                },
            )?;
            let until = Instant::now() + Duration::from_secs(12);
            if let Operation::Write(_, data) = &op {
                data.send(&p.pipe, until)?;
            }
            let mut asked = 0;
            loop {
                let mut r: Envelope<Answer> = read(&p.pipe, until)?;
                ensure!(r.sequence == seq && generation == r.generation);
                if matches!(r.body, Answer::Authorize) {
                    ensure!(asked < limit);
                    asked += 1;
                    let mut authorized = !c.lost.load(Ordering::Acquire) && allowed();
                    if authorized && let Some(size) = resize {
                        c.target.recheck()?;
                        authorized = self.resize(s, seq, size, allowed)?;
                    }
                    write(
                        &p.pipe,
                        &Envelope {
                            generation,
                            sequence: seq,
                            body: authorized,
                        },
                    )?;
                    continue;
                }
                if let Answer::Data(data) = &mut r.body {
                    data.receive(&p.pipe, until)?;
                }
                c.pin.recheck()?;
                ensure!(!c.lost.load(Ordering::Acquire));
                return Ok(r.body);
            }
        })();
        if result.is_err() {
            c.lost.store(true, Ordering::Release);
            let _ = c.fence.try_send(&[1]);
        }
        p.sequence = seq;
        ensure!(allowed());
        result
    }
    pub fn observe(&self, s: &ProviderSession) -> Result<IsolationEvidence> {
        let c = self.current()?;
        c.verify(s)?;
        c.target.recheck()?;
        let Answer::Sample {
            leases: [display, audio, desktop, clipboard, device],
            n,
        } = self.call(s, Operation::Observe, &|| true)?
        else {
            bail!("missing Work observation")
        };
        c.target.recheck()?;
        c.verify(s)?;
        ensure!(Arc::ptr_eq(&c, &self.current()?));
        // The helper mints each lease only after verifying that boundary
        // locally. Every sample rechecks every pin and the console verifies
        // the WTS pair and the disabled RDP redirections separately.
        let snapshot = super::inventory()?;
        super::verify_pair(
            &snapshot,
            super::ChildSessions {
                parent: c.target.console.session,
                child: s.identity.session_id,
            },
        )?;
        let active = |id| {
            snapshot.sessions.iter().any(|entry| {
                entry.session_id == id
                    && entry.connection_status == crate::workstation::ConnectionStatus::Active
            })
        };
        let proof = IsolationEvidence {
            session: SessionEvidence {
                target: s.identity.clone(),
                target_active: active(s.identity.session_id),
                console_active: active(c.target.console.session),
                console_session_id: c.target.console.session,
                console_account: s.identity.account.clone(),
            },
            sample: n,
            media: MediaBoundary {
                display_lease: display,
                audio_lease: audio,
                display_bound: display != 0,
                audio_bound: audio != 0,
            },
            input: InputBoundary {
                desktop_lease: desktop,
                targets_worker: desktop != 0,
                console_isolated: c.target.console.session != s.identity.session_id,
                supported: desktop != 0,
            },
            clipboard: ClipboardBoundary {
                clipboard_lease: clipboard,
                isolated: clipboard != 0,
            },
            device: DeviceBoundary {
                device_lease: device,
                isolated: device != 0,
            },
        };
        proof
            .verify()
            .map_err(|_| anyhow::anyhow!("unverified Work routes"))?;
        Ok(proof)
    }
}
impl Client {
    fn verify(&self, s: &ProviderSession) -> Result<()> {
        let id = &s.identity;
        let account =
            AccountKey::from_verified_pair(&self.target.console.sid, self.target.account_sid())
                .map_err(|_| anyhow::anyhow!("worker account changed"))?;
        ensure!(
            !self.lost.load(Ordering::Acquire)
                && self.generation == s.generation
                && id.worker_pid == self.stamp.pid
                && id.worker_created == self.stamp.created
                && id.logon_id == self.stamp.logon
                && id.session_id == self.target.session()
                && id.session_id > 1
                && self.target.is_worker()
                && id.provider == "native child session"
                && id.desktop == r"WinSta0\Default"
                && account.matches(&id.account)
        );
        self.pin.recheck()
    }
}
