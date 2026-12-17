//! Optional, local-only Windows provider provisioning. A startup measurement
//! signs out its own empty child before the listener becomes discoverable.
//!
//! The installed host reads `workstation-windows.json` in its configuration
//! directory on startup. The policy requires `enabled`, a dedicated `port`
//! and an ordered `applications` array of unique nonzero `id` and absolute
//! local `path` pairs. Only the first application starts on admission.
//! The optional `playback` flag defaults to false. Enabling it requires
//! independently verified non-default virtual speakers.
use super::*;
use crate::workstation::{WorkstationRuntime, recovery::RecoveryJournalV2};
use butterpollo_media_policy::rtsp::{Negotiated, WebRtcCodec};
use butterpollo_session::workstation::child::ChildDesktop;
use butterpollo_win_io::workstation::{
    Edition,
    desktop::SignIn,
    identity::ApprovedExecutable,
    supervisor::{ApprovedApplication, provisioned_desktop},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    net::{IpAddr, TcpListener},
    path::{Path, PathBuf},
    sync::LazyLock,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    enabled: bool,
    port: u16,
    #[serde(default)]
    playback: bool,
    applications: Vec<App>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct App {
    id: u64,
    path: PathBuf,
}
const DISABLED: &str = "Work is off. Configure workstation-windows.json locally with approved applications and restart the host.";
const MEASURE: &str = "Windows could not verify the private child display, encoder, input, audio, clipboard and device routes. Check child sign-in and privacy settings before retrying.";
const RECOVER: &str = "Work recovery could not confirm cleanup. Check the existing Windows child session and recovery journal locally.";
static STATUS: LazyLock<Mutex<BTreeMap<PathBuf, &'static str>>> = LazyLock::new(Default::default);
fn report(path: &Path, message: &'static str) {
    STATUS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.into(), message);
}
pub fn readiness(path: &Path) -> &'static str {
    STATUS
        .lock()
        .ok()
        .and_then(|m| m.get(path).copied())
        .unwrap_or(DISABLED)
}

pub fn start(h: &Shared, bind: IpAddr, browser: Arc<dyn BrowserPeers>) {
    let profile = h.directory.clone();
    let policy = profile.join("workstation-windows.json");
    if matches!(policy.try_exists(), Ok(false)) {
        return;
    }
    report(
        &profile,
        "Checking the isolated Windows child and the local Work policy.",
    );
    let host = h.clone();
    if std::thread::Builder::new()
        .name("work-startup".into())
        .spawn(move || {
            if let Err(message) = install(&host, bind, &policy, browser) {
                report(&host.directory, message);
                tracing::warn!(reason = message, "Work unavailable");
            }
        })
        .is_err()
    {
        report(&profile, "The Work startup check could not start.");
    }
}

fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(16385)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}
fn parse(bytes: &[u8]) -> Option<Policy> {
    if bytes.len() > 16384 {
        return None;
    }
    let p: Policy = serde_json::from_slice(bytes).ok()?;
    (p.port != 0
        && !p.applications.is_empty()
        && p.applications.len() <= butterpollo_session::workstation::supervisor::MAX_APPLICATIONS
        && p.applications
            .iter()
            .enumerate()
            .all(|(i, a)| a.id != 0 && !p.applications[..i].iter().any(|b| b.id == a.id)))
    .then_some(p)
}

fn provider(
    host: Weak<Host>,
    playback: bool,
    initial: u64,
    apps: Approved,
    browser: Arc<dyn BrowserPeers>,
) -> WindowsServices {
    WindowsServices {
        host,
        worker: WorkerLink::default(),
        playback,
        initial,
        apps,
        admission: Mutex::default(),
        started: AtomicBool::new(false),
        playback_route: Arc::default(),
        listening: Arc::default(),
        observed: Mutex::default(),
        counters: Mutex::default(),
        epoch: Arc::new(AtomicU64::new(1)),
        clipboard: Mutex::default(),
        uploads: Mutex::default(),
        browser,
        sockets: Mutex::default(),
        decision: Mutex::default(),
    }
}

