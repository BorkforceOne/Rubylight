//! Everything the Mac plays, from ScreenCaptureKit. The Screen Recording permission the picture
//! needs covers it, and it takes programs' sound before the output's own volume and mute.
use super::Inbox;
use anyhow::{Context, Result, anyhow, bail, ensure};
use block2::RcBlock;
use dispatch2::{DispatchQoS, DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::{Retained, Weak, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, kAudioFormatFlagIsFloat, kAudioFormatFlagIsNonInterleaved,
    kAudioFormatLinearPCM,
};
use objc2_core_media::{CMAudioFormatDescriptionGetStreamBasicDescription, CMSampleBuffer, CMTime};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate,
    SCStreamOutput, SCStreamOutputType,
};
use std::{
    ptr::NonNull,
    sync::{Arc, Mutex, PoisonError, mpsc},
    time::{Duration, Instant},
};

/// ScreenCaptureKit gives no more than stereo.
pub(super) const CHANNELS: usize = 2;
pub(super) const RATE: u32 = 48_000;
/// Listing the displays and starting took 0.1 s on an M6; a Mac that wakes needs longer.
const START_TIMEOUT: Duration = Duration::from_secs(3);

/// What the callback queue works with.
struct Receiver {
    inbox: Arc<Inbox>,
    /// Both channels one after the other, then in turns. Only the serial queue takes it.
    room: Mutex<(Vec<f32>, Vec<f32>)>,
}
impl Receiver {
    fn receive(&self, sample: &CMSampleBuffer) -> Result<()> {
        // SAFETY: The sample is live for this callback; its description is only read here.
        let (frames, interleaved) = unsafe {
            let description = sample
                .format_description()
                .context("a sound buffer without a format")?;
            let format = CMAudioFormatDescriptionGetStreamBasicDescription(&description)
                .as_ref()
                .context("a sound buffer without a format")?;
            ensure!(
                format.mFormatID == kAudioFormatLinearPCM
                    && format.mFormatFlags & kAudioFormatFlagIsFloat != 0
                    && format.mBitsPerChannel == 32
                    && format.mSampleRate == f64::from(RATE)
                    && format.mChannelsPerFrame as usize == CHANNELS,
                "unexpected sound format: {} Hz, {} channels, {} bits, flags {:#x}",
                format.mSampleRate,
                format.mChannelsPerFrame,
                format.mBitsPerChannel,
                format.mFormatFlags
            );
            (
                usize::try_from(sample.num_samples())?,
                format.mFormatFlags & kAudioFormatFlagIsNonInterleaved == 0,
            )
        };
        if frames == 0 {
            return Ok(());
        }
        let mut room = self.room.lock().unwrap_or_else(PoisonError::into_inner);
        let (raw, turns) = &mut *room;
        raw.resize(frames * CHANNELS, 0.);
        if let Err(error) = copy(sample, raw, frames, interleaved) {
            // One bad buffer is a gap. A reopened capture would lose more.
            tracing::debug!(error = format!("{error:#}"), frames, "sound lost");
            self.inbox.lose(frames);
            return Ok(());
        }
        if interleaved {
            self.inbox.push(raw);
            return Ok(());
        }
        let (left, right) = raw.split_at(frames);
        turns.clear();
        turns.extend(left.iter().zip(right).flat_map(|(&l, &r)| [l, r]));
        self.inbox.push(turns);
        Ok(())
    }
}

