//! Real CoreMedia samples and IOSurfaces, without opening a display or requesting permission.

use super::*;
use objc2_core_foundation::CFMutableDictionary;
use objc2_core_media::{
    CMSampleTimingInfo, CMTime, CMVideoFormatDescriptionCreateForImageBuffer, kCMTimeInvalid,
};
use objc2_core_video::{
    CVPixelBufferCreate, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelFormatType_32BGRA,
};
use std::ptr::{self, NonNull};
use std::sync::Arc;

fn sample(status: SCFrameStatus, blue: u8) -> Result<CFRetained<CMSampleBuffer>> {
    // SAFETY: Each create function writes a retained result to a live out-pointer. The
    // buffer is private until unlocked and each 3-pixel row is written within its stride.
    unsafe {
        let properties = CFDictionary::<CFString, CFType>::empty();
        let attrs =
            CFDictionary::from_slices(&[kCVPixelBufferIOSurfacePropertiesKey], &[&*properties]);
        let mut raw = ptr::null_mut();
        ensure!(
            CVPixelBufferCreate(
                None,
                3,
                2,
                kCVPixelFormatType_32BGRA,
                Some(attrs.as_opaque()),
                NonNull::from(&mut raw)
            ) == 0,
            "create pixels"
        );
        let pixels = CFRetained::from_raw(NonNull::new(raw).context("No pixels")?);
        let flags = CVPixelBufferLockFlags::empty();
        ensure!(
            CVPixelBufferLockBaseAddress(&pixels, flags) == 0,
            "lock pixels"
        );
        let stride = CVPixelBufferGetBytesPerRow(&pixels);
        let base = CVPixelBufferGetBaseAddress(&pixels).cast::<u8>();
        for y in 0..2 {
            for x in 0..3 {
                base.add(y * stride + 4 * x)
                    .cast::<[u8; 4]>()
                    .write([blue, y as u8, x as u8, 255]);
            }
        }
        ensure!(
            CVPixelBufferUnlockBaseAddress(&pixels, flags) == 0,
            "unlock pixels"
        );
        let mut desc = ptr::null();
        ensure!(
            CMVideoFormatDescriptionCreateForImageBuffer(None, &pixels, NonNull::from(&mut desc))
                == 0,
            "describe pixels"
        );
        let desc = CFRetained::from_raw(NonNull::new(desc.cast_mut()).context("No format")?);
        let shown = CMClock::host_time_clock()
            .time()
            .subtract(CMTime::new(10, 1000));
        let mut timing = CMSampleTimingInfo {
            duration: CMTime::new(1, 120),
            presentationTimeStamp: shown,
            decodeTimeStamp: kCMTimeInvalid,
        };
        let mut sample = ptr::null_mut();
        ensure!(
            CMSampleBuffer::create_ready_with_image_buffer(
                None,
                &pixels,
                &desc,
                NonNull::from(&mut timing),
                NonNull::from(&mut sample)
            ) == 0,
            "create sample"
        );
        let sample = CFRetained::from_raw(NonNull::new(sample).context("No sample")?);
        let info = sample
            .sample_attachments_array(true)
            .context("No attachments")?;
        // CoreMedia creates mutable dictionaries for these attachments. The sample
        // is still private, and no readers can race these writes.
        let info =
            CFRetained::cast_unchecked::<CFArray<CFMutableDictionary<CFString, CFType>>>(info);
        let info = info.get(0).context("No sample attachments")?;
        info.set(
            SCStreamFrameInfoStatus.as_ref(),
            &CFNumber::new_isize(status.0),
        );
        let ticks = CMClock::convert_host_time_to_system_units(shown);
        info.set(
            SCStreamFrameInfoDisplayTime.as_ref(),
            &CFNumber::new_i64(ticks as i64),
        );
        Ok(sample)
    }
}

fn output() -> Result<Retained<Output>> {
    let mut gpu = Device::none();
    let display = Arc::make_mut(&mut gpu.display);
    display.width = 3;
    display.height = 2;
    Output::new(gpu)
}