fn install(
    h: &Shared,
    bind: IpAddr,
    path: &Path,
    browser: Arc<dyn BrowserPeers>,
) -> std::result::Result<(), &'static str> {
    const CONFIG: &str = "Review the local Work port and approved application list. Use unique IDs and absolute local executable paths.";
    let bytes = read(path).map_err(|_| CONFIG)?;
    let policy = parse(&bytes).ok_or(CONFIG)?;
    if !policy.enabled {
        return Err(DISABLED);
    }
    if !matches!(
        workstation::windows_edition(),
        Some(Edition::Pro | Edition::Enterprise)
    ) {
        return Err("Work requires a verified Windows Pro or Enterprise edition.");
    }
    if !butterpollo_win_io::process::is_system() {
        return Err("Start the installed host service in the signed-in console session.");
    }
    const PARENT: &str = "Enable Windows child sessions before signing in. Close any existing child session and sign in at the PC.";
    workstation::inventory()
        .and_then(|i| i.check_child_parent())
        .map_err(|_| PARENT)?;
    workstation::rdp::check()
        .map_err(|_| "Windows Remote Desktop must own the loopback RDP listener.")?;
    let config = h.config.read().map_err(|_| CONFIG)?.clone();
    let video = Negotiated::webrtc(1280, 720, 30, WebRtcCodec::H264, false, 8000, 2);
    let initial = policy.applications[0].id;
    let mut apps = Approved::new();
    let mut images = vec![];
    for app in policy.applications {
        let image = ApprovedExecutable::pin(&app.path).map_err(|_| CONFIG)?;
        images.push(ApprovedApplication::new(app.id, image, &video, &config).map_err(|_| CONFIG)?);
        apps.insert(app.id, Default::default());
    }
    let services = Arc::new(provider(
        Arc::downgrade(h),
        policy.playback,
        initial,
        apps,
        browser,
    ));
    let mut journal = RecoveryJournalV2::open(&h.directory).map_err(|_| RECOVER)?;
    journal.unwind(0, &*services).map_err(|_| RECOVER)?;
    let mut check = provisioned_desktop(
        SignIn::Automatic,
        images.clone(),
        services.worker.clone(),
        policy.playback,
    )
    .map_err(|_| CONFIG)?;
    if !live(h) {
        return Err(DISABLED);
    }
    journal.prepare(1, vec![desktop(1)]).map_err(|_| RECOVER)?;
    let proof = measure(&mut check, &services.worker);
    let closed = check.end(1);
    drop(check);
    // Always perform the independent ownership check, even on a failed
    // helper acknowledgement. An uncertain desktop remains journalled.
    let restored = journal.unwind(0, &*services);
    let proof = measurement_result(proof, closed.is_ok(), restored.is_ok())?;
    if !live(h) || read(path).ok().as_ref() != Some(&bytes) {
        return Err(DISABLED);
    }
    let socket = TcpListener::bind((bind, policy.port)).map_err(
        |_| "The configured Work TLS port is unavailable. Choose a free port and restart.",
    )?;
    WorkstationRuntime::register(h, &proof, services, socket, SignIn::Automatic, images).map_err(
        |_| "Work registration failed. Check the TLS identity, local policy and recovery journal.",
    )
}
fn measurement_result<T>(
    proof: Result<T>,
    closed: bool,
    restored: bool,
) -> std::result::Result<T, &'static str> {
    if !restored {
        if proof.is_err() {
            tracing::warn!(reason = MEASURE, "Work startup failed before recovery");
        }
        return Err(RECOVER);
    }
    let proof = proof.map_err(|_| MEASURE)?;
    closed.then_some(proof).ok_or(RECOVER)
}