/// An `AudioBufferList` with room for a buffer per channel; Apple's own type declares one.
#[repr(C)]
struct Buffers {
    count: u32,
    each: [AudioBuffer; CHANNELS],
}
fn copy(sample: &CMSampleBuffer, into: &mut [f32], frames: usize, interleaved: bool) -> Result<()> {
    assert!(into.len() == frames * CHANNELS);
    let bytes = std::mem::size_of_val(into) as u32;
    let start = into.as_mut_ptr();
    let buffer = |channels: u32, bytes, at| AudioBuffer {
        mNumberChannels: channels,
        mDataByteSize: bytes,
        // SAFETY: `at` is 0 or `frames`, both inside `into`.
        mData: unsafe { start.add(at) }.cast(),
    };
    let mut buffers = if interleaved {
        Buffers {
            count: 1,
            each: [buffer(CHANNELS as u32, bytes, 0), buffer(0, 0, 0)],
        }
    } else {
        Buffers {
            count: CHANNELS as u32,
            each: [buffer(1, bytes / 2, 0), buffer(1, bytes / 2, frames)],
        }
    };
    // SAFETY: The list has the layout CoreMedia reads, with `count` buffers that lie in `into`,
    // which nothing else touches until this returns.
    let status = unsafe {
        sample.copy_pcm_data_into_audio_buffer_list(
            0,
            i32::try_from(frames)?,
            NonNull::from(&mut buffers).cast::<AudioBufferList>(),
        )
    };
    ensure!(
        status == 0,
        "the sound could not be copied (error {status})"
    );
    Ok(())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. The ivars are safe to use from any thread.
    #[unsafe(super = NSObject)]
    #[name = "RubylightSoundOutput"]
    #[ivars = Receiver]
    struct Output;

    // SAFETY: No additional NSObjectProtocol requirements.
    unsafe impl NSObjectProtocol for Output {}

    // SAFETY: The method matches the SCStreamOutput ABI and borrows the sample only here.
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn sample(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Audio {
                autoreleasepool(|_| {
                    if let Err(error) = self.ivars().receive(sample) {
                        self.ivars().inbox.fail(format!("{error:#}"));
                    }
                });
            }
        }
    }

    // SAFETY: The delegate conforms to the documented error callback signature.
    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _stream: &SCStream, error: &NSError) {
            autoreleasepool(|_| {
                self.ivars()
                    .inbox
                    .fail(format!("macOS stopped it: {error}"))
            });
        }
    }
);

pub(super) struct Capture {
    stream: Retained<SCStream>,
    output: Retained<Output>,
    _queue: DispatchRetained<DispatchQueue>,
}
// SAFETY: SCStream has no main-thread affinity and every call on it is made by the one owner. The
// callbacks use only the receiver, which any thread may use.
unsafe impl Send for Capture {}

struct Filter(Retained<SCContentFilter>);
// SAFETY: Made on ScreenCaptureKit's completion queue and then moved to its only owner.
unsafe impl Send for Filter {}

/// A missing application must never become an empty exclusion list (all system audio).
fn selected_index(pid: u32, candidates: impl IntoIterator<Item = i32>) -> Result<usize> {
    ensure!(
        pid != 0 && pid != std::process::id(),
        "invalid game audio process"
    );
    candidates
        .into_iter()
        .position(|candidate| u32::try_from(candidate) == Ok(pid))
        .context("macOS does not list the game as a running application")
}

#[test]
fn game_filter_only_matches_the_selected_application() {
    assert_eq!(selected_index(13, [3, 13, 1]).unwrap(), 1);
    assert!(selected_index(13, [3, 1]).is_err());
    assert!(selected_index(13, std::iter::empty()).is_err());
    assert!(selected_index(0, [0]).is_err());
    assert!(selected_index(std::process::id(), [std::process::id() as i32]).is_err());
}

