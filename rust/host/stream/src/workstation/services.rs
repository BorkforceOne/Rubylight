//! Installed Work services. The host holds only authenticated worker pipes,
//! locally pinned executable approvals and attachment-scoped transport state.
//! Every Windows capture and input operation runs in the limited child.
pub(super) mod child;
mod displays;
mod files;
mod startup;
pub use startup::{readiness, start};

use super::{
    recovery::{Mutation, Outcome, Recovery, Step},
    worker::{Action, FileRequest, Inventory, Result, Services},
};
use crate::state::{Host, Shared};
use anyhow::ensure;
use butterpollo_session::workstation::{
    Attachment, Effects, IsolationEvidence, PresentationId, Role,
    catalog::Approved,
    presentation::{
        bridge::AccessUnit,
        feed::{input::Event, video::Topology},
    },
    provider::{ProviderError::Unavailable, ProviderFrame, ProviderSession, audio, clipboard},
    supervisor::Application,
    transfer::service,
};
use butterpollo_win_io::workstation::{
    self,
    supervisor::service::{Answer, Operation, WorkerLink},
};
use rubylight_native_api::workstation as wire;
use serde_json::Value;
use std::{
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// The only interface to the browser transport. The implementation never
/// receives a gaming host, game credentials, or the ordinary input sink.
pub trait BrowserPeers: Send + Sync {
    fn signal(
        &self,
        visit: u64,
        session: BrowserSession,
        message: &Value,
    ) -> anyhow::Result<Option<Value>>;
    fn video(&self, member: &Attachment, unit: &AccessUnit) -> bool;
    fn pending(&self, member: &Attachment) -> bool;
    fn alive(&self, _visit: u64) -> bool {
        false
    }
    fn close(&self, visit: u64);
    fn interrupt(&self);
}
pub type BrowserInputHandler = Arc<dyn Fn(Event, Option<(i16, bool)>) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct BrowserSession {
    pub member: Attachment,
    pub control: bool,
    pub current: Arc<dyn Fn() -> bool + Send + Sync>,
    pub input: BrowserInputHandler,
    pub size: (u32, u32),
    pub connected: Arc<AtomicBool>,
    pub release: Arc<dyn Fn() + Send + Sync>,
}
/// Resolve candidates only for the address family configured on this host.
pub fn browser_addresses(bind: std::net::IpAddr) -> Vec<std::net::IpAddr> {
    if !bind.is_unspecified() {
        return vec![bind];
    }
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| {
            i.oper_status == if_addrs::IfOperStatus::Up
                && !i.is_loopback()
                && i.ip().is_ipv4() == bind.is_ipv4()
        })
        .map(|i| i.ip())
        .collect()
}
pub(super) fn credential(
    h: &Shared,
    m: &Attachment,
) -> Option<butterpollo_session::workstation::access::ControllerAccess> {
    let paired = h.paired.read().ok()?;
    let c = paired.clients.iter().find(|c| c.uuid == m.device)?;
    h.work_access.control_evidence(&paired.clients, c, m.path)
}
struct Observation {
    controller: Option<butterpollo_session::workstation::AttachmentId>,
    session: ProviderSession,
    at: Instant,
    audio: (u64, u64),
}
struct Counters {
    since: Instant,
    frames: u64,
    bytes: u64,
}
impl Default for Counters {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            bytes: 0,
        }
    }
}
pub struct WindowsServices {
    host: Weak<Host>,
    pub(super) worker: WorkerLink,
    pub(super) playback: bool,
    initial: u64,
    started: AtomicBool,
    playback_route: Arc<AtomicU64>,
    listening: Arc<AtomicBool>,
    admission: Mutex<Option<Arc<dyn Fn() -> bool + Send + Sync>>>,
    apps: Approved,
    observed: Mutex<Option<Observation>>,
    counters: Mutex<Counters>,
    epoch: Arc<AtomicU64>,
    clipboard: Mutex<Option<(clipboard::Link, clipboard::Revision)>>,
    uploads: Mutex<files::Uploads>,
    sockets: Mutex<Vec<Weak<std::net::TcpStream>>>,
    browser: Arc<dyn BrowserPeers>,
    decision: Mutex<Option<(Attachment, u64, u64)>>,
}
fn require(check: bool) -> Result<()> {
    check.then_some(()).ok_or(Unavailable)
}
fn unix_time(t: u64) -> Result<u64> {
    t.checked_div(10000)
        .and_then(|ms| ms.checked_sub(11644473600000))
        .filter(|n| *n > 0)
        .ok_or(Unavailable)
}
fn live(h: &Shared) -> bool {
    !h.stop.load(Ordering::Acquire)
        && !h.restart.load(Ordering::Acquire)
        && !h.work_access.disconnect_pending()
}
fn current(h: &Shared, m: &Attachment) -> bool {
    live(h)
        && h.paired.read().is_ok_and(|paired| {
            paired
                .clients
                .iter()
                .find(|c| c.uuid == m.device)
                .is_some_and(|c| match m.role {
                    Role::Control => h
                        .work_access
                        .control_evidence(&paired.clients, c, m.path)
                        .is_some(),
                    Role::Viewer => h
                        .work_access
                        .viewer_evidence(&paired.clients, c, m.path)
                        .is_some(),
                })
        })
}
impl WindowsServices {
    fn session(&self, generation: u64) -> Result<ProviderSession> {
        self.observed
            .lock()
            .map_err(|_| Unavailable)?
            .as_ref()
            .filter(|o| o.session.generation == generation)
            .map(|o| o.session.clone())
            .ok_or(Unavailable)
    }
    // Detach advances the attachment generation while the retained worker
    // and its IPC generation stay pinned. Only the newly admitted controller
    // may use that mapping, never a delayed record from the previous visit.
    fn controller_session(&self, m: &Attachment) -> Result<ProviderSession> {
        require(m.role == Role::Control)?;
        self.observed
            .lock()
            .map_err(|_| Unavailable)?
            .as_ref()
            .filter(|o| o.controller == Some(m.id))
            .map(|o| o.session.clone())
            .ok_or(Unavailable)
    }
    fn active(&self) -> bool {
        self.host.upgrade().is_some_and(|h| live(&h))
    }
    fn valid(&self, m: &Attachment) -> bool {
        self.host.upgrade().is_some_and(|h| current(&h, m))
    }
    fn rpc(
        &self,
        s: &ProviderSession,
        op: Operation,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Answer> {
        require(&self.session(s.generation)? == s)?;
        let epoch = self.epoch.load(Ordering::Acquire);
        self.worker
            .call(s, op, &|| {
                self.active() && self.epoch.load(Ordering::Acquire) == epoch && allowed()
            })
            .map_err(|_| Unavailable)
    }
    fn clipboard_revision(&self, s: &ProviderSession) -> Result<(clipboard::Revision, bool)> {
        let Answer::Revision(n, text) = self.rpc(s, Operation::Clipboard, &|| true)? else {
            return Err(Unavailable);
        };
        Ok((clipboard::Revision::new(n.into()).ok_or(Unavailable)?, text))
    }
    fn snapshot(
        &self,
        s: &ProviderSession,
    ) -> Result<(Topology, Vec<workstation::supervisor::service::Process>)> {
        let Answer::Inventory {
            displays,
            processes,
        } = self.rpc(s, Operation::Inventory, &|| true)?
        else {
            return Err(Unavailable);
        };
        require(
            processes.len() <= self.apps.len()
                && processes.iter().all(|p| {
                    self.apps.contains_key(&p.app) && p.pid > 0 && p.pid != s.identity.worker_pid
                }),
        )?;
        Ok((Topology::decode(&displays).ok_or(Unavailable)?, processes))
    }
    fn release(&self, generation: u64, input: bool, media: bool) -> Result<()> {
        if input || media {
            self.browser.interrupt();
            if media {
                self.listening.store(false, Ordering::Release);
            }
            *self.decision.lock().map_err(|_| Unavailable)? = None;
        }
        let Ok(session) = self.session(generation) else {
            return Ok(());
        };
        let result = self
            .worker
            .call(&session, Operation::Release { input, media }, &|| true);
        require(matches!(result, Ok(Answer::Done)))
    }
}
const OWNER: &str = "rubylight.windows.child.v1";
fn desktop(generation: u64) -> Mutation {
    Mutation {
        step: Step::Desktop,
        generation,
        owner: OWNER.into(),
        resource: "supervised-child".into(),
        previous: false.into(),
        desired: true.into(),
    }
}
impl Recovery for WindowsServices {
    fn restore_if_owned(&self, m: &Mutation) -> anyhow::Result<Outcome> {
        if m.step == Step::Display {
            return self.restore_display(m);
        }
        ensure!(
            m.generation != 0 && *m == desktop(m.generation),
            "unknown Work ownership"
        );
        // Only SupervisedDesktop::end owns sign-out. After a crash an
        // existing session can never be adopted or ended via a file.
        let now = workstation::inventory()?;
        ensure!(
            now.child_session_id_known && now.child_session_id.is_none(),
            "Work child cleanup needs local confirmation"
        );
        Ok(Outcome::AlreadyReleased)
    }
}
impl Services for WindowsServices {
    fn interrupt(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.listening.store(false, Ordering::Release);
        self.playback_route.store(0, Ordering::Release);
        self.worker.interrupt();
        let sockets = std::mem::take(&mut *self.sockets.lock().unwrap_or_else(|e| e.into_inner()));
        for stream in sockets.into_iter().filter_map(|s| s.upgrade()) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        self.browser.interrupt();
    }
    fn track_socket(&self, socket: Weak<std::net::TcpStream>) -> bool {
        let Ok(mut sockets) = self.sockets.lock() else {
            return false;
        };
        sockets.retain(|s| s.strong_count() != 0);
        if !self.active() || sockets.len() >= 32 {
            return false;
        }
        sockets.push(socket);
        true
    }
    fn authorize_start(&self, grant: Option<Arc<dyn Fn() -> bool + Send + Sync>>) {
        *self.admission.lock().unwrap_or_else(|e| e.into_inner()) = grant;
    }
    fn security_keys(
        &self,
        session: &ProviderSession,
    ) -> Option<Arc<workstation::webauthn::Bridge>> {
        if !self.active() || self.session(session.generation).ok()?.identity != session.identity {
            return None;
        }
        self.worker.security_keys(session)
    }
    fn approved(&self) -> Option<Approved> {
        self.active().then(|| self.apps.clone())
    }
    fn controller_admitted(&self, s: &ProviderSession, m: &Attachment) {
        if let Ok(mut observed) = self.observed.lock()
            && let Some(o) = observed.as_mut()
            && &o.session == s
            && m.role == Role::Control
        {
            o.controller = Some(m.id);
        }
    }
    fn observe(&self, s: &ProviderSession) -> Result<IsolationEvidence> {
        let proof = self.worker.observe(s).map_err(|_| Unavailable)?;
        require(proof.session.target == s.identity)?;
        let mut last = self.observed.lock().map_err(|_| Unavailable)?;
        require(last.as_ref().is_none_or(|o| o.session == *s))?;
        let controller = last.as_ref().and_then(|o| o.controller);
        *last = Some(Observation {
            controller,
            session: s.clone(),
            at: Instant::now(),
            audio: (proof.media.audio_lease, proof.device.device_lease),
        });
        Ok(proof)
    }
    fn first_frame(
        &self,
        s: &ProviderSession,
        presentation: PresentationId,
    ) -> Result<ProviderFrame> {
        let grant = self.admission.lock().map_err(|_| Unavailable)?.clone();
        let Answer::Frame(sequence) = self.rpc(s, Operation::First, &|| {
            self.started.load(Ordering::Acquire) || grant.as_ref().is_some_and(|check| check())
        })?
        else {
            return Err(Unavailable);
        };
        require(sequence != 0)?;
        self.started.store(true, Ordering::Release);
        Ok(ProviderFrame {
            identity: s.identity.clone(),
            presentation,
            sequence,
        })
    }
    fn effects(&self, generation: u64, effects: Effects) -> Result<()> {
        if effects.detach_peripherals || effects.release_input || effects.stop_media {
            self.worker.interrupt_keys();
        }
        if effects.close_channels || effects.stop_media {
            if let Some(o) = self.observed.lock().map_err(|_| Unavailable)?.as_mut() {
                o.controller = None;
            }
            *self.clipboard.lock().map_err(|_| Unavailable)? = None;
        }
        if effects.release_input || effects.stop_media {
            self.release(generation, effects.release_input, effects.stop_media)?;
        }
        Ok(())
    }
    fn shutdown(&self, generation: u64) -> Result<()> {
        self.interrupt();
        let mut slot = self.observed.lock().map_err(|_| Unavailable)?;
        require(
            slot.as_ref()
                .is_none_or(|o| o.session.generation == generation),
        )?;
        *slot = None;
        self.started.store(false, Ordering::Release);
        *self.uploads.lock().map_err(|_| Unavailable)? = Default::default();
        *self.counters.lock().map_err(|_| Unavailable)? = Default::default();
        Ok(())
    }
    fn inventory(&self, s: &ProviderSession) -> Result<Inventory> {
        let (topology, processes) = self.snapshot(s)?;
        let mut inv = Inventory {
            displays: topology
                .displays()
                .iter()
                .copied()
                .map(Into::into)
                .collect(),
            ..Inventory::default()
        };
        inv.processes.push(wire::ProcessSummary {
            pid: s.identity.worker_pid,
            created_unix_ms: unix_time(s.identity.worker_created)?,
            kind: wire::ProcessKind::Worker,
        });
        for &id in self.apps.keys() {
            let running = processes.iter().find(|p| p.app == id);
            inv.apps.push(wire::WorkApp {
                app_id: id,
                state: if running.is_some() {
                    wire::AppState::Running
                } else {
                    wire::AppState::Closed
                },
                presentation: None,
            });
            if let Some(p) = running {
                inv.processes.push(wire::ProcessSummary {
                    pid: p.pid,
                    created_unix_ms: unix_time(p.created)?,
                    kind: wire::ProcessKind::App,
                });
            }
        }
        let observed = self.observed.lock().map_err(|_| Unavailable)?;
        let o = observed.as_ref().ok_or(Unavailable)?;
        if self.playback {
            inv.peripherals.push(wire::PeripheralSummary {
                id: o.audio.1,
                class: wire::PeripheralClass::Playback,
                attached: self.listening.load(Ordering::Acquire)
                    && self.playback_route.load(Ordering::Acquire) != 0,
            });
        }
        let stats = self.counters.lock().map_err(|_| Unavailable)?;
        let ms = stats.since.elapsed().as_millis().max(1) as u64;
        inv.telemetry = Some(wire::Telemetry {
            video_rate_millihz: (stats.frames.saturating_mul(1_000_000) / ms) as u32,
            bitrate_kbps: (stats.bytes.saturating_mul(8) / ms) as u32,
            sample_age_ms: o.at.elapsed().as_millis() as u64,
        });
        Ok(inv)
    }
    fn plan(&self, generation: u64, action: &Action) -> Result<Vec<Mutation>> {
        require(generation != 0 && self.active())?;
        if matches!(action, Action::Start) {
            return Ok(vec![desktop(generation)]);
        }
        let session = self.session(generation)?;
        if let Action::Displays(op) = action {
            let (topology, _) = self.snapshot(&session)?;
            return self.plan_display(generation, &topology, op);
        }
        // User-directed close requests are not reversible system mutations.
        // No physical display, audio default or limiter is ever changed.
        Ok(vec![])
    }
    fn execute(
        &self,
        s: &ProviderSession,
        action: &Action,
        allowed: &dyn Fn() -> bool,
    ) -> Result<()> {
        require(allowed())?;
        let (topology, processes) = self.snapshot(s)?;
        let process = match action {
            Action::Apps(wire::AppsOperation::CloseWindow { app_id }) => {
                processes.iter().find(|p| p.app == *app_id)
            }
            Action::Manage(wire::ManageOperation::TerminateProcess {
                pid,
                created_unix_ms,
            }) => processes
                .iter()
                .find(|p| p.pid == *pid && unix_time(p.created).ok() == Some(*created_unix_ms)),
            Action::Manage(
                wire::ManageOperation::AttachPeripheral { peripheral }
                | wire::ManageOperation::DetachPeripheral { peripheral },
            ) => {
                let route = self.playback_route.load(Ordering::Acquire);
                require(
                    self.playback
                        && route != 0
                        && self
                            .observed
                            .lock()
                            .map_err(|_| Unavailable)?
                            .as_ref()
                            .is_some_and(|o| o.audio.1 == *peripheral && o.session == *s),
                )?;
                let attach = matches!(
                    action,
                    Action::Manage(wire::ManageOperation::AttachPeripheral { .. })
                );
                require(allowed())?;
                if !attach {
                    self.listening.store(false, Ordering::Release);
                    require(matches!(
                        self.rpc(s, Operation::StopPlayback(route), allowed)?,
                        Answer::Done
                    ))?;
                } else {
                    require(self.playback_route.load(Ordering::Acquire) == route)?;
                    self.listening.store(true, Ordering::Release);
                }
                return Ok(());
            }
            Action::Displays(op) => return self.set_display(s, &topology, op, allowed),
            Action::RestartApps => {
                require(allowed())?;
                self.browser.interrupt();
                return require(matches!(
                    self.rpc(
                        s,
                        Operation::Restart {
                            generation: s.generation
                        },
                        allowed
                    )?,
                    Answer::Done
                ));
            }
            _ => return Err(Unavailable),
        }
        .ok_or(Unavailable)?;
        require(matches!(
            self.rpc(
                s,
                Operation::Close {
                    app: process.app,
                    pid: process.pid,
                    created: process.created,
                    wait: matches!(action, Action::Manage(_)),
                },
                allowed
            )?,
            Answer::Done
        ))
    }
    fn windows(&self, publisher: &Attachment, member: &Attachment) -> Result<Vec<Application>> {
        require(
            publisher.role == Role::Control
                && publisher.generation == member.generation
                && publisher.presentation == member.presentation
                && self.valid(publisher)
                && self.valid(member),
        )?;
        let (_, mut p) = self.snapshot(&self.controller_session(publisher)?)?;
        p.sort_by_key(|p| p.app != self.initial);
        require(p.first().is_some_and(|p| p.app == self.initial))?;
        Ok(p.into_iter()
            .map(|p| Application {
                id: p.app,
                reopen: None,
            })
            .collect())
    }
    fn emit(
        &self,
        m: &Attachment,
        track: (u64, u64),
        packets: &[Vec<u8>],
        send: &mut dyn FnMut(&[u8]) -> bool,
    ) -> bool {
        let epoch = self.epoch.load(Ordering::Acquire);
        if packets.is_empty() || !self.valid(m) {
            return false;
        }
        let mut bytes = 0;
        for packet in packets {
            let Ok(record) = rubylight_wire::work_bind::video_record(m.generation, track, packet)
            else {
                return false;
            };
            if self.epoch.load(Ordering::Acquire) != epoch || !self.active() || !send(&record) {
                return false;
            }
            bytes += packet.len() as u64;
        }
        if let Ok(mut stats) = self.counters.lock() {
            stats.frames += 1;
            stats.bytes += bytes;
        }
        true
    }
    fn audio(&self, route: &audio::Route) -> Result<Option<Box<dyn audio::AudioPort>>> {
        if !self.playback || route.direction() != audio::Direction::Playback {
            return Ok(None);
        }
        let observed = self.observed.lock().map_err(|_| Unavailable)?;
        require(
            observed
                .as_ref()
                .is_some_and(|o| &o.session == route.session() && o.audio == route.leases()),
        )?;
        let id = rand::random::<u64>().max(1);
        let opened = self.epoch.load(Ordering::Acquire);
        require(
            self.playback_route
                .compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire)
                .is_ok(),
        )?;
        self.listening.store(true, Ordering::Release);
        Ok(Some(Box::new(Playback {
            link: self.worker.clone(),
            id,
            active: self.playback_route.clone(),
            listening: self.listening.clone(),
            route: route.clone(),
            epoch: self.epoch.clone(),
            opened,
        })))
    }
    fn revision(&self, s: &ProviderSession) -> Result<clipboard::Revision> {
        self.clipboard_revision(s).map(|v| v.0)
    }
    fn clipboard_change(
        &self,
        m: &Attachment,
        link: clipboard::Link,
    ) -> Option<(clipboard::Revision, clipboard::Format)> {
        let (n, text) = self
            .clipboard_revision(&self.controller_session(m).ok()?)
            .ok()?;
        let old = self.clipboard.lock().ok()?.replace((link, n))?;
        (old.0 == link && old.1 < n && text).then_some((n, clipboard::Format::Text))
    }
    fn copy(
        &self,
        s: &ProviderSession,
        revision: clipboard::Revision,
        format: clipboard::Format,
        allowed: &dyn Fn() -> bool,
    ) -> Result<std::result::Result<clipboard::Item, clipboard::Error>> {
        if format != clipboard::Format::Text {
            return Ok(Err(clipboard::Error::Denied));
        }
        Ok(
            match self.rpc(
                s,
                Operation::Read(revision.get().try_into().map_err(|_| Unavailable)?),
                allowed,
            )? {
                Answer::Text(text) => Ok(clipboard::Item::Text(text)),
                _ => Err(clipboard::Error::Conflict),
            },
        )
    }
    fn paste(
        &self,
        s: &ProviderSession,
        revision: clipboard::Revision,
        item: clipboard::Item,
        allowed: &dyn Fn() -> bool,
    ) -> Result<std::result::Result<clipboard::Revision, clipboard::Error>> {
        let n = revision.get().try_into().map_err(|_| Unavailable)?;
        let op = match &item {
            clipboard::Item::Text(t) if t.len() <= 8192 => Operation::Write(n, t.clone()),
            clipboard::Item::Files(_) => Operation::Files(n),
            _ => return Ok(Err(clipboard::Error::Denied)),
        };
        let Answer::Revision(now, _) = self.rpc(s, op, allowed)? else {
            return Ok(Err(clipboard::Error::Conflict));
        };
        require(now > n)?;
        self.uploads
            .lock()
            .map_err(|_| Unavailable)?
            .remember(&item);
        Ok(Ok(clipboard::Revision::new(now.into()).ok_or(Unavailable)?))
    }
    fn file(
        &self,
        m: &Attachment,
        offer: Option<service::Offer>,
        resume: bool,
    ) -> Option<FileRequest> {
        let h = self.host.upgrade()?;
        if !self.valid(m) || m.role != Role::Control {
            return None;
        }
        self.uploads.lock().ok()?.prepare(&h, m, offer, resume)
    }
    fn file_bound(&self, m: &Attachment, link: service::Link) {
        if let Ok(mut uploads) = self.uploads.lock() {
            uploads.bound(m, link)
        }
    }
    fn committed(&self, m: &Attachment, file: std::fs::File) -> Result<()> {
        let h = self.host.upgrade().ok_or(Unavailable)?;
        let grant = credential(&h, m).ok_or(Unavailable)?;
        self.uploads
            .lock()
            .map_err(|_| Unavailable)?
            .commit(m, file, &|| {
                live(&h) && grant.allows_upload() && credential(&h, m).as_ref() == Some(&grant)
            })
            .map_err(|_| Unavailable)
    }
    fn approve_browser(&self, m: &Attachment, visit: u64) -> bool {
        if m.role != Role::Control || !self.valid(m) {
            return false;
        }
        let Some(h) = self.host.upgrade() else {
            return false;
        };
        let idle = h.sessions.try_lock().ok().and_then(|mut s| s.watch_idle());
        let Some(idle) = idle else { return false };
        let mark = self.epoch.load(Ordering::Acquire);
        let epoch = self.epoch.clone();
        let allowed = butterpollo_session::workstation::provider::approval::confirm_browser(
            move || idle.current() && live(&h) && epoch.load(Ordering::Acquire) == mark,
            |request| workstation::approval::show(request).is_ok(),
        );
        if !allowed || !self.valid(m) {
            return false;
        }
        self.decision.lock().is_ok_and(|mut slot| {
            if mark != self.epoch.load(Ordering::Acquire)
                || slot.as_ref().is_some_and(|(_, _, when)| *when == mark)
            {
                return false;
            }
            *slot = Some((m.clone(), visit, mark));
            true
        })
    }
    fn browser_control(&self, m: &Attachment, visit: u64) -> bool {
        self.decision.lock().is_ok_and(|d| {
            d.as_ref().is_some_and(|(owner, id, mark)| {
                owner == m && *id == visit && *mark == self.epoch.load(Ordering::Acquire)
            })
        }) && self.valid(m)
    }
    fn signal(
        &self,
        m: &Attachment,
        visit: u64,
        control: bool,
        deadline: Instant,
        message: &Value,
    ) -> Result<Option<Value>> {
        require(self.valid(m) && (!control || self.browser_control(m, visit)))?;
        let session = self.controller_session(m)?;
        let epoch = self.epoch.clone();
        let mark = epoch.load(Ordering::Acquire);
        let h = self.host.clone();
        let grant = credential(&h.upgrade().ok_or(Unavailable)?, m).ok_or(Unavailable)?;
        let size = self
            .snapshot(&session)?
            .1
            .into_iter()
            .find(|p| p.app == self.initial)
            .and_then(|p| p.size)
            .filter(|(x, y)| *x > 0 && *y > 0)
            .ok_or(Unavailable)?;
        let current = grant.watch_grant();
        let connected = Arc::new(AtomicBool::new(true));
        let flag = connected.clone();
        let valid = Arc::new(move || {
            flag.load(Ordering::Acquire)
                && Instant::now() < deadline
                && epoch.load(Ordering::Acquire) == mark
                && current()
                && h.upgrade().is_some_and(|h| live(&h))
        });
        let link = self.worker.clone();
        let route = session.clone();
        let release = Arc::new(move || {
            if control {
                let _ = link.call(&route, Operation::ReleaseBrowser(visit), &|| true);
            }
        });
        let allowed = valid.clone();
        let worker = self.worker.clone();
        let app = self.initial;
        let input = Arc::new(move |event: Event, wheel| {
            if !control || !allowed() {
                return false;
            }
            let Ok(event) = event.encode() else {
                return false;
            };
            matches!(
                worker.call(
                    &session,
                    Operation::Browser {
                        visit,
                        app,
                        event,
                        wheel
                    },
                    &*allowed
                ),
                Ok(Answer::Done)
            )
        });
        self.browser
            .signal(
                visit,
                BrowserSession {
                    member: m.clone(),
                    control,
                    current: valid,
                    input,
                    size,
                    connected,
                    release,
                },
                message,
            )
            .map_err(|_| Unavailable)
    }
    fn browser_video(&self, m: &Attachment, unit: &AccessUnit) -> bool {
        self.valid(m) && self.browser.video(m, unit)
    }
    fn browser_alive(&self, visit: u64) -> bool {
        self.browser.alive(visit)
    }
    fn browser_pending(&self, m: &Attachment) -> bool {
        self.browser.pending(m)
    }
    fn close_browser(&self, visit: u64) {
        self.browser.close(visit);
        if let Ok(mut slot) = self.decision.lock()
            && slot.as_ref().is_some_and(|(_, id, _)| *id == visit)
            && let Some((m, _, _)) = slot.take()
            && let Ok(s) = self.controller_session(&m)
        {
            let _ = self
                .worker
                .call(&s, Operation::ReleaseBrowser(visit), &|| true);
        }
    }
}

