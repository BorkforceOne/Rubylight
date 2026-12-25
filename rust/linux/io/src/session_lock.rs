//! Tells Work when the local login is locked: by its LockedHint, or by the
//! desktop's screen saver service.
use crate::process::{SessionChange, SessionSignals};
use anyhow::{Context, Result, ensure};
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
        let (mut saver, active) = saver.unzip();
        let mut active = active.unwrap_or(false);
        // GetActive can block while the login locks or ends. Recheck the
        // pinned subscription before publishing an initial unlocked state.
        if !login.unchanged()? {
            locked = future::block_on(login.read(LOCKED))?;
            // If that read raced another desktop change, neither snapshot
            // can authorize Work. Never switch to a new owner during setup.
            if let Some(saver) = &mut saver {
                ensure!(saver.unchanged()?, "screen lock changed during setup");
            }
        }
        let login = changes(Some(login), Update::Login);
        let saver = changes(saver, Update::Saver);
        let tell = Arc::new(Mutex::new(tell));
        let callback = tell.clone();
        let (stop, stopped) = async_channel::bounded::<()>(1);
        let worker = std::thread::Builder::new()
            .name("session-lock".into())
            .spawn(move || {
                let send = |event| callback.lock().unwrap_or_else(|e| e.into_inner())(event);
                let mut compositor = idle::Idle::watch(UNATTENDED)
                    .inspect_err(|error| tracing::debug!("{error:#}"))
                    .ok();
                let mut idle = || {
                    if let Some(at) = crate::local_input::last_input() {
                        return Some(at.elapsed());
                    }
                    if let Some(compositor) = &mut compositor {
                        return compositor.now().ok()?.then_some(UNATTENDED);
                    }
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
                    events.next(),
                )) {
                    let was = locked || active;
                    match update {
                        Update::Login(Ok(value)) => locked = value,
                        Update::Saver(Ok(value)) => active = value,
                        Update::Saver(Err(error)) if !active => {
                            tracing::debug!(%error, "only login1 still reports screen locks");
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
                        let lock = changed(now, if now { idle() } else { None });
                        tracing::info!(?lock, "the login's screen lock changed");
                        send(lock);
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
