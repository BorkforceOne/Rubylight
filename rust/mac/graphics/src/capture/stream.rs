//! One display filter and a serial ScreenCaptureKit output, independent of the main run loop.

use super::{Device, WGC_START_TIMEOUT, output::Output};
use crate::timing::Timer;
use anyhow::{Context, Result, anyhow, bail};
use block2::RcBlock;
use dispatch2::{DispatchQoS, DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::{
    AnyThread,
    rc::{Retained, Weak, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_core_graphics::kCGColorSpaceSRGB;
use objc2_core_media::kCMTimeZero;
use objc2_core_video::kCVPixelFormatType_32BGRA;
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamOutputType,
};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub(super) struct FormatError(pub(super) &'static str);

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Unavailable(String);
impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unavailable {}

/// ScreenCaptureKit can report the same failure synchronously, at start,
/// or to the delegate while waiting for the first picture.
pub(super) fn capture_error(action: &str, error: &NSError) -> anyhow::Error {
    use objc2_screen_capture_kit::{SCStreamErrorCode, SCStreamErrorDomain};
    let message = format!("{action}: {error}");
    // SAFETY: ScreenCaptureKit exports a constant error domain.
    let domain = unsafe { SCStreamErrorDomain };
    if &*error.domain() == domain
        && [
            SCStreamErrorCode::UserDeclined.0,
            SCStreamErrorCode::MissingEntitlements.0,
            SCStreamErrorCode::NoDisplayList.0,
        ]
        .contains(&error.code())
    {
        anyhow!(Unavailable(message))
    } else {
        anyhow::Error::msg(message)
    }
}

struct Filter(Retained<SCContentFilter>);

// SAFETY: The filter is initialized on ScreenCaptureKit's completion queue and then
// transferred to one owner. No code mutates it or uses AppKit objects.
unsafe impl Send for Filter {}

fn filter(id: u32, deadline: Instant) -> Result<Filter> {
    let (tx, rx) = mpsc::channel();
    let completion = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let result = autoreleasepool(|_| {
                // SAFETY: ScreenCaptureKit lends the nullable content and error for this block.
                // The filter retains its selected display beyond the block's lifetime.
                unsafe {
                    if let Some(error) = error.as_ref() {
                        bail!("ScreenCaptureKit could not list displays: {error}");
                    }
                    let displays = content.as_ref().context("No shareable content")?.displays();
                    let display = displays
                        .iter()
                        .find(|d| d.displayID() == id)
                        .with_context(|| format!("ScreenCaptureKit cannot see display {id}"))?;
                    Ok(Filter(SCContentFilter::initWithDisplay_excludingWindows(
                        SCContentFilter::alloc(),
                        &display,
                        &NSArray::new(),
                    )))
                }
            });
            let _ = tx.send(result);
        },
    );
    // SAFETY: ScreenCaptureKit copies the heap block, which owns its sender even on timeout.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&completion) };
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .context("Timed out listing ScreenCaptureKit displays")?
}

fn configuration(
    width: u32,
    height: u32,
    cursor: bool,
    hdr: bool,
    yuv: Option<super::Yuv420>,
) -> Retained<SCStreamConfiguration> {
    // SAFETY: The new configuration is private until passed to SCStream. Both framework
    // constants are available on every supported macOS version.
    unsafe {
        let config = SCStreamConfiguration::new();
        config.setWidth(width as usize);
        config.setHeight(height as usize);
        if hdr {
            // Capture in PQ with full chroma so 4:4:4 clients keep coloured text.
            // Dynamic range belongs to this stream, never the desktop's settings.
            config.setCaptureDynamicRange(
                objc2_screen_capture_kit::SCCaptureDynamicRange::HDRCanonicalDisplay,
            );
            config
                .setPixelFormat(objc2_core_video::kCVPixelFormatType_444YpCbCr10BiPlanarFullRange);
            config.setColorSpaceName(objc2_core_graphics::kCGColorSpaceITUR_2100_PQ);
            config.setColorMatrix(objc2_core_video::kCVImageBufferYCbCrMatrix_ITU_R_2020);
        } else {
            config.setColorSpaceName(kCGColorSpaceSRGB);
            if yuv.is_some() {
                config.setPixelFormat(
                    objc2_core_video::kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                );
                config.setColorMatrix(objc2_core_video::kCVImageBufferYCbCrMatrix_ITU_R_709_2);
            } else {
                config.setPixelFormat(kCVPixelFormatType_32BGRA);
            }
        }
        config.setShowsCursor(cursor);
        // Zero follows the display, avoiding the default 60 Hz cap and fractional
        // refresh rounding. Eight is Apple's upper limit. The encoder and consumers
        // can still hold earlier surfaces while the next one is being drawn.
        config.setMinimumFrameInterval(kCMTimeZero);
        config.setQueueDepth(8);
        config
    }
}

pub(super) struct Stream {
    stream: Retained<SCStream>,
    filter: Filter,
    pub(super) output: Retained<Output>,
    queue: DispatchRetained<DispatchQueue>,
}

// SAFETY: SCStream has no main-thread affinity. All control calls are serialized by
// ownership. The only objects accessed concurrently are the thread-safe callback ivars.
unsafe impl Send for Stream {}

/// Keep the filter, queue and original deadline on a retry. A slow display
/// lookup also consumes the native path's three seconds.
fn start_compatible<T>(
    gpu: &mut Device,
    deadline: Instant,
    mut attempt: impl FnMut(&Device, Instant) -> Result<T>,
    can_retry: impl FnOnce(&Device) -> bool,
) -> Result<T> {
    // A replacement stream owns a separate pool even on the same display.
    // Publish its budget only once the output has delivered a picture.
    let mut start = |gpu: &mut Device, until| {
        let mut next = gpu.clone();
        next.surfaces = Default::default();
        let stream = attempt(&next, until)?;
        *gpu = next;
        Ok::<_, anyhow::Error>(stream)
    };
    if gpu.yuv.is_some() {
        let native_end = deadline - (WGC_START_TIMEOUT - Duration::from_secs(3));
        let result = if Instant::now() < native_end {
            start(gpu, native_end)
        } else {
            Err(anyhow!("No time left for a native capture attempt"))
        };
        match result {
            Ok(stream) => return Ok(stream),
            Err(error)
                if error.is::<Unavailable>() || Instant::now() >= deadline || !can_retry(gpu) =>
            {
                return Err(error);
            }
            Err(error) => {
                tracing::warn!(%error, "ScreenCaptureKit could not start video-range 420v, using BGRA");
                gpu.request.decline();
                gpu.yuv = None;
            }
        }
    }
    start(gpu, deadline)
}

impl Stream {
    pub(super) fn open(id: u32, gpu: &mut Device, cursor: bool, qos: DispatchQoS) -> Result<Self> {
        autoreleasepool(|_| {
            let deadline = Instant::now() + WGC_START_TIMEOUT;
            let filter = filter(id, deadline)?;
            let attr = DispatchQueueAttr::with_qos_class(DispatchQueueAttr::SERIAL, qos, 0);
            let queue = DispatchQueue::new("org.rubylight.capture", Some(&attr));
            Self::start(filter, gpu, cursor, deadline, queue)
        })
    }

    /// Use a fresh output so even a frame already queued with the old cursor policy
    /// cannot leak into the new stream. Keep the original display selection.
    pub(super) fn with_cursor(&self, gpu: &mut Device, cursor: bool) -> Result<Self> {
        autoreleasepool(|_| {
            Self::start(
                Filter(self.filter.0.clone()),
                gpu,
                cursor,
                Instant::now() + WGC_START_TIMEOUT,
                self.queue.clone(),
            )
        })
    }

    fn start(
        filter: Filter,
        gpu: &mut Device,
        cursor: bool,
        deadline: Instant,
        queue: DispatchRetained<DispatchQueue>,
    ) -> Result<Self> {
        start_compatible(
            gpu,
            deadline,
            |gpu, end| Self::attempt(Filter(filter.0.clone()), gpu, cursor, end, queue.clone()),
            |gpu| {
                objc2_core_graphics::CGPreflightScreenCaptureAccess()
                    && super::device::Mode::current(gpu).is_ok()
            },
        )
    }

    fn attempt(
        filter: Filter,
        gpu: &Device,
        cursor: bool,
        deadline: Instant,
        queue: DispatchRetained<DispatchQueue>,
    ) -> Result<Self> {
        let output = Output::new(gpu.clone())?;
        let config = configuration(
            gpu.display.width,
            gpu.display.height,
            cursor,
            gpu.hdr,
            gpu.yuv,
        );
        // SAFETY: All inputs are live, the configuration is local and the output and
        // its serial callback queue live with the stream. No main queue is involved.
        let stream = unsafe {
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter.0,
                &config,
                Some(ProtocolObject::from_ref(&*output)),
            );
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|e| capture_error("Cannot attach ScreenCaptureKit output", &e))?;
            stream
        };
        let session = Self {
            stream,
            output,
            filter,
            queue,
        };
        let (tx, rx) = mpsc::channel();
        let starting = Weak::from_retained(&session.stream);
        let completion = RcBlock::new(move |error: *mut NSError| {
            let result = autoreleasepool(|_| {
                // SAFETY: The completion borrows a nullable NSError until it returns.
                unsafe { error.as_ref() }.map_or(Ok(()), |e| {
                    Err(capture_error("Cannot start ScreenCaptureKit", e))
                })
            });
            // Stop may have been requested before the asynchronous start finished.
            // A weak reference avoids a stream -> completion -> stream retain cycle.
            if let Err(mpsc::SendError(Ok(()))) = tx.send(result)
                && let Some(stream) = starting.load()
            {
                // SAFETY: The weak load retained a live stream that just started.
                autoreleasepool(|_| unsafe { stream.stopCaptureWithCompletionHandler(None) });
            }
        });
        // SAFETY: The completion is copied by SCStream and owns its sender.
        unsafe {
            session
                .stream
                .startCaptureWithCompletionHandler(Some(&completion))
        };
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .context("Timed out starting ScreenCaptureKit")??;
        // A successful start alone does not promise a usable image. Keep that first
        // image in the slot and share the original deadline with both asynchronous calls.
        Timer::new()?.until_or_signal(deadline, session.output.signal())?;
        session.output.ready()?;
        Ok(session)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            // SAFETY: Both objects remain owned through deregistration. In-flight callbacks
            // own their receiver and never borrow this Stream or its capture worker.
            unsafe {
                let _ = self.stream.removeStreamOutput_type_error(
                    ProtocolObject::from_ref(&*self.output),
                    SCStreamOutputType::Screen,
                );
                self.stream.stopCaptureWithCompletionHandler(None);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_failure_keeps_time_for_bgra_and_respects_access_and_display_loss() {
        let start = Instant::now();
        let end = start + WGC_START_TIMEOUT;
        let mut gpu = Device::none();
        gpu.yuv = Some(crate::capture::Yuv420 { size: (1920, 1080) });
        for (access, present) in [(false, true), (true, false), (true, true)] {
            let mut attempts = Vec::new();
            let result = start_compatible(
                &mut gpu,
                end,
                |gpu, until| {
                    attempts.push(until);
                    if !access {
                        return Err(anyhow!(Unavailable("access denied".into())));
                    }
                    if gpu.yuv.is_some() {
                        bail!("Timed out starting ScreenCaptureKit");
                    }
                    Ok(())
                },
                |_| present,
            );
            assert_eq!(result.is_ok(), access && present);
            assert_eq!(attempts[0], start + Duration::from_secs(3));
            assert_eq!(attempts.get(1).copied(), (access && present).then_some(end));
            assert_eq!(gpu.request.available(), !(access && present));
        }
    }

    #[test]
    fn replacement_output_and_capture_share_a_fresh_pool() {
        let mut gpu = Device::none();
        let old = gpu.clone();
        old.surfaces.lend().unwrap().finish(true);
        assert!(gpu.surfaces.lend().is_none());
        let output = start_compatible(
            &mut gpu,
            Instant::now() + WGC_START_TIMEOUT,
            |next, _| Ok(next.clone()),
            |_| true,
        )
        .unwrap();
        let held = std::array::from_fn::<_, 3, _>(|_| output.surfaces.lend().unwrap());
        assert!(gpu.surfaces.lend().is_none());
        drop(held);
        assert!(gpu.surfaces.lend().is_some());
        assert!(old.surfaces.lend().is_none());
    }

    #[test]
    fn hdr_is_scoped_to_one_capture() {
        if !super::super::hdr_capture_available() {
            return;
        }
        autoreleasepool(|_| {
            let hdr = configuration(1920, 1080, true, true, None);
            let sdr = configuration(1920, 1080, true, false, None);
            // SAFETY: Both configurations are local and this Mac supports HDR capture.
            unsafe {
                assert_eq!(
                    hdr.captureDynamicRange(),
                    objc2_screen_capture_kit::SCCaptureDynamicRange::HDRCanonicalDisplay
                );
                assert_eq!(
                    hdr.pixelFormat(),
                    objc2_core_video::kCVPixelFormatType_444YpCbCr10BiPlanarFullRange
                );
                assert_eq!(
                    sdr.captureDynamicRange(),
                    objc2_screen_capture_kit::SCCaptureDynamicRange::SDR
                );
            }
        });
    }

    #[test]
    fn native_rate_and_cursor_policy_reach_the_screen_configuration() {
        autoreleasepool(|_| {
            for cursor in [false, true] {
                let config = configuration(2560, 1440, cursor, false, None);
                // SAFETY: Reading the private configuration starts no stream.
                unsafe {
                    assert_eq!((config.width(), config.height()), (2560, 1440));
                    assert_eq!(config.pixelFormat(), kCVPixelFormatType_32BGRA);
                    assert_eq!(config.minimumFrameInterval(), kCMTimeZero);
                    assert_eq!(config.showsCursor(), cursor);
                    assert_eq!(config.queueDepth(), 8);
                }
            }
        });
    }
}
