//! Authenticated worker-only service and emergency pipes. No client can
//! choose an OS handle, desktop, path, executable, or capture target.
pub mod bulk;
pub(super) mod media_wire;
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
use zeroize::{Zeroize, Zeroizing};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setup {
    pub video: Option<butterpollo_media_policy::workstation::app_video::AppVideo>,
    pub playback: bool,
    pub microphone_enabled: bool,
    pub display: Option<(String, String, [u8; 16])>,
    pub pipes: Option<(String, String, String)>,
    pub microphone: Option<String>,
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
    ClearClipboard {
        pending: Option<u32>,
    },
    Read(u32, Kind),
    Write(u32, Payload),
    Playback {
        route: u64,
        limit: u8,
    },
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
/// One 5 ms stereo block from a pinned child process mix. The age is
/// measured relative to the start of the worker call, never a wall clock.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybackPacket {
    pub age_us: u32,
    pub samples: Vec<i16>,
}
impl Drop for PlaybackPacket {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.samples);
    }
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
    Audio(Vec<PlaybackPacket>),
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
pub(super) fn write_bytes_retry(
    pipe: &WorkstationMedia,
    bytes: &[u8],
    until: Instant,
) -> Result<bool> {
    loop {
        if pipe.try_send(bytes)? {
            return Ok(true);
        }
        if Instant::now() >= until {
            return Ok(false);
        }
        super::wait_for_pipe(Duration::from_micros(250));
    }
}

pub(super) fn read_into_adaptive(
    pipe: &WorkstationMedia,
    buf: &mut Vec<u8>,
    until: Instant,
) -> Result<()> {
    let started = Instant::now();
    loop {
        if pipe.try_receive_into(buf)? {
            return Ok(());
        }
        if Instant::now() >= until {
            bail!("workstation worker response expired");
        }
        super::wait_for_pipe(if started.elapsed() < Duration::from_millis(50) {
            Duration::from_micros(250)
        } else {
            Duration::from_millis(2)
        });
    }
}

