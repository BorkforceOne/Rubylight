//! Share the PC's emergency shortcut on the existing hotkey or curtain thread.
//! Registration and callback dispatch are independent. Neither action runs
//! with a registry lock held and neither callback keeps the host alive.
use super::*;
use butterpollo_session::privacy_curtain::DismissKey;
use std::sync::{
    Weak,
    atomic::{AtomicBool, Ordering},
};

pub(crate) type Action = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct Registration {
    pub(crate) alive: Arc<AtomicBool>,
    // Retain a shared listener if its original subscriber changes settings.
    _owner: Box<dyn Send + Sync>,
}

impl Registration {
    pub(crate) fn new(owner: impl Send + Sync + 'static, alive: Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Self {
            alive,
            _owner: Box::new(owner),
        })
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
}

type Listener = Weak<dyn Fn() + Send + Sync>;

struct Panic {
    action: Listener,
    default_key: bool,
    alive: Weak<AtomicBool>,
}

#[derive(Default)]
struct Routes {
    dismiss: Option<Listener>,
    panic: Option<Panic>,
}

#[derive(Default)]
pub(crate) struct Shortcuts {
    primary: Mutex<Weak<Registration>>,
    routes: Mutex<Routes>,
    warned: AtomicBool,
}

impl Shortcuts {
    fn press(&self) {
        let (stop, dismiss) = {
            let routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
            let stop = routes
                .panic
                .as_ref()
                .filter(|p| {
                    p.default_key
                        || !p
                            .alive
                            .upgrade()
                            .is_some_and(|alive| alive.load(Ordering::Acquire))
                })
                .and_then(|p| p.action.upgrade());
            (stop, routes.dismiss.as_ref().and_then(Weak::upgrade))
        };
        if let Some(stop) = stop {
            stop();
        }
        if let Some(dismiss) = dismiss {
            dismiss();
        }
    }

    fn listener(self: &Arc<Self>) -> Action {
        let weak = Arc::downgrade(self);
        Arc::new(move || {
            if let Some(router) = weak.upgrade() {
                router.press();
            }
        })
    }

    pub(crate) fn panic_key(
        self: &Arc<Self>,
        default_key: bool,
        action: &Action,
        register: impl FnOnce(Action) -> Option<Arc<Registration>>,
    ) -> Option<Arc<Registration>> {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .panic = Some(Panic {
            action: Arc::downgrade(action),
            default_key,
            alive: Weak::new(),
        });
        let key = if default_key {
            let mut slot = self.primary.lock().unwrap_or_else(PoisonError::into_inner);
            slot.upgrade().filter(|r| r.is_alive()).or_else(|| {
                let key = register(self.listener())?;
                *slot = Arc::downgrade(&key);
                Some(key)
            })
        } else {
            register(action.clone())
        };
        if let Some(key) = &key
            && let Some(panic) = &mut self
                .routes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .panic
        {
            panic.alive = Arc::downgrade(&key.alive);
        }
        key
    }

    pub(super) fn curtain<T>(
        self: &Arc<Self>,
        dismiss: Action,
        start: impl FnOnce(
            bool,
            Action,
        )
            -> anyhow::Result<(T, Option<DismissKey>, Option<Arc<Registration>>)>,
    ) -> anyhow::Result<(T, Binding)> {
        let mut slot = self.primary.lock().unwrap_or_else(PoisonError::into_inner);
        let shared = slot.upgrade().filter(|r| r.is_alive());
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .dismiss = Some(Arc::downgrade(&dismiss));
        let (handle, key, own) = start(shared.is_some(), self.listener())?;
        let registration = shared.or(own);
        if key == Some(DismissKey::Primary)
            && let Some(r) = &registration
        {
            *slot = Arc::downgrade(r);
        }
        if !self.warned.swap(key.is_none(), Ordering::Relaxed) && key.is_none() {
            tracing::warn!(
                "no local privacy curtain shortcut available; end the stream to dismiss"
            );
        }
        Ok((
            handle,
            Binding {
                key,
                registration,
                _dismiss: dismiss,
            },
        ))
    }
}

