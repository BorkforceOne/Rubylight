//! Limited-thread service dispatcher. Every route is minted once after a
//! real child observation and retired permanently on an uncertain sample.
use super::super::service::{self, Answer, Envelope, Operation};
use super::*;
use crate::workstation::{
    clipboard::bridge::Bridge, controllers::ControllerWatch, identity::ChildDisplayPin,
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
                video.release(true, true)?;
                if !allowed() {
                    Answer::Denied
                } else {
                    let until = Instant::now() + Duration::from_secs(3);
                    loop {
                        ensure!(Instant::now() < until);
                        let fresh = ChildDisplayPin::desktop(&worker.identity)?;
                        let geometry = fresh.topology().encode();
                        if geometry == desired {
                            routes.display = fresh;
                            routes.check(worker)?;
                            break Answer::Done;
                        }
                        ensure!(geometry == previous);
                        std::thread::sleep(Duration::from_millis(25));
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
