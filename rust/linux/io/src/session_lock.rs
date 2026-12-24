//! Changes to the desktop lock. Subscribe before reading the initial state so a lock during
//! startup cannot be missed. The watch owns its bus connection and releases it on drop.
use anyhow::{Result, ensure};
use std::sync::{Arc, Mutex};
use zbus::blocking::{Connection, Proxy};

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

fn changed(locked: bool, idle: Option<std::time::Duration>) -> Lock {
    if !locked {
        Lock::Unlocked
    } else if idle.is_some_and(|time| time.as_secs() > 10) {
        Lock::Locked(By::Itself)
    } else {
        Lock::Locked(By::Person)
    }
}

pub struct SessionLockWatch {
    bus: Option<Connection>,
    #[cfg(feature = "test-session-lock")]
    tell: Arc<Mutex<dyn FnMut(Lock) + Send>>,
}

impl SessionLockWatch {
    pub fn start(tell: impl FnMut(Lock) + Send + 'static) -> Result<Self> {
        const NAME: &str = "org.freedesktop.ScreenSaver";
        let bus = Connection::session()?;
        ensure!(
            crate::dbus::running(&bus, NAME),
            "desktop has no screen lock service"
        );
        let proxy = Proxy::new_owned(bus.clone(), NAME, "/org/freedesktop/ScreenSaver", NAME)?;
        let signals = proxy.receive_signal("ActiveChanged")?;
        let mut locked: bool = proxy.call("GetActive", &())?;
        let tell = Arc::new(Mutex::new(tell));
        let callback = tell.clone();
        std::thread::Builder::new()
            .name("session-lock".into())
            .spawn(move || {
                let send = |event| callback.lock().unwrap_or_else(|e| e.into_inner())(event);
                if locked {
                    send(Lock::Found);
                }
                for signal in signals {
                    if let Ok(value) = signal.body().deserialize::<bool>()
                        && value != locked
                    {
                        locked = value;
                        let idle = locked.then(|| crate::wake::idle_seconds().ok()).flatten();
                        send(changed(
                            locked,
                            idle.map(|s| std::time::Duration::from_secs(s.into())),
                        ));
                    }
                }
            })?;
        Ok(Self {
            bus: Some(bus),
            #[cfg(feature = "test-session-lock")]
            tell,
        })
    }

    #[cfg(feature = "test-session-lock")]
    pub fn pretend(&self, locked: bool, session: u32, idle: Option<std::time::Duration>) {
        if crate::process::current_session().ok() == Some(session) {
            self.tell.lock().unwrap_or_else(|e| e.into_inner())(changed(locked, idle));
        }
    }
}

impl Drop for SessionLockWatch {
    fn drop(&mut self) {
        if let Some(bus) = self.bus.take() {
            let _ = bus.close();
        }
    }
}
