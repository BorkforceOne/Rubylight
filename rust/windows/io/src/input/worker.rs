//! The control loop keeps the controllers and cursor queries. One input thread
//! owns this peer's desktop devices, held keys, delayed releases and retries.

use super::*;
use std::sync::{Arc, mpsc};

#[derive(Default)]
pub(super) struct DeliveryErrors {
    next: Option<Instant>,
    suppressed: u64,
}

impl DeliveryErrors {
    fn report(&mut self, now: Instant) -> bool {
        if self.next.is_some_and(|next| now < next) {
            self.suppressed += 1;
            return false;
        }
        self.summarize();
        self.next = Some(now + butterpollo_session::session::EVENT_PERIOD);
        true
    }

    fn summarize(&mut self) {
        let count = std::mem::take(&mut self.suppressed);
        if count > 0 {
            tracing::warn!(count, "additional desktop input failures");
        }
    }
}

impl Drop for DeliveryErrors {
    fn drop(&mut self) {
        self.summarize();
    }
}

#[derive(Default)]
struct Peaks(std::sync::Mutex<(Duration, Duration)>);

impl Peaks {
    fn record(&self, queued: Instant, started: Instant, injected: Instant) {
        let mut peaks = self.0.lock().unwrap();
        peaks.0 = peaks.0.max(started.saturating_duration_since(queued));
        peaks.1 = peaks.1.max(injected.saturating_duration_since(started));
    }

    fn take(&self) -> (Duration, Duration) {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

enum Work {
    Input(Vec<Event>, Option<Instant>, Instant),
    Update(Box<dyn FnOnce(&mut Injector) + Send>),
}

pub(super) struct Desktop {
    send: mpsc::SyncSender<Work>,
    peaks: Arc<Peaks>,
    pub(super) received: Option<Instant>,
    pub(super) queued: bool,
    pub(super) allowed: bool,
}

impl Desktop {
    fn start(
        open: impl FnOnce() -> Injector + Send + 'static,
        delivered: impl Fn(&[Event], Option<Instant>, Instant) + Send + 'static,
    ) -> Result<Self> {
        // Bound memory even for a wedged driver. A full queue applies backpressure
        // instead of dropping a key-up or letting a click overtake a move.
        let (send, receive) = mpsc::sync_channel(256);
        let peaks = Arc::new(Peaks::default());
        let measured = peaks.clone();
        std::thread::Builder::new()
            .name("desktop-input".into())
            .spawn(move || {
                // Commands arriving during device discovery wait in this same
                // FIFO. No temporary injector can replay or lose a press.
                let mut device = open();
                #[cfg(not(test))]
                let _priority = crate::os_helpers::InputPriority::enter();
                loop {
                    // A synthetic click or a repeated key cannot wait for the next packet.
                    let next = if let Some(due) = device.next_due() {
                        let wait = due.saturating_duration_since(Instant::now());
                        match receive.recv_timeout(wait) {
                            Ok(work) => work,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                if let Err(error) = device.due() {
                                    device.warn_delivery(error);
                                }
                                continue;
                            }
                        }
                    } else {
                        let Ok(work) = receive.recv() else { break };
                        work
                    };
                    match next {
                        Work::Update(update) => update(&mut device),
                        Work::Input(events, received, queued) => {
                            let started = Instant::now();
                            device.follow_keyboard_layout();
                            let errors = device.apply_all(&events);
                            let injected = Instant::now();
                            measured.record(queued, started, injected);
                            delivered(&events, received, injected);
                            for error in errors {
                                device.warn_delivery(error);
                            }
                        }
                    }
                    if let Err(error) = device.due() {
                        device.warn_delivery(error);
                    }
                }
                // Drop drains held keys, buttons and contacts on the same thread
                // and through the same routes that accepted their presses.
            })?;
        Ok(Self {
            send,
            peaks,
            received: None,
            queued: false,
            allowed: true,
        })
    }

    pub(super) fn update(&self, op: impl FnOnce(&mut Injector) + Send + 'static) {
        if self.send.send(Work::Update(Box::new(op))).is_err() {
            tracing::error!("desktop input thread stopped");
        }
    }
}

impl Injector {
    /// Only ENet shares its control thread across players. Other callers still
    /// receive an injection result synchronously.
    pub fn new_control(
        output: &str,
        profile: &str,
        config: &butterpollo_config::config::Config,
        warnings: Arc<butterpollo_session::session::Warnings>,
        delivered: impl Fn(&[Event], Option<Instant>, Instant) + Send + 'static,
    ) -> Result<Self> {
        let mut front = Self::prepare(output, profile, config, warnings.clone())?;
        let output = output.to_owned();
        let profile = gamepad_profile(profile);
        let policy = front.input.policy.clone();
        front.desktop = Some(Desktop::start(
            move || {
                let mut device = Self::with_policy(&output, profile, policy, warnings);
                device.start_virtual_devices();
                device
            },
            delivered,
        )?);
        Ok(front)
    }

