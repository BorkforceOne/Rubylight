//! Limited-thread service dispatcher. Every route is minted once after a
//! real child observation and retired permanently on an uncertain sample.
use super::super::service::{self, Answer, Envelope, Operation};
use super::*;
use crate::workstation::{
    clipboard::bridge::Bridge,
    controllers::ControllerWatch,
    identity::{ChildDisplayPin, ResizeDesktopObservation},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::CoCreateGuid,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

pub(super) struct Routes {
    pub display: ChildDisplayPin,
    devices: ControllerWatch,
    clipboard: Bridge,
    leases: [u64; 5],
    sample: u64,
    frames: u64,
}

fn lease() -> Result<u64> {
    // SAFETY: CoCreateGuid returns a new process-independent lease identifier.
    let id = unsafe { CoCreateGuid()? };
    let n = u64::from_le_bytes(id.data4);
    ensure!(n != 0);
    Ok(n)
}

struct CheckWindow(HWND);
impl Drop for CheckWindow {
    fn drop(&mut self) {
        // SAFETY: only this thread owns the temporary window.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
fn measure(worker: &PrivateWorker, factory: &mut impl WindowFactory) -> Result<()> {
    worker.recheck()?;
    worker.identity.require_supervised_child()?;
    // SAFETY: this is a fresh, worker-owned window in the verified child.
    // Send no global input. Check the recipient queue and discard all pixels.
    let verify = unsafe {
        let own = CheckWindow(CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("Rubylight Work"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            320,
            192,
            None,
            None,
            None,
            None,
        )?);
        let other = CheckWindow(CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Work"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?);
        for (msg, wp, lp) in [
            (WM_KEYDOWN, 0x87, 1),
            (WM_KEYUP, 0x87, 0xc0000001),
            (WM_MOUSEMOVE, 0, 0x40004),
            (WM_LBUTTONDOWN, 1, 0x40004),
            (WM_LBUTTONUP, 0, 0x40004),
            (WM_MOUSEWHEEL, 120 << 16, 0x40004),
            (WM_MOUSEHWHEEL, 0xff88 << 16, 0x40004),
        ] {
            PostMessageW(Some(own.0), msg, WPARAM(wp), LPARAM(lp))?;
            let mut observed = MSG::default();
            ensure!(
                PeekMessageW(&mut observed, Some(own.0), msg, msg, PM_REMOVE).as_bool()
                    && observed.hwnd == own.0
                    && observed.message == msg
                    && observed.wParam.0 == wp
                    && observed.lParam.0 == lp
                    && !PeekMessageW(&mut observed, Some(other.0), msg, msg, PM_REMOVE).as_bool()
            );
        }
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(own.0);
        own
    };
    worker.recheck()?;
    factory.prove_capture(&worker.identity, verify.0.0 as usize, (320, 192))?;
    worker.recheck()
}

impl Routes {
    fn acquire(worker: &PrivateWorker, factory: &mut impl WindowFactory) -> Result<Self> {
        let devices = ControllerWatch::acquire()
            .map_err(|_| anyhow::anyhow!("controller routes uncertain"))?;
        let display = ChildDisplayPin::desktop(&worker.identity)?;
        let clipboard = Bridge::new(&worker.identity)?;
        measure(worker, factory)?;
        let mut routes = Self {
            display,
            devices,
            clipboard,
            leases: [lease()?, lease()?, lease()?, lease()?, lease()?],
            sample: 0,
            frames: 0,
        };
        routes.check(worker)?;
        Ok(routes)
    }
    fn check(&mut self, w: &PrivateWorker) -> Result<()> {
        w.recheck()?;
        self.devices
            .recheck()
            .map_err(|_| anyhow::anyhow!("device boundary lost"))?;
        self.display.check_desktop(&w.identity)?;
        self.clipboard.revision()?;
        w.recheck()
    }
}

pub(super) struct Server {
    pipe: WorkstationMedia,
    fence: WorkstationMedia,
    sequence: u64,
    routes: Option<Routes>,
}
impl Server {
    pub fn new(ids: (String, String), host: u32) -> Result<Self> {
        Ok(Self {
            pipe: WorkstationMedia::client(&ids.0, host)?,
            fence: WorkstationMedia::client(&ids.1, host)?,
            sequence: 0,
            routes: None,
        })
    }
    pub fn pump<F: WindowFactory>(
        &mut self,
        worker: &PrivateWorker,
        generation: u64,
        video: &mut WindowsVideo<F>,
    ) -> Result<bool> {
        if self.fence.try_receive()?.is_some() {
            video.fence()?;
            while self.fence.try_receive()?.is_some() {}
        }
        if let Some(routes) = &self.routes {
            ensure!(routes.devices.unchanged() && worker.unchanged());
        }
        video.factory.check_input()?;
        let Some(bytes) = self.pipe.try_receive()? else {
            return Ok(false);
        };
        let mut request: Envelope<Operation> = serde_json::from_slice(&bytes)?;
        let sequence = request.sequence;
        ensure!(request.generation == generation && self.sequence.checked_add(1) == Some(sequence));
        self.sequence = sequence;
        if let Operation::Write(_, data) = &mut request.body {
            data.receive(&self.pipe, Instant::now() + Duration::from_secs(10))?;
        }
        let send = |body| {
            service::write(
                &self.pipe,
                &Envelope {
                    generation,
                    sequence,
                    body: &body,
                },
            )?;
            if let Answer::Data(data) = body {
                data.send(&self.pipe, Instant::now() + Duration::from_secs(10))?;
            }
            Ok::<_, anyhow::Error>(())
        };
        let cancelled = std::cell::Cell::new(false);
        let allowed = || -> bool {
            let confirm = || -> Result<bool> {
                send(Answer::Authorize)?;
                let response: Envelope<bool> =
                    service::read(&self.pipe, Instant::now() + Duration::from_secs(3))?;
                ensure!(response.generation == generation && response.sequence == sequence);
                if self.fence.try_receive()?.is_some() {
                    cancelled.set(true);
                }
                Ok(response.body && !cancelled.get())
            };
            confirm().unwrap_or(false)
        };
        if let Operation::Release { input, media } = request.body {
            video.release(input, media)?;
            send(Answer::Done)?;
            return Ok(true);
        }
        if self.routes.is_none() {
            ensure!(matches!(request.body, Operation::Observe));
            self.routes = Some(Routes::acquire(worker, &mut video.factory)?);
        }
        let routes = self.routes.as_mut().context("missing Work routes")?;
        // Observe brackets the entire device sample in Routes::check.
        // Use those same checks on its request and reply boundaries. The
        // other operations may dispatch work outside that sample.
        let observing = matches!(request.body, Operation::Observe);
        if !observing {
            worker.recheck()?;
        }
        let result = match request.body {
            Operation::Observe => {
                routes.check(worker)?;
                routes.sample = routes.sample.checked_add(1).context("sample exhausted")?;
                Answer::Sample {
                    leases: routes.leases,
                    n: routes.sample,
                }
            }
            Operation::Inventory => {
                routes.check(worker)?;
                Answer::Inventory {
                    displays: routes.display.topology().encode(),
                    processes: video.factory.inventory(&worker.identity)?,
                }
            }
            Operation::Resize { previous, desired } => {
                routes.check(worker)?;
                ensure!(routes.display.topology().encode() == previous);
                let [current_display] = routes.display.topology().displays() else {
                    anyhow::bail!(
                        "child display topology lost single-display isolation before resize"
                    );
                };
                let expected_slot = current_display.id;
                video.release(true, true)?;
                if !allowed() {
                    Answer::Denied
                } else {
                    match wait_for_resize(
                        expected_slot,
                        &desired,
                        RESIZE_TIMEOUT,
                        RESIZE_POLL,
                        || {
                            worker.recheck()?;
                            ensure!(routes.devices.unchanged());
                            Ok(())
                        },
                        || match ChildDisplayPin::observe_desktop_for_resize(
                            &worker.identity,
                            expected_slot,
                        ) {
                            Ok(ResizeDesktopObservation::Pinned(fresh)) => {
                                let displays = fresh.topology().displays();
                                let display_count = displays.len();
                                let display_slot = displays.first().map(|display| display.id);
                                let geometry = fresh.topology().encode();
                                ResizeObservation::Geometry {
                                    pin: *fresh,
                                    display_count,
                                    display_slot,
                                    geometry,
                                }
                            }
                            Ok(ResizeDesktopObservation::TransientGeometryChange) => {
                                ResizeObservation::TransientGeometryChange
                            }
                            Err(error) => ResizeObservation::Fatal(error),
                        },
                        std::thread::sleep,
                    )? {
                        ResizeWait::Matched(fresh) => {
                            routes.display = fresh;
                            routes.check(worker)?;
                            Answer::Done
                        }
                        ResizeWait::TimedOut => {
                            // Re-pin the live verified single child display on the
                            // original slot and return Denied cleanly without crashing.
                            let live = ChildDisplayPin::desktop(&worker.identity)?;
                            ensure!(
                                live.topology().displays().len() == 1
                                    && live.topology().displays()[0].id == expected_slot,
                                "child display topology lost original single-display slot after resize timeout"
                            );
                            routes.display = live;
                            routes.check(worker)?;
                            Answer::Denied
                        }
                    }
                }
            }
            Operation::Restart {
                generation: requested,
            } => {
                ensure!(requested == generation);
                routes.check(worker)?;
                video.release(true, true)?;
                let answer = video
                    .factory
                    .dispatch(
                        &worker.identity,
                        Operation::Restart { generation },
                        &allowed,
                    )
                    .unwrap_or(Answer::Denied);
                routes.check(worker)?;
                answer
            }
            Operation::Desktop {
                generation: requested,
                ..
            }
            | Operation::Terminal {
                generation: requested,
                ..
            } if requested != generation => Answer::Denied,
            op @ (Operation::First | Operation::Desktop { .. }) => {
                routes.check(worker)?;
                if matches!(op, Operation::First) {
                    video
                        .factory
                        .first(&worker.identity, generation, &allowed)?;
                } else if !matches!(
                    video.factory.dispatch(&worker.identity, op, &allowed),
                    Ok(Answer::Done)
                ) {
                    routes.check(worker)?;
                    send(Answer::Denied)?;
                    return Ok(true);
                }
                routes.check(worker)?;
                routes.frames = routes
                    .frames
                    .checked_add(1)
                    .context("frame counter exhausted")?;
                Answer::Frame(routes.frames)
            }
            Operation::ClearClipboard => routes
                .clipboard
                .clear_owned()
                .map(|()| Answer::Done)
                .unwrap_or(Answer::Denied),
            op @ Operation::ReleaseBrowser(_) => {
                // Always release held browser input even if another child app
                // transiently holds the clipboard open.
                let cleared = routes.clipboard.clear_owned();
                let released = video
                    .factory
                    .dispatch(&worker.identity, op, &allowed)
                    .unwrap_or(Answer::Denied);
                if cleared.is_err() {
                    Answer::Denied
                } else {
                    released
                }
            }
            Operation::Clipboard => {
                let (n, text) = routes.clipboard.revision()?;
                Answer::Revision(n, text)
            }
            Operation::Read(n, kind) => routes
                .clipboard
                .copy(n, kind, &worker.clipboard, allowed)
                .map(Answer::Data)
                .unwrap_or(Answer::Denied),
            Operation::Write(n, data) => routes
                .clipboard
                .paste(n, data, &worker.clipboard, allowed)
                .map(|n| Answer::Revision(n, None))
                .unwrap_or(Answer::Denied),
            Operation::Playback(_) if !worker.playback => Answer::Denied,
            op => video
                .factory
                .dispatch(&worker.identity, op, &allowed)
                .unwrap_or(Answer::Denied),
        };
        if !observing {
            worker.recheck()?;
        }
        ensure!(routes.devices.unchanged());
        if cancelled.get() {
            video.fence()?;
        }
        send(result)?;
        Ok(true)
    }
}

impl<F: WindowFactory> WindowsVideo<F> {
    fn fence(&mut self) -> Result<()> {
        for feed in &mut self.feeds {
            feed.fence()
                .map_err(|_| anyhow::anyhow!("child input release uncertain"))?;
        }
        self.factory.release(true)
    }

    fn release(&mut self, input: bool, media: bool) -> Result<()> {
        if input || media {
            for feed in &mut self.feeds {
                feed.release_input()
                    .map_err(|_| anyhow::anyhow!("child input release uncertain"))?;
            }
            self.factory.release(media)?;
        }
        if media {
            self.feeds.clear();
        }
        Ok(())
    }
}

const RESIZE_TIMEOUT: Duration = Duration::from_secs(5);
const RESIZE_POLL: Duration = Duration::from_millis(25);

#[derive(Debug, PartialEq, Eq)]
enum ResizeWait<P> {
    Matched(P),
    TimedOut,
}

enum ResizeObservation<P> {
    Geometry {
        pin: P,
        display_count: usize,
        display_slot: Option<u64>,
        geometry: Vec<u8>,
    },
    TransientGeometryChange,
    Fatal(anyhow::Error),
}

fn wait_for_resize<P>(
    expected_slot: u64,
    desired: &[u8],
    timeout: Duration,
    poll: Duration,
    mut check_worker: impl FnMut() -> Result<()>,
    mut observe: impl FnMut() -> ResizeObservation<P>,
    mut sleep: impl FnMut(Duration),
) -> Result<ResizeWait<P>> {
    let until = Instant::now() + timeout;
    loop {
        check_worker()?;
        match observe() {
            ResizeObservation::Geometry {
                pin,
                display_count,
                display_slot,
                geometry,
            } => {
                ensure!(
                    display_count == 1 && display_slot == Some(expected_slot),
                    "child display topology lost original single-display slot during resize"
                );
                if geometry == desired {
                    return Ok(ResizeWait::Matched(pin));
                }
            }
            ResizeObservation::TransientGeometryChange => {
                // Re-verify worker and device isolation before retrying a
                // classified single-display mode transition.
                check_worker()?;
            }
            ResizeObservation::Fatal(error) => return Err(error),
        }
        if Instant::now() >= until {
            return Ok(ResizeWait::TimedOut);
        }
        sleep(poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn resize_wait_tolerates_non_atomic_intermediate_transitions_and_classified_transient_changes()
    -> Result<()> {
        let slot = 42u64;
        let desired = b"900x1600@150:90".to_vec();
        let mut samples: VecDeque<ResizeObservation<&'static str>> = VecDeque::from([
            ResizeObservation::Geometry {
                pin: "previous",
                display_count: 1,
                display_slot: Some(slot),
                geometry: b"1280x720@100:0".to_vec(),
            },
            ResizeObservation::TransientGeometryChange,
            ResizeObservation::Geometry {
                pin: "intermediate_size",
                display_count: 1,
                display_slot: Some(slot),
                geometry: b"900x1600@100:90".to_vec(),
            },
            ResizeObservation::Geometry {
                pin: "intermediate_scale",
                display_count: 1,
                display_slot: Some(slot),
                geometry: b"900x1600@125:90".to_vec(),
            },
            ResizeObservation::Geometry {
                pin: "desired",
                display_count: 1,
                display_slot: Some(slot),
                geometry: desired.clone(),
            },
        ]);
        let mut checks = 0usize;
        let mut sleeps = 0usize;
        let outcome = wait_for_resize(
            slot,
            &desired,
            Duration::from_secs(5),
            Duration::from_millis(25),
            || {
                checks += 1;
                Ok(())
            },
            || samples.pop_front().unwrap(),
            |_| sleeps += 1,
        )?;
        assert_eq!(outcome, ResizeWait::Matched("desired"));
        // 5 loop-entry checks + 1 post-transient recheck = 6 worker checks.
        assert_eq!(checks, 6);
        assert_eq!(sleeps, 4);
        Ok(())
    }

    #[test]
    fn resize_wait_returns_timed_out_cleanly_without_crashing_worker() -> Result<()> {
        let slot = 42u64;
        let desired = b"900x1600@150:90".to_vec();
        let outcome = wait_for_resize(
            slot,
            &desired,
            Duration::ZERO,
            Duration::from_millis(1),
            || Ok(()),
            || ResizeObservation::Geometry {
                pin: "stuck",
                display_count: 1,
                display_slot: Some(slot),
                geometry: b"1600x900@125:0".to_vec(),
            },
            |_| {},
        )?;
        assert_eq!(outcome, ResizeWait::TimedOut);
        Ok(())
    }

    #[test]
    fn resize_wait_fails_immediately_on_fatal_identity_topology_or_worker_errors() {
        let slot = 42u64;
        let desired = b"1600x900@125:0".to_vec();

        // 1. Classified Fatal identity/desktop error propagates immediately on tick 1 without retry.
        let mut ticks = 0usize;
        let mut sleeps = 0usize;
        let err = wait_for_resize::<&str>(
            slot,
            &desired,
            Duration::from_secs(5),
            Duration::from_millis(25),
            || Ok(()),
            || {
                ticks += 1;
                ResizeObservation::Fatal(anyhow::anyhow!("workstation worker desktop changed"))
            },
            |_| sleeps += 1,
        )
        .unwrap_err();
        assert!(err.to_string().contains("desktop changed"));
        assert_eq!(ticks, 1);
        assert_eq!(sleeps, 0);

        // 2. Multi-display topology loss fails immediately on tick 1 without retry.
        let mut ticks = 0usize;
        let mut sleeps = 0usize;
        assert!(
            wait_for_resize(
                slot,
                &desired,
                Duration::from_secs(5),
                Duration::from_millis(25),
                || Ok(()),
                || {
                    ticks += 1;
                    ResizeObservation::Geometry {
                        pin: "multi",
                        display_count: 2,
                        display_slot: Some(slot),
                        geometry: desired.clone(),
                    }
                },
                |_| sleeps += 1,
            )
            .is_err()
        );
        assert_eq!(ticks, 1);
        assert_eq!(sleeps, 0);

        // 3. Zero-display topology loss fails immediately on tick 1 without retry.
        let mut ticks = 0usize;
        let mut sleeps = 0usize;
        assert!(
            wait_for_resize(
                slot,
                &desired,
                Duration::from_secs(5),
                Duration::from_millis(25),
                || Ok(()),
                || {
                    ticks += 1;
                    ResizeObservation::Geometry {
                        pin: "empty",
                        display_count: 0,
                        display_slot: None,
                        geometry: Vec::new(),
                    }
                },
                |_| sleeps += 1,
            )
            .is_err()
        );
        assert_eq!(ticks, 1);
        assert_eq!(sleeps, 0);

        // 4. Single-display slot change fails immediately on tick 1 without retry.
        let mut ticks = 0usize;
        let mut sleeps = 0usize;
        assert!(
            wait_for_resize(
                slot,
                &desired,
                Duration::from_secs(5),
                Duration::from_millis(25),
                || Ok(()),
                || {
                    ticks += 1;
                    ResizeObservation::Geometry {
                        pin: "wrong-slot",
                        display_count: 1,
                        display_slot: Some(slot + 1),
                        geometry: b"1280x720@100:0".to_vec(),
                    }
                },
                |_| sleeps += 1,
            )
            .is_err()
        );
        assert_eq!(ticks, 1);
        assert_eq!(sleeps, 0);

        // 5. Worker isolation failure fails immediately on tick 1 without observing or sleeping.
        let mut observed = 0usize;
        let mut sleeps = 0usize;
        assert!(
            wait_for_resize(
                slot,
                &desired,
                Duration::from_secs(5),
                Duration::from_millis(25),
                || anyhow::bail!("worker isolation lost"),
                || {
                    observed += 1;
                    ResizeObservation::Geometry {
                        pin: "ok",
                        display_count: 1,
                        display_slot: Some(slot),
                        geometry: desired.clone(),
                    }
                },
                |_| sleeps += 1,
            )
            .is_err()
        );
        assert_eq!(observed, 0);
        assert_eq!(sleeps, 0);
    }
}
