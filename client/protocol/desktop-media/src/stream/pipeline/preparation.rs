//! D3D12 device preparation. A driver call cannot be interrupted. If a stream stops
//! waiting for one, leave the worker its owned adapter and refuse more preparations
//! until it returns. Concurrent live streams can still prepare their own devices.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::Duration;

pub(super) struct Preparations {
    abandoned: AtomicUsize,
}

impl Preparations {
    pub(super) const fn new() -> Self {
        Self {
            abandoned: AtomicUsize::new(0),
        }
    }

    /// A thread that cannot start leaves the usual synchronous open available.
    pub(super) fn start<A: Send + 'static, D, T: Send + 'static>(
        &'static self,
        adapter: impl FnOnce() -> Option<A>,
        create: impl FnOnce(A) -> Result<D, String> + Send + 'static,
        prepare: impl FnOnce(D) -> T + Send + 'static,
    ) -> Option<Preparation<T>> {
        if self.abandoned.load(Ordering::Acquire) != 0 {
            return Some(Preparation::Blocked);
        }
        let adapter = adapter()?;
        let (send, reply) = sync_channel(1);
        let work = Arc::new(Work {
            owner: self,
            cancelled: AtomicBool::new(false),
        });
        let worker = work.clone();
        std::thread::Builder::new()
            .name("nightjar-d3d12".into())
            .spawn(move || {
                if worker.cancelled.load(Ordering::Acquire) {
                    return;
                }
                let device = create(adapter);
                // Do not allocate queues and upload buffers for a stream that left.
                if !worker.cancelled.load(Ordering::Acquire) {
                    let _ = send.send(device.map(prepare));
                }
            })
            .ok()?;
        Some(Preparation::Running {
            reply,
            work: Some(work),
        })
    }
}

/// The last owner releases a cancelled job only after the driver call and any
/// disposal of a late result. Completion and cancellation can race in either order.
pub(super) struct Work {
    owner: &'static Preparations,
    cancelled: AtomicBool,
}

impl Drop for Work {
    fn drop(&mut self) {
        if *self.cancelled.get_mut() {
            self.owner.abandoned.fetch_sub(1, Ordering::Release);
        }
    }
}

pub(super) enum Preparation<T> {
    Blocked,
    Running {
        reply: Receiver<Result<T, String>>,
        work: Option<Arc<Work>>,
    },
}

impl<T> Drop for Preparation<T> {
    fn drop(&mut self) {
        if let Self::Running {
            work: Some(work), ..
        } = self
            && Arc::strong_count(work) > 1
        {
            work.owner.abandoned.fetch_add(1, Ordering::AcqRel);
            work.cancelled.store(true, Ordering::Release);
        }
    }
}