    /// Longest enqueue-to-worker wait and longest injection in this window.
    pub fn take_desktop_peaks(&self) -> (Duration, Duration) {
        self.desktop
            .as_ref()
            .map(|worker| worker.peaks.take())
            .unwrap_or_default()
    }

    pub fn begin_input_pass(&mut self, received: Option<Instant>) {
        if let Some(worker) = &mut self.desktop {
            worker.received = received;
            worker.queued = false;
        }
    }

    pub fn queued_desktop_input(&self) -> bool {
        self.desktop.as_ref().is_some_and(|worker| worker.queued)
    }

    pub(super) fn warn_delivery(&mut self, error: anyhow::Error) {
        if !self.delivery_errors.report(Instant::now()) {
            return;
        }
        // Warnings::event logs the first failure itself.
        self.input.warnings.event(
            "input_injection",
            format!(
                "Input injection failed ({error:#}). Unlock the desktop or check input permissions."
            ),
            butterpollo_session::session::EVENT_PERIOD,
        );
    }

    pub(super) fn dispatch_pass(&mut self, events: &[Event]) -> Vec<anyhow::Error> {
        let Some(worker) = &mut self.desktop else {
            return Dispatch(self).apply_all(events);
        };
        if events.is_empty() {
            return Vec::new();
        }
        if events.iter().all(input_dispatch::is_gamepad_event) {
            return Dispatch(self).apply_all(events);
        }
        let (pads, desktop): (Vec<_>, Vec<_>) = events
            .iter()
            .cloned()
            .partition(input_dispatch::is_gamepad_event);
        let result = worker
            .send
            .send(Work::Input(desktop, worker.received.take(), Instant::now()));
        worker.queued = result.is_ok();
        let mut errors = if pads.is_empty() {
            Vec::new()
        } else {
            Dispatch(self).apply_all(&pads)
        };
        if result.is_err() {
            errors.push(anyhow::anyhow!("desktop input thread stopped"));
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static REPORTS: RefCell<Option<mpsc::Sender<(u32,i32)>>> = const {RefCell::new(None)};
    }

    fn record(inputs: &[INPUT]) -> usize {
        for input in inputs {
            // SAFETY: the INPUT tag identifies the initialized member.
            let record = unsafe {
                if input.r#type == INPUT_KEYBOARD {
                    (input.Anonymous.ki.dwFlags.0 & KEYEVENTF_KEYUP.0, -1)
                } else {
                    let mouse = input.Anonymous.mi;
                    (mouse.dwFlags.0, mouse.dx)
                }
            };
            REPORTS.with_borrow(|sender| sender.as_ref().unwrap().send(record).unwrap());
        }
        inputs.len()
    }

    fn recording(tx: mpsc::Sender<(u32, i32)>) -> Result<Injector> {
        REPORTS.set(Some(tx));
        let mut device = Injector::new("", "vhf")?;
        device.inject = record;
        Ok(device)
    }

    const CTRL: Event = Event::Keyboard {
        key: 0xa2,
        down: true,
        flags: 0,
        modifiers: 0,
    };
    const CLICK: Event = Event::MouseButton {
        button: 1,
        down: true,
    };