fn measure(d: &mut impl ChildDesktop, link: &WorkerLink) -> Result<IsolationEvidence> {
    let pair = d.connect(1)?;
    let pin = d.pinned_worker(1)?.ok_or(Unavailable)?;
    let session = ProviderSession {
        generation: 1,
        identity: pin.target.clone(),
    };
    let first = link.observe(&session).map_err(|_| Unavailable)?;
    require(first.session == pin && d.recheck(1)? == pair)?;
    let verified = first.verify().map_err(|_| Unavailable)?;
    let next = link.observe(&session).map_err(|_| Unavailable)?;
    verified.revalidate(&next).map_err(|_| Unavailable)?;
    require(d.recheck(1)? == pair && d.pinned_worker(1)?.as_ref() == Some(&pin))?;
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_preserves_the_original_failure_when_restoration_is_confirmed() {
        for closed in [false, true] {
            assert_eq!(
                measurement_result::<()>(Err(Unavailable), closed, true),
                Err(MEASURE)
            );
            assert_eq!(
                measurement_result::<()>(Err(Unavailable), closed, false),
                Err(RECOVER)
            );
        }
        assert_eq!(measurement_result(Ok(()), false, true), Err(RECOVER));
        assert_eq!(measurement_result(Ok(()), true, true), Ok(()));
    }

    #[derive(Default)]
    struct Closed(AtomicBool);
    impl BrowserPeers for Closed {
        fn signal(&self, _: u64, _: BrowserSession, _: &Value) -> anyhow::Result<Option<Value>> {
            panic!("unbound browser")
        }
        fn pending(&self, _: &Attachment) -> bool {
            false
        }
        fn video(&self, _: &Attachment, _: &AccessUnit) -> bool {
            panic!("unbound video")
        }
        fn close(&self, _: u64) {}
        fn interrupt(&self) {
            self.0.store(true, Ordering::Release)
        }
    }
    #[test]
    fn windows_services_require_a_live_supervisor_and_keep_unowned_recovery_pending() {
        let peers = Arc::new(Closed::default());
        let provider = provider(Weak::new(), false, 1, Approved::new(), peers.clone());
        let session = ProviderSession {
            generation: 1,
            identity: butterpollo_session::workstation::SessionIdentity {
                provider: "native child session".into(),
                session_id: 1,
                account: "unverified".into(),
                logon_id: 1,
                desktop: r"WinSta0\Default".into(),
                worker_pid: std::process::id(),
                worker_created: 1,
            },
        };
        assert!(provider.observe(&session).is_err());
        assert!(provider.inventory(&session).is_err());
        assert!(
            provider
                .first_frame(&session, PresentationId::new())
                .is_err()
        );
        assert!(provider.revision(&session).is_err());
        assert!(provider.approved().is_none());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut reader = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        reader
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let connection = Arc::new(listener.accept().unwrap().0);
        provider
            .sockets
            .lock()
            .unwrap()
            .push(Arc::downgrade(&connection));
        let guard = provider.observed.lock().unwrap();
        provider.interrupt();
        assert!(peers.0.load(Ordering::Acquire));
        assert_eq!(std::io::Read::read(&mut reader, &mut [0u8; 1]).unwrap(), 0);
        drop(guard);
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut j = RecoveryJournalV2::open(&dir).unwrap();
        let mut unowned = desktop(1);
        unowned.owner = "different-owner".into();
        j.prepare(1, vec![unowned]).unwrap();
        assert!(j.unwind(0, &provider).is_err());
        assert_eq!(RecoveryJournalV2::open(&dir).unwrap().checkpoint(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn policy_cannot_supply_isolation_credentials_or_duplicate_approvals() {
        let mut p = serde_json::json!({"enabled":true,"port":55421,"applications":[{"id":1,"path":"app.exe"}]});
        let parses = |v: &Value| parse(&serde_json::to_vec(v).unwrap()).is_some();
        assert!(parses(&p));
        p["evidence"] = true.into();
        assert!(!parses(&p));
        p.as_object_mut().unwrap().remove("evidence");
        let duplicate = p["applications"][0].clone();
        p["applications"].as_array_mut().unwrap().push(duplicate);
        assert!(!parses(&p));
        assert!(parse(&[0; 16385]).is_none());
    }
}