struct Playback {
    active: Arc<AtomicU64>,
    listening: Arc<AtomicBool>,
    link: WorkerLink,
    id: u64,
    route: audio::Route,
    epoch: Arc<AtomicU64>,
    opened: u64,
}
impl audio::AudioPort for Playback {
    fn recheck(&self) -> Result<&audio::Route> {
        require(
            self.epoch.load(Ordering::Acquire) == self.opened
                && self.active.load(Ordering::Acquire) == self.id,
        )?;
        Ok(&self.route)
    }
    fn playback(&mut self, allowed: &dyn Fn() -> bool) -> Result<Option<audio::Block>> {
        self.recheck()?;
        if !self.listening.load(Ordering::Acquire) {
            return Ok(None);
        }
        let start = Instant::now();
        let Answer::Audio(samples) = self
            .link
            .call(self.route.session(), Operation::Playback(self.id), &|| {
                allowed() && self.listening.load(Ordering::Acquire) && self.recheck().is_ok()
            })
            .map_err(|_| Unavailable)?
        else {
            return Err(Unavailable);
        };
        if samples.is_empty() || start.elapsed() >= Duration::from_millis(50) {
            return Ok(None);
        }
        audio::Block::new(audio::Direction::Playback, &samples)
            .map(Some)
            .map_err(|_| Unavailable)
    }
    fn microphone(&mut self, _: &audio::Block, _: &dyn Fn() -> bool) -> Result<()> {
        Err(Unavailable)
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        if self
            .active
            .compare_exchange(self.id, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.listening.store(false, Ordering::Release);
        }
        let _ = self.link.call(
            self.route.session(),
            Operation::StopPlayback(self.id),
            &|| true,
        );
    }
}