    #[test]
    fn queue_delay_and_actual_injection_have_separate_maxima() {
        let peaks = Peaks::default();
        let start = Instant::now();
        let ms = Duration::from_millis;
        peaks.record(start, start + ms(9), start + ms(10));
        peaks.record(start, start + ms(1), start + ms(6));
        assert_eq!(peaks.take(), (ms(9), ms(5)));
        assert_eq!(peaks.take(), Default::default());
    }

    #[test]
    fn refused_moves_log_once_then_count_repetitions() {
        let mut errors = DeliveryErrors::default();
        let now = Instant::now();
        assert!(errors.report(now));
        for n in 1..1000 {
            assert!(!errors.report(now + Duration::from_millis(n)));
        }
        assert_eq!(errors.suppressed, 999);
        assert!(errors.report(now + butterpollo_session::session::EVENT_PERIOD));
        assert_eq!(errors.suppressed, 0);
    }

    #[test]
    fn stalled_desktop_keeps_chords_in_order_and_releases_on_disconnect() -> Result<()> {
        let (entered, busy) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let (done, timing) = mpsc::channel();
        let mut peer = Injector::new("", "vhf")?;
        let worker = Desktop::start(
            move || recording(tx).unwrap(),
            move |_, received, injected| {
                if let Some(at) = received {
                    done.send((at, injected)).unwrap();
                }
            },
        )?;
        worker.update(move |_| {
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(3)).unwrap();
        });
        peer.desktop = Some(worker);
        busy.recv_timeout(Duration::from_secs(3))?;
        let before = Instant::now();
        peer.begin_input_pass(Some(before));
        peer.apply(&CTRL)?;
        peer.apply(&Event::Relative { x: 1, y: 0 })?;
        peer.apply(&CLICK)?;
        peer.apply(&Event::Relative { x: 2, y: 0 })?;
        peer.apply(&Event::Scroll {
            amount: 120,
            horizontal: false,
        })?;
        // A controller update bypasses the held queue and the desktop mutex.
        peer.apply(&Event::Haptics(false))?;
        drop(peer);
        assert!(rx.try_recv().is_err());
        let release = Instant::now();
        go.send(())?;
        let (at, injected) = timing.recv_timeout(Duration::from_secs(3))?;
        assert_eq!(before, at);
        assert!(injected >= release);
        let reports: Vec<_> = rx.into_iter().collect();
        assert_eq!(
            reports,
            vec![
                (0, -1),
                (MOUSEEVENTF_MOVE.0, 1),
                (MOUSEEVENTF_LEFTDOWN.0, 0),
                (MOUSEEVENTF_MOVE.0, 2),
                (MOUSEEVENTF_WHEEL.0, 0),
                (KEYEVENTF_KEYUP.0, -1),
                (MOUSEEVENTF_LEFTUP.0, 0)
            ]
        );
        Ok(())
    }

    #[test]
    fn connecting_while_devices_open_queues_each_edge_once() -> Result<()> {
        let (go, wait) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let mut peer = Injector::new("", "vhf")?;
        peer.desktop = Some(Desktop::start(
            move || {
                wait.recv_timeout(Duration::from_secs(3)).unwrap();
                recording(tx).unwrap()
            },
            |_, _, _| {},
        )?);
        peer.apply(&CTRL)?;
        peer.apply(&CLICK)?;
        assert!(rx.try_recv().is_err());
        go.send(())?;
        assert_eq!(rx.recv_timeout(Duration::from_secs(3))?, (0, -1));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3))?,
            (MOUSEEVENTF_LEFTDOWN.0, 0)
        );
        peer.apply(&Event::Keyboard {
            key: 0xa2,
            down: false,
            flags: 0,
            modifiers: 0,
        })?;
        peer.apply(&Event::MouseButton {
            button: 1,
            down: false,
        })?;
        drop(peer);
        assert_eq!(
            rx.into_iter().collect::<Vec<_>>(),
            vec![(KEYEVENTF_KEYUP.0, -1), (MOUSEEVENTF_LEFTUP.0, 0)]
        );
        Ok(())
    }
}
