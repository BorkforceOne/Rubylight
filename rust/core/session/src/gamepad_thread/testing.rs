//! A gated, device-free driver shared by the queue and native I/O tests.
pub use super::state::Polling;
use super::*;

pub fn spawn_polled<D: Driver, P: Pads<D::Source> + 'static>(
    open: impl FnMut() -> Result<P> + Send + 'static,
    warnings: Arc<Warnings>,
    poll: Polling,
) -> std::io::Result<GamepadThread<D>> {
    GamepadThread::spawn_polled(open, warnings, poll)
}

/// The driver calls a stand-in has nothing to do for.
#[doc(hidden)]
#[macro_export]
macro_rules! idle_gamepad {
    (@refresh) => {
        fn refresh(&mut self) -> Result<()> {
            Ok(())
        }
    };
    (@feedback) => {
        fn feedback(&mut self) -> Vec<(u16, u16, Vec<u8>)> {
            Vec::new()
        }
    };
    (@motion_supported) => {
        fn motion_supported(&self, _id: u16) -> bool {
            false
        }
    };
    (@release_all) => {
        fn release_all(&mut self) -> Result<()> {
            Ok(())
        }
    };
    ($($call:ident)+) => { $( $crate::idle_gamepad!(@$call); )+ };
}

/// A controller connecting with no buttons named.
pub const fn arrival(id: u8, kind: u8, capabilities: u16) -> Event {
    Event::Arrival {
        id,
        kind,
        capabilities,
        buttons: 0,
    }
}
pub fn state(id: u16, active: u16, buttons: u32, stick: i16) -> Event {
    Event::Controller {
        id,
        active,
        buttons,
        left_trigger: 0,
        right_trigger: 0,
        sticks: [stick, 0, 0, 0],
    }
}
/// Holds every driver call until the test opens it.
#[derive(Default)]
pub struct Gate {
    open: Mutex<bool>,
    opened: Condvar,
    pub(super) blocked: AtomicBool,
    /// Calls that reached the driver.
    pub entered: std::sync::atomic::AtomicUsize,
}
impl Gate {
    pub(super) fn pass(&self) {
        self.entered.fetch_add(1, Ordering::SeqCst);
        let mut open = self.open.lock().unwrap();
        while !*open {
            self.blocked.store(true, Ordering::SeqCst);
            open = self.opened.wait(open).unwrap();
        }
        self.blocked.store(false, Ordering::SeqCst);
    }
    pub fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }
    #[cfg(test)]
    pub(super) fn close(&self) {
        *self.open.lock().unwrap() = false;
    }
    #[track_caller]
    pub fn wait_until(&self, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "the gamepad thread stopped");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    pub fn wait_entered(&self, calls: usize) {
        self.wait_until(|| self.entered.load(Ordering::SeqCst) >= calls);
    }
}

/// A driver whose calls wait at a gate, recording what reached it.
pub(crate) struct Fake {
    pub(super) gate: Arc<Gate>,
    pub(super) log: Arc<Mutex<Vec<String>>>,
    pub(super) plugged: bool,
    pub(super) feedback: Vec<(u16, u16, Vec<u8>)>,
}
impl<S> Pads<S> for Fake {
    fn apply(&mut self, event: &Event) -> Result<()> {
        self.gate.pass();
        self.plugged = true;
        self.log.lock().unwrap().push(format!("{event:?}"));
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        Ok(())
    }
    fn feedback(&mut self) -> Vec<(u16, u16, Vec<u8>)> {
        self.gate.pass();
        std::mem::take(&mut self.feedback)
    }
    fn audio(&mut self, id: u16, kind: u16, payload: &[u8]) {
        self.log
            .lock()
            .unwrap()
            .push(format!("audio {id} {kind:#06x} {payload:?}"));
    }
    fn motion_supported(&self, _: u16) -> bool {
        true
    }
    fn plugged(&self) -> bool {
        self.plugged
    }
    fn release_all(&mut self) -> Result<()> {
        self.gate.pass();
        self.log.lock().unwrap().push("released".into());
        Ok(())
    }
}
impl Drop for Fake {
    fn drop(&mut self) {
        self.log.lock().unwrap().push("unplugged".into());
    }
}
/// Pads whose driver calls wait at the gate, which starts closed.
pub fn fake<D: Driver>() -> (GamepadThread<D>, Arc<Gate>, Arc<Mutex<Vec<String>>>) {
    let gate = Arc::new(Gate::default());
    let log = Arc::new(Mutex::new(Vec::new()));
    let pads = GamepadThread::spawn_reported(
        {
            let (gate, log) = (gate.clone(), log.clone());
            move || {
                Ok(Fake {
                    gate: gate.clone(),
                    log: log.clone(),
                    plugged: false,
                    feedback: vec![(0, 1, vec![1, 2, 3, 4, 0, 0, 0, 0])],
                })
            }
        },
        Default::default(),
    )
    .unwrap();
    (pads, gate, log)
}