pub(super) struct Binding {
    key: Option<DismissKey>,
    registration: Option<Arc<Registration>>,
    _dismiss: Action,
}

impl Binding {
    pub(super) fn needs_retry(&self) -> bool {
        self.registration.as_ref().is_some_and(|r| !r.is_alive())
    }

    pub(super) fn label(&self) -> Option<&'static str> {
        self.registration
            .as_ref()?
            .is_alive()
            .then_some(self.key?.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn registered() -> Arc<Registration> {
        Registration::new((), Arc::new(AtomicBool::new(true)))
    }

    fn count(counter: &Arc<AtomicUsize>) -> Action {
        let counter = counter.clone();
        Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })
    }

    #[test]
    fn one_press_runs_both_actions_in_either_order_without_holding_locks() {
        for first in [true, false] {
            let keys = Arc::new(Shortcuts::default());
            let presses = Arc::new(AtomicUsize::new(0));
            let action: Action = {
                let weak = Arc::downgrade(&keys);
                let presses = presses.clone();
                Arc::new(move || {
                    let keys = weak.upgrade().unwrap();
                    assert!(keys.primary.try_lock().is_ok());
                    assert!(keys.routes.try_lock().is_ok());
                    presses.fetch_add(1, Ordering::SeqCst);
                })
            };
            let mut callback = None;
            let mut panic = None;
            if first {
                panic = keys.panic_key(true, &action, |cb| {
                    callback = Some(cb);
                    Some(registered())
                });
            }
            let (_, binding) = keys
                .curtain(action.clone(), |shared, press| {
                    assert_eq!(shared, first);
                    let own = (!shared).then(|| {
                        callback = Some(press);
                        registered()
                    });
                    Ok(((), Some(DismissKey::Primary), own))
                })
                .unwrap();
            if !first {
                panic = keys.panic_key(true, &action, |_| panic!("duplicate registration"));
            }
            assert!(panic.is_some());
            assert_eq!(binding.label(), Some("Ctrl+Alt+Esc"));
            callback.unwrap()();
            assert_eq!(presses.load(Ordering::SeqCst), 2);
            let weak = Arc::downgrade(&keys);
            drop(keys);
            assert!(weak.upgrade().is_none());
        }
    }

    #[test]
    fn custom_panic_shortcut_is_independent_unless_registration_failed() {
        for available in [true, false] {
            let keys = Arc::new(Shortcuts::default());
            let stopped = Arc::new(AtomicUsize::new(0));
            let dismissed = Arc::new(AtomicUsize::new(0));
            let stop = count(&stopped);
            let mut custom = None;
            let _key = keys.panic_key(false, &stop, |cb| {
                available.then(|| {
                    custom = Some(cb);
                    registered()
                })
            });
            let (press, _binding) = keys
                .curtain(count(&dismissed), |shared, cb| {
                    assert!(!shared);
                    Ok((cb, Some(DismissKey::Primary), Some(registered())))
                })
                .unwrap();
            if available {
                custom.unwrap()();
                assert_eq!(dismissed.load(Ordering::SeqCst), 0);
            }
            press();
            assert_eq!(stopped.load(Ordering::SeqCst), 1);
            assert_eq!(dismissed.load(Ordering::SeqCst), 1);
            drop(stop);
            press();
            assert_eq!(stopped.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn foreign_owner_uses_only_an_available_fallback() {
        for alternate in [true, false] {
            let keys = Arc::new(Shortcuts::default());
            let stopped = Arc::new(AtomicUsize::new(0));
            let stop = count(&stopped);
            assert!(keys.panic_key(true, &stop, |_| None).is_none());
            let (press, binding) = keys
                .curtain(count(&stopped), |shared, press| {
                    let key =
                        DismissKey::choose(shared, |k| alternate && k == DismissKey::Alternate);
                    Ok((press, key, key.map(|_| registered())))
                })
                .unwrap();
            assert_eq!(binding.label(), alternate.then_some("Ctrl+Alt+Shift+Esc"));
            if alternate {
                press();
                assert_eq!(stopped.load(Ordering::SeqCst), 2);
            }
        }
    }
}