#[test]
fn latest_complete_surface_outlives_the_sample_and_keeps_its_display_time() -> Result<()> {
    let output = output()?;
    let frames = output.ivars();
    frames.receive(&*sample(SCFrameStatus::Complete, 1)?)?;
    let newest = sample(SCFrameStatus::Complete, 9)?;
    // SAFETY: The sample was constructed with an image and is still alive.
    let source = unsafe { newest.image_buffer() }.context("Missing image")?;
    frames.receive(&newest)?;
    drop(newest);
    frames.receive(&*sample(SCFrameStatus::Idle, 5)?)?;
    assert!(output.signal().is_set());
    let image = output.take()?.context("Missing complete frame")?;
    assert!(ptr::eq(image.pixel_buffer().unwrap(), &*source));
    drop(source);
    let mut resized = image.clone();
    resized.width += 1;
    assert!(resized.readback().is_err());
    drop(resized);
    assert!(image.detected.duration_since(image.captured) >= Duration::from_millis(9));
    assert!(!output.signal().is_set());
    assert!(output.take()?.is_none());
    drop(output);
    let image = std::thread::spawn(move || image.readback())
        .join()
        .unwrap()?;
    assert_eq!(image.stride, 12);
    assert_eq!(
        image.bytes,
        [
            9, 0, 0, 255, 9, 0, 1, 255, 9, 0, 2, 255, 9, 1, 0, 255, 9, 1, 1, 255, 9, 1, 2, 255
        ]
    );
    Ok(())
}

#[test]
fn a_still_display_may_be_silent_but_a_blank_or_suspended_one_times_out() -> Result<()> {
    let output = output()?;
    let frames = output.ivars();
    let hours = Duration::from_secs(36_000);
    frames.receive(&*sample(SCFrameStatus::Started, 0)?)?;
    assert!(frames.take(Instant::now() + hours)?.is_none());
    for status in [SCFrameStatus::Blank, SCFrameStatus::Suspended] {
        frames.receive(&*sample(SCFrameStatus::Idle, 1)?)?;
        assert!(frames.take(Instant::now() + hours)?.is_none());
        let now = Instant::now();
        frames.receive(&*sample(status, 2)?)?;
        assert!(!output.signal().is_set());
        assert!(frames.take(now + STALL / 2)?.is_none());
        assert!(frames.take(Instant::now() + STALL).is_err());
    }
    Ok(())
}

#[test]
fn stopped_stream_wakes_reader_and_cannot_be_revived_by_a_late_frame() -> Result<()> {
    let output = output()?;
    let frames = output.ivars();
    let stopped = frames
        .receive(&*sample(SCFrameStatus::Stopped, 0)?)
        .unwrap_err();
    output.fail(stopped.to_string());
    assert!(output.signal().is_set());
    frames.receive(&*sample(SCFrameStatus::Complete, 1)?)?;
    assert!(output.ready().is_err());
    assert!(output.take().is_err());
    Ok(())
}

#[test]
fn a_repeated_display_stamp_does_not_publish_or_end_an_interruption() -> Result<()> {
    let output = output()?;
    let frames = output.ivars();
    let frozen = sample(SCFrameStatus::Complete, 7)?;
    frames.receive(&frozen)?;
    output.take()?.context("No first frame")?;
    frames.receive(&*sample(SCFrameStatus::Suspended, 8)?)?;
    frames.receive(&frozen)?;
    assert!(output.take()?.is_none());
    assert!(frames.take(Instant::now() + STALL).is_err());
    Ok(())
}

#[test]
fn a_wrong_surface_disables_native_requests_across_reopens() -> Result<()> {
    use crate::capture::{Yuv420, stream::FormatError};

    let mut device = Device::none();
    device.yuv = Some(Yuv420 { size: (3, 2) });
    let reopened = device.clone();
    let native = Output::new(device)?;
    let frames = native.ivars();
    // The sample helper makes a BGRA surface even though 420v was requested.
    let error = frames
        .receive(&*sample(SCFrameStatus::Complete, 1)?)
        .unwrap_err();
    frames.fail(error);
    assert!(native.ready().unwrap_err().is::<FormatError>());
    assert!(!reopened.request.available());
    assert!(Device::none().request.available());

    let stopped = output()?;
    assert!(!stopped.ready().unwrap_err().is::<FormatError>());
    stopped.fail("ScreenCaptureKit stopped".to_string());
    assert!(!stopped.ready().unwrap_err().is::<FormatError>());
    Ok(())
}
