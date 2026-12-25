//! Tells Work when the local login is locked: by its LockedHint, or by the
//! desktop's screen saver service.
use crate::process::{SessionChange, SessionSignals};
use anyhow::{Context, Result};
use futures_lite::{Stream, StreamExt, future, stream};
use std::{
    pin::pin,
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::Duration,
};

mod idle;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lock {
    Found,
    Locked(By),
    Unlocked,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum By {
    Person,
    Itself,
}

/// A lock so long after the last input is the desktop's own.
const UNATTENDED: Duration = Duration::from_secs(10);

/// Who locked it, from how long ago the PC last had input. A desktop that doesn't say counts as a
/// person, which disconnects devices.
fn changed(locked: bool, idle: Option<Duration>) -> Lock {
    if !locked {
        Lock::Unlocked
    } else if idle.is_some_and(|time| time >= UNATTENDED) {
        Lock::Locked(By::Itself)
    } else {
        Lock::Locked(By::Person)
    }
}

/// How long ago the PC had input. The host's own monitor sees neither what comes from a stream nor
/// a key on a device of its own: it can tell that somebody is there, but not that nobody is.
fn unused(
    monitor: Option<Duration>,
    desktop: impl FnOnce() -> Option<Duration>,
) -> Option<Duration> {
    monitor.filter(|time| *time < UNATTENDED).or_else(desktop)
}

const LOCKED: &str = "LockedHint";

enum Update {
    Login(Result<bool>),
    Saver(Result<bool>),
}

/// Keep each subscription's pending property read across events from the
/// other bus. Dropping the stream cancels it, even if the service has hung.
fn changes(
    source: Option<SessionSignals>,
    update: fn(Result<bool>) -> Update,
) -> impl Stream<Item = Update> {
    stream::unfold(source, move |source| async move {
        let mut source = source?;
        let result = match source.next(LOCKED).await {
            Ok(SessionChange::Value(locked)) => Ok(locked),
            Ok(SessionChange::Invalidated) => source.read(LOCKED).await,
            Err(error) => Err(error),
        };
        let next = result.is_ok().then_some(source);
        Some((update(result), next))
    })
    .fuse()
}

pub struct SessionLockWatch {
    stop: async_channel::Sender<()>,
    worker: Option<JoinHandle<()>>,
    #[cfg(feature = "test-session-lock")]
    tell: Arc<Mutex<dyn FnMut(Lock) + Send>>,
}

impl SessionLockWatch {
    pub fn start(tell: impl FnMut(Lock) + Send + 'static) -> Result<Self> {
        let mut login = SessionSignals::login().context("Work requires login1 lock events")?;
        // A change from here on waits in the subscription.
        let mut locked = future::block_on(login.read(LOCKED))
            .context("Work requires the current login lock state")?;
        let desktop = zbus::blocking::connection::Builder::session()
            .and_then(|builder| builder.method_timeout(Duration::from_millis(250)).build())
            .ok();
        let saver = desktop
            .as_ref()
            .and_then(|bus| SessionSignals::saver(bus).ok());
        if saver.is_none() {
            tracing::warn!(
                "this desktop has no screen saver service: Work only notices a lock that sets the login's LockedHint"
            );
        }
        let (saver, active) = saver.unzip();
        let mut active = active.unwrap_or(false);
        let login = changes(Some(login), Update::Login);
        let saver = changes(saver, Update::Saver);
        let tell = Arc::new(Mutex::new(tell));
        let callback = tell.clone();
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let worker = std::thread::Builder::new()
            .name("session-lock".into())
            .spawn(move || {
                let send = |event| callback.lock().unwrap_or_else(|e| e.into_inner())(event);
                let watch = || {
                    idle::Idle::watch(UNATTENDED)
                        .inspect_err(|error| tracing::debug!("{error:#}"))
                        .ok()
                };
                let mut compositor = watch();
                let session = || {
                    let seconds = crate::wake::desktop_idle_seconds(desktop.as_ref()?).ok()?;
                    Some(Duration::from_secs(seconds.into()))
                };
                send(if locked || active {
                    Lock::Found
                } else {
                    Lock::Unlocked
                });
                let mut events = pin!(login.race(saver));
                while let Some(update) = future::block_on(future::or(
                    async {
                        let _ = stopped.recv().await;
                        None
                    },
                    future::or(events.next(), async {
                        if let Some(compositor) = &mut compositor {
                            compositor.follow().await;
                        }
                        future::pending().await
                    }),
                )) {
                    let was = locked || active;
                    match update {
                        Update::Login(Ok(value)) => locked = value,
                        Update::Saver(Ok(value)) => active = value,
                        // Unless only the desktop knew of a lock, whose end login1 can't tell.
                        Update::Saver(Err(error)) if locked || !active => {
                            tracing::debug!(%error, "only login1 still reports screen locks");
                            active = false;
                            continue;
                        }
                        Update::Login(Err(error)) | Update::Saver(Err(error)) => {
                            tracing::warn!(%error, "lost the screen lock watch");
                            if !was {
                                send(Lock::Locked(By::Person));
                            }
                            break;
                        }
                    }
                    let now = locked || active;
                    if was != now && !stopped.is_closed() {
                        let monitor = crate::local_input::last_input().map(|at| at.elapsed());
                        let mut lost = compositor.is_none();
                        let idle = || match compositor.as_mut().map(idle::Idle::now) {
                            Some(Ok(idle)) => idle.then_some(UNATTENDED),
                            Some(Err(_)) => {
                                lost = true;
                                None
                            }
                            None => session(),
                        };
                        let lock = changed(now, now.then(|| unused(monitor, idle)).flatten());
                        tracing::info!(?lock, "the login's screen lock changed");
                        send(lock);
                        // The compositor started again, or only came now: it tells from here on.
                        if lost {
                            compositor = watch();
                        }
                    }
                }
            })?;
        Ok(Self {
            stop,
            worker: Some(worker),
            #[cfg(feature = "test-session-lock")]
            tell,
        })
    }