impl<T> Preparation<T> {
    /// An ordinary completed failure can retry on the decode thread. Never issue a
    /// second device creation while a previous call may still be stuck in the driver.
    pub(super) fn finish(
        mut self,
        wait: Duration,
        lost: impl FnOnce(&T) -> bool,
        retry: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let Self::Running { reply, work } = &mut self else {
            return Err("native D3D12VA: an earlier device preparation is still running".into());
        };
        let result = reply.recv_timeout(wait);
        if matches!(result, Err(RecvTimeoutError::Timeout)) {
            return Err("native D3D12VA: device preparation timed out".into());
        }
        *work = None;
        let reason = match result {
            Ok(Ok(ready)) if lost(&ready) => "the graphics driver was reset since".to_owned(),
            Ok(Ok(ready)) => return Ok(ready),
            Ok(Err(message)) => message,
            Err(_) => "device worker panicked".to_owned(),
        };
        eprintln!("nightjar: D3D12 preparation failed ({reason}), retrying on the decode thread");
        retry()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Instant;

    const LIMIT: Duration = Duration::from_secs(5);

    #[test]
    fn use_the_prepared_device_or_retry_a_completed_failure() {
        static JOBS: Preparations = Preparations::new();
        let start = |result: Result<u32, String>| {
            JOBS.start(|| Some(result), std::convert::identity, |device| device + 1)
                .unwrap()
        };
        assert_eq!(
            start(Ok(7)).finish(LIMIT, |_| false, || panic!("second open")),
            Ok(8)
        );
        assert_eq!(start(Ok(7)).finish(LIMIT, |_| true, || Ok(42)), Ok(42));
        assert_eq!(
            start(Err("open".into())).finish(LIMIT, |_| false, || Ok(42)),
            Ok(42)
        );
        let panicked = JOBS
            .start(
                || Some(()),
                |_| -> Result<(), String> { panic!("driver") },
                |_| (),
            )
            .unwrap();
        assert_eq!(panicked.finish(LIMIT, |_| false, || Ok(())), Ok(()));
    }

    #[derive(Debug)]
    struct Device(Sender<()>);

    impl Drop for Device {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    #[test]
    fn leaving_during_creation_skips_preallocation_and_releases_the_device() {
        static JOBS: Preparations = Preparations::new();
        let (entered, started) = channel();
        let (resume, wait) = channel();
        let (released, dropped) = channel();
        let (allocated, observed) = channel();
        let pending = JOBS
            .start(
                || Some(Device(released)),
                move |device| {
                    entered.send(()).unwrap();
                    wait.recv_timeout(LIMIT).unwrap();
                    Ok(device)
                },
                move |_| allocated.send(()).unwrap(),
            )
            .unwrap();
        started.recv_timeout(LIMIT).unwrap();
        drop(pending);
        resume.send(()).unwrap();
        dropped.recv_timeout(LIMIT).unwrap();
        assert_eq!(
            observed.recv_timeout(LIMIT),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    fn stalled_uploads(
        jobs: &'static Preparations,
    ) -> (Preparation<Device>, Sender<()>, Receiver<()>) {
        let (entered, started) = channel();
        let (resume, wait) = channel();
        let (released, dropped) = channel();
        let pending = jobs
            .start(
                || Some(Device(released)),
                Ok,
                move |device| {
                    entered.send(()).unwrap();
                    wait.recv_timeout(LIMIT).unwrap();
                    device
                },
            )
            .unwrap();
        started.recv_timeout(LIMIT).unwrap();
        (pending, resume, dropped)
    }

    fn release(jobs: &Preparations, resume: Sender<()>, dropped: Receiver<()>, remaining: usize) {
        resume.send(()).unwrap();
        dropped.recv_timeout(LIMIT).unwrap();
        // Device destruction precedes the worker releasing its guard.
        let deadline = Instant::now() + LIMIT;
        while jobs.abandoned.load(Ordering::Acquire) != remaining {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
    }

    #[test]
    fn timeout_refuses_retry_and_repeated_starts_until_the_late_result_is_disposed() {
        static JOBS: Preparations = Preparations::new();
        let (pending, resume, dropped) = stalled_uploads(&JOBS);
        assert!(
            pending
                .finish(Duration::ZERO, |_| false, || panic!("synchronous retry"))
                .unwrap_err()
                .contains("timed out")
        );
        for _ in 0..3 {
            let next = JOBS
                .start(|| -> Option<()> { panic!("second open") }, Ok, |_| ())
                .unwrap();
            assert!(
                next.finish(Duration::ZERO, |_| false, || panic!("synchronous retry"))
                    .unwrap_err()
                    .contains("still running")
            );
        }
        release(&JOBS, resume, dropped, 0);
        let next = JOBS.start(|| Some(7), Ok, std::convert::identity).unwrap();
        assert_eq!(
            next.finish(LIMIT, |_| false, || panic!("second open")),
            Ok(7)
        );
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_blocked_reconnect_decodes_the_first_idr_without_requesting_another() {
        use super::super::{Decoder, Hardware, Notice, Shared, lock, loss_clips};
        use nightjar_core::sdp::VIDEO_FORMAT_H265;
        use nightjar_core::session::{DecodeStatus, VideoDecoder, VideoSetup};

        static JOBS: Preparations = Preparations::new();
        let clip = crate::mp4::read(crate::latency_bench::HEVC_CLIP).unwrap();
        let setup = VideoSetup {
            format: VIDEO_FORMAT_H265,
            width: clip.width.into(),
            height: clip.height.into(),
            logical_width: clip.width.into(),
            logical_height: clip.height.into(),
            fps: 60,
            chroma_packing: 0,
            color_space: 1,
            color_range: 0,
        };
        let frame = loss_clips::stream_frames(setup.format, &[&clip.samples[0]], |_| true)
            .pop()
            .unwrap();
        let shared = Shared::new(Arc::new(|| {}), 8);
        let mut decoder = Decoder::new(shared.clone(), Hardware::None);
        decoder.setup = Some(setup);

        // A worker that could not start still allows synchronous creation.
        assert!(
            !decoder
                .setup_if_preparation_blocked::<()>(None, &setup, true)
                .unwrap()
        );
        let (first, resume, dropped) = stalled_uploads(&JOBS);
        assert!(
            !decoder
                .setup_if_preparation_blocked(Some(&first), &setup, true)
                .unwrap()
        );
        assert!(decoder.decoder.is_none());
        assert!(!shared.native_fallback.load(Ordering::Relaxed));
        drop(first);
        let reconnect = JOBS.start(|| -> Option<()> { panic!("second open") }, Ok, |_| ());
        assert!(
            decoder
                .setup_if_preparation_blocked(reconnect.as_ref(), &setup, true)
                .unwrap()
        );
        assert!(decoder.decoder.is_some() && shared.native_fallback.load(Ordering::Relaxed));
        #[cfg(windows)]
        assert!(decoder.d3d12_direct.is_none() && decoder.d3d12_refused);
        assert_eq!(decoder.submit(&frame), DecodeStatus::Ok);
        assert_eq!(shared.counters.decoded.load(Ordering::Relaxed), 1);
        assert_eq!(shared.counters.decode_errors.load(Ordering::Relaxed), 0);
        assert_eq!(
            lock(&shared.notices)
                .iter()
                .filter(|notice| matches!(notice, Notice::NativeFallback(_)))
                .count(),
            1
        );
        release(&JOBS, resume, dropped, 0);
    }

    #[test]
    fn live_streams_prepare_concurrently_but_each_abandoned_job_must_leave() {
        static JOBS: Preparations = Preparations::new();
        let (a, resume_a, dropped_a) = stalled_uploads(&JOBS);
        let (b, resume_b, dropped_b) = stalled_uploads(&JOBS);
        drop((a, b));
        assert_eq!(JOBS.abandoned.load(Ordering::Acquire), 2);
        release(&JOBS, resume_b, dropped_b, 1);
        assert!(matches!(
            JOBS.start(|| Some(()), Ok, |_| ()),
            Some(Preparation::Blocked)
        ));
        release(&JOBS, resume_a, dropped_a, 0);
    }
}