pub(super) fn read<T: serde::de::DeserializeOwned>(
    pipe: &WorkstationMedia,
    until: Instant,
) -> Result<T> {
    let mut bytes = Vec::new();
    read_into_adaptive(pipe, &mut bytes, until)?;
    Ok(serde_json::from_slice(&bytes)?)
}
struct PipeState {
    pipe: WorkstationMedia,
    sequence: u64,
}
struct MediaPipeState {
    pipe: WorkstationMedia,
    sequence: u64,
    dead: bool,
    tx_buf: Zeroizing<Vec<u8>>,
    rx_buf: Zeroizing<Vec<u8>>,
}
impl MediaPipeState {
    fn new(pipe: WorkstationMedia) -> Self {
        Self {
            pipe,
            sequence: 0,
            dead: false,
            tx_buf: Zeroizing::new(Vec::new()),
            rx_buf: Zeroizing::new(Vec::new()),
        }
    }
}
struct Client {
    generation: u64,
    target: LaunchTarget,
    stamp: WorkerStamp,
    pin: identity::WorkerProcess,
    state: Mutex<PipeState>,
    fence: WorkstationMedia,
    playback: Mutex<MediaPipeState>,
    pin_checked: Mutex<Option<Instant>>,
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
    microphone: Option<Mutex<MediaPipeState>>,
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
        microphone: Option<WorkstationMedia>,
    ) -> Result<()> {
        owner.alive()?;
        let pid = owner.process.pid;
        ensure!(!owner.target.is_worker() && pipe.connected(pid)?);
        if let Some(pipe) = &microphone {
            ensure!(pipe.connected(pid)?);
        }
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
            microphone: microphone.map(|pipe| Mutex::new(MediaPipeState::new(pipe))),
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
    /// Check only for cleanup of a failed worker. A successful result grants
    /// no right to resume the session or to sign out any Windows account.
    pub fn confirm_exit(&self, session: &ProviderSession) -> Result<bool> {
        let client = self.current()?;
        client.verify_binding(session)?;
        Ok(client.pin.confirm_exit()? && Arc::ptr_eq(&client, &self.current()?))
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
        playback: WorkstationMedia,
    ) -> Result<()> {
        worker.alive()?;
        worker.target.recheck()?;
        let stamp = worker.stamp();
        ensure!(
            pipe.connected(stamp.pid)?
                && fence.connected(stamp.pid)?
                && playback.connected(stamp.pid)?
        );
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
            playback: Mutex::new(MediaPipeState::new(playback)),
            pin_checked: Mutex::new(None),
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
    /// Dedicated playback request on its own pipe, mutex and sequence. Never
    /// blocks behind Observer/Clipboard calls on the shared services link.
    /// Full host process pin verification is bounded to once per
    /// `PLAYBACK_VERIFY_INTERVAL`; every batch is still fenced by the cheap
    /// atomic `lost` flag, the caller's live grant/route atomics and the
    /// helper's own bounded-period playback gate.
    pub fn call_playback(
        &self,
        s: &ProviderSession,
        op: Operation,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Answer> {
        let req = match op {
            Operation::Playback { route, limit } => media_wire::PlaybackReq::Pull { route, limit },
            Operation::StopPlayback(route) => media_wire::PlaybackReq::Stop { route },
            _ => bail!("unsupported playback pipe operation"),
        };
        let c = self.current()?;
        c.verify_binding(s)?;
        let mut p = c
            .playback
            .lock()
            .map_err(|_| anyhow::anyhow!("worker playback unavailable"))?;
        ensure!(!c.lost.load(Ordering::Acquire) && allowed());
        let seq = p
            .sequence
            .checked_add(1)
            .context("worker playback sequence expired")?;
        let generation = c.generation;
        let result = (|| -> Result<Answer> {
            c.check_playback_pin()?;
            ensure!(!c.lost.load(Ordering::Acquire) && allowed());
            let encoded = media_wire::encode_playback_request(generation, seq, req)?;
            let until = Instant::now() + Duration::from_secs(4);
            let sent = write_bytes_retry(&p.pipe, &encoded, until)?;
            ensure!(sent, "workstation playback request timed out");
            let p_mut = &mut *p;
            read_into_adaptive(&p_mut.pipe, &mut p_mut.rx_buf, until)?;
            let decoded = media_wire::decode_playback_response(&p.rx_buf);
            p.rx_buf.zeroize();
            p.rx_buf.clear();
            let (reply_gen, reply_seq, body) = decoded?;
            ensure!(reply_gen == generation && reply_seq == seq);
            ensure!(!c.lost.load(Ordering::Acquire));
            Ok(match body {
                media_wire::PlaybackResp::Audio(packets) => Answer::Audio(packets),
                media_wire::PlaybackResp::Done => Answer::Done,
                media_wire::PlaybackResp::Denied => Answer::Denied,
            })
        })();
        if result.is_err() {
            c.lost.store(true, Ordering::Release);
            let _ = c.fence.try_send(&[1]);
        }
        p.sequence = seq;
        ensure!(allowed());
        result
    }

    /// Deliver one authenticated Work microphone block to the limited owner
    /// helper that hosts `mstscax`. The caller's live route, grant and sample
    /// age predicate is checked immediately before the request is written.
    /// The owner helper copies the exact block into the local virtual capture
    /// endpoint and acknowledges before this call returns. A late or revoked
    /// block returns `Ok(false)` without disturbing the worker link.
    pub fn call_microphone(
        &self,
        s: &ProviderSession,
        samples: &[i16],
        started: Instant,
        allowed: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let c = self.current()?;
        c.verify_binding(s)?;
        ensure!(!c.lost.load(Ordering::Acquire));
        let active = self
            .1
            .lock()
            .map_err(|_| anyhow::anyhow!("display link unavailable"))?;
        let owner = active.clone().context("missing display owner")?;
        drop(active);
        ensure!(owner.generation == s.generation);
        let stream = owner
            .microphone
            .as_ref()
            .context("microphone unavailable")?;
        let mut p = stream
            .lock()
            .map_err(|_| anyhow::anyhow!("microphone pipe unavailable"))?;
        ensure!(!p.dead, "microphone pipe unavailable");
        if !allowed() {
            return Ok(false);
        }
        let seq = p
            .sequence
            .checked_add(1)
            .context("microphone sequence expired")?;
        let generation = s.generation;
        let age_us = u32::try_from(
            Instant::now()
                .saturating_duration_since(started)
                .as_micros(),
        )
        .unwrap_or(u32::MAX);
        media_wire::encode_mic_request(&mut p.tx_buf, generation, seq, age_us, samples)?;
        let clear = samples.is_empty();
        let clear_deadline = Instant::now() + Duration::from_millis(250);
        loop {
            if !clear && !allowed() {
                p.tx_buf.zeroize();
                p.tx_buf.clear();
                return Ok(false);
            }
            match p.pipe.try_send(&p.tx_buf) {
                Ok(true) => break,
                Ok(false) => {
                    if clear {
                        if Instant::now() >= clear_deadline {
                            p.tx_buf.zeroize();
                            p.tx_buf.clear();
                            bail!("microphone clear request timed out");
                        }
                    } else {
                        let age = Instant::now().saturating_duration_since(started);
                        if age >= butterpollo_media_policy::workstation::playback::BLOCK_EXPIRY {
                            p.tx_buf.zeroize();
                            p.tx_buf.clear();
                            return Ok(false);
                        }
                        let age_us = u32::try_from(age.as_micros()).unwrap_or(u32::MAX);
                        media_wire::update_mic_request_age(&mut p.tx_buf, age_us)?;
                    }
                    super::wait_for_pipe(Duration::from_micros(250));
                }
                Err(error) => {
                    p.tx_buf.zeroize();
                    p.tx_buf.clear();
                    return Err(error);
                }
            }
        }
        p.tx_buf.zeroize();
        p.tx_buf.clear();
        p.sequence = seq;
        let until = Instant::now() + Duration::from_secs(2);
        let p_mut = &mut *p;
        if let Err(error) = read_into_adaptive(&p_mut.pipe, &mut p_mut.rx_buf, until) {
            p_mut.dead = true;
            p_mut.rx_buf.zeroize();
            p_mut.rx_buf.clear();
            return Err(error);
        }
        let decoded = media_wire::decode_mic_reply(&p.rx_buf);
        p.rx_buf.zeroize();
        p.rx_buf.clear();
        let (reply_gen, reply_seq, delivered) = match decoded {
            Ok(decoded) => decoded,
            Err(error) => {
                p.dead = true;
                return Err(error);
            }
        };
        if reply_gen != generation || reply_seq != seq {
            p.dead = true;
            bail!("microphone reply sequence mismatch");
        }
        Ok(delivered && allowed())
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
        let pair = ChildSessions {
            parent: c.target.console.session,
            child: s.identity.session_id,
        };
        c.target.observe_pair(pair)?;
        let Answer::Sample {
            leases: [display, audio, desktop, clipboard, device],
            n,
        } = self.call(s, Operation::Observe, &|| true)?
        else {
            bail!("missing Work observation")
        };
        // call has just rechecked the pinned process after receiving the
        // sample. Require that it was the same client, then bracket the
        // independent WTS read with that pin and a fresh verification below.
        ensure!(Arc::ptr_eq(&c, &self.current()?));
        // The helper mints each lease only after verifying that boundary
        // locally. Every sample rechecks every pin and the console verifies
        // the WTS pair and the disabled RDP redirections separately.
        let snapshot = c.target.observe_pair(pair)?;
        c.verify(s)?;
        ensure!(Arc::ptr_eq(&c, &self.current()?));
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
    fn check_playback_pin(&self) -> Result<()> {
        let mut last = self
            .pin_checked
            .lock()
            .map_err(|_| anyhow::anyhow!("worker pin clock unavailable"))?;
        if last.is_none_or(|at| {
            at.elapsed()
                >= butterpollo_media_policy::workstation::playback::PLAYBACK_VERIFY_INTERVAL
        }) {
            self.pin.recheck()?;
            *last = Some(Instant::now());
        }
        ensure!(!self.lost.load(Ordering::Acquire));
        Ok(())
    }

    fn verify(&self, s: &ProviderSession) -> Result<()> {
        self.verify_binding(s)?;
        ensure!(!self.lost.load(Ordering::Acquire));
        self.pin.recheck()
    }

    fn verify_binding(&self, s: &ProviderSession) -> Result<()> {
        let id = &s.identity;
        let account =
            AccountKey::from_verified_pair(&self.target.console.sid, self.target.account_sid())
                .map_err(|_| anyhow::anyhow!("worker account changed"))?;
        ensure!(
            self.generation == s.generation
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
        Ok(())
    }
}