fn filter(deadline: Instant, pid: Option<u32>) -> Result<Filter> {
    let (tx, rx) = mpsc::channel();
    let completion = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            let result = autoreleasepool(|_| {
                // SAFETY: Both are nullable and lent for this block; the filter keeps its display.
                unsafe {
                    if let Some(error) = error.as_ref() {
                        bail!("macOS did not list the displays: {error}");
                    }
                    let content = content
                        .as_ref()
                        .context("macOS did not list the displays")?;
                    let displays = content.displays();
                    let display = displays.firstObject().context("no display is awake")?;
                    if let Some(pid) = pid {
                        let apps = content.applications();
                        let index = selected_index(pid, apps.iter().map(|app| app.processID()))?;
                        let chosen = NSArray::from_retained_slice(&[apps.objectAtIndex(index)]);
                        return Ok(Filter(
                            SCContentFilter::initWithDisplay_includingApplications_exceptingWindows(
                                SCContentFilter::alloc(),
                                &display,
                                &chosen,
                                &NSArray::new(),
                            ),
                        ));
                    }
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
    // SAFETY: ScreenCaptureKit copies the block, which owns its sender even on timeout.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&completion) };
    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .context("macOS took too long to list the displays")?
}

fn configuration() -> Retained<SCStreamConfiguration> {
    // SAFETY: The new configuration is private until it is passed to SCStream.
    unsafe {
        let config = SCStreamConfiguration::new();
        config.setCapturesAudio(true);
        config.setSampleRate(RATE as isize);
        config.setChannelCount(CHANNELS as isize);
        config.setExcludesCurrentProcessAudio(true);
        // There is no sound without a picture stream. Nobody takes its pictures, so it makes the
        // smallest one every ten seconds.
        config.setWidth(2);
        config.setHeight(2);
        config.setShowsCursor(false);
        config.setMinimumFrameInterval(CMTime::new(10, 1));
        config
    }
}

impl Capture {
    pub(super) fn open(inbox: Arc<Inbox>, pid: Option<u32>) -> Result<Self> {
        autoreleasepool(|_| {
            let deadline = Instant::now() + START_TIMEOUT;
            let filter = filter(deadline, pid)?;
            let output = Output::alloc().set_ivars(Receiver {
                inbox,
                room: Mutex::default(),
            });
            // SAFETY: Every ivar is set, and init is NSObject's designated initializer.
            let output: Retained<Output> = unsafe { msg_send![super(output), init] };
            let attr = DispatchQueueAttr::with_qos_class(
                DispatchQueueAttr::SERIAL,
                DispatchQoS::UserInteractive,
                0,
            );
            let queue = DispatchQueue::new("org.rubylight.sound", Some(&attr));
            // SAFETY: All inputs are live, and the output and its serial queue live as long as
            // the stream.
            let stream = unsafe {
                let stream = SCStream::initWithFilter_configuration_delegate(
                    SCStream::alloc(),
                    &filter.0,
                    &configuration(),
                    Some(ProtocolObject::from_ref(&*output)),
                );
                stream
                    .addStreamOutput_type_sampleHandlerQueue_error(
                        ProtocolObject::from_ref(&*output),
                        SCStreamOutputType::Audio,
                        Some(&queue),
                    )
                    .map_err(|error| anyhow!("macOS refused the sound capture: {error}"))?;
                stream
            };
            let capture = Self {
                stream,
                output,
                _queue: queue,
            };
            capture.start(deadline)?;
            Ok(capture)
        })
    }
    fn start(&self, deadline: Instant) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let starting = Weak::from_retained(&self.stream);
        let completion = RcBlock::new(move |error: *mut NSError| {
            let result = autoreleasepool(|_| {
                // SAFETY: The completion borrows a nullable NSError until it returns.
                unsafe { error.as_ref() }.map_or(Ok(()), |error| Err(anyhow!("{error}")))
            });
            // It started after the wait for it was given up: nobody else stops it then. Weak, as
            // the stream holds this block.
            if let Err(mpsc::SendError(Ok(()))) = tx.send(result)
                && let Some(stream) = starting.load()
            {
                // SAFETY: The weak load retained a live stream that just started.
                autoreleasepool(|_| unsafe { stream.stopCaptureWithCompletionHandler(None) });
            }
        });
        // SAFETY: SCStream copies the completion, which owns its sender.
        unsafe {
            self.stream
                .startCaptureWithCompletionHandler(Some(&completion))
        };
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .context("macOS took too long to start the sound capture")?
            .context("macOS did not start the sound capture")
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            // SAFETY: Both objects live through this. A callback that still runs has its own
            // reference to the output, which owns all it uses.
            unsafe {
                let _ = self.stream.removeStreamOutput_type_error(
                    ProtocolObject::from_ref(&*self.output),
                    SCStreamOutputType::Audio,
                );
                self.stream.stopCaptureWithCompletionHandler(None);
            }
        });
    }
}