    #[cfg(feature = "test-session-lock")]
    /// Synthetic Work sessions deliver lock events explicitly, without a desktop bus.
    pub fn fixture(tell: impl FnMut(Lock) + Send + 'static) -> Self {
        Self {
            stop: async_channel::bounded(1).0,
            worker: None,
            tell: Arc::new(Mutex::new(tell)),
        }
    }

    #[cfg(feature = "test-session-lock")]
    pub fn pretend(&self, locked: bool, session: u32, idle: Option<Duration>) {
        if crate::process::current_session().ok() == Some(session) {
            self.tell.lock().unwrap_or_else(|e| e.into_inner())(changed(locked, idle));
        }
    }
}

impl Drop for SessionLockWatch {
    fn drop(&mut self) {
        self.stop.close();
        if let Some(worker) = self.worker.take()
            && worker.thread().id() != std::thread::current().id()
        {
            let _ = worker.join();
        }
    }
}

#[test]
fn a_lock_is_the_desktops_own_only_when_nothing_was_used() {
    let ago = |seconds| Some(Duration::from_secs(seconds));
    let lock = |monitor, desktop| changed(true, unused(monitor, || desktop));
    assert_eq!(lock(ago(60), ago(60)), Lock::Locked(By::Itself));
    assert_eq!(lock(None, ago(60)), Lock::Locked(By::Itself));
    assert_eq!(lock(ago(1), ago(60)), Lock::Locked(By::Person));
    // Somebody locks it through a stream: the PC's own keyboard was not used.
    assert_eq!(lock(ago(60), ago(1)), Lock::Locked(By::Person));
    // The desktop doesn't say.
    assert_eq!(lock(ago(60), None), Lock::Locked(By::Person));
}
