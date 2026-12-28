//! Keep RGB-only work out of a converted display generation.

use super::*;
use crate::stream::capture::Consumer;
use butterpollo_media_policy::{
    display_conversion::{self, Wait},
    display_swap_chain::{Choice, direct_rate},
    rtsp::Negotiated,
};

/// Rechecked before consuming any keyframe, repair, cursor or overlay work.
/// The encoder checks the same immutable contract again at submission. `sdr_white_nits` is what
/// it will be given for this picture: Windows can change it in between.
#[allow(clippy::too_many_arguments)]
pub(super) fn accepts(
    s: &Session,
    config: &Config,
    stream: &Negotiated,
    image: &GpuImage,
    leave_pointer_out: bool,
    encoder: &Encoder,
    menu: &crate::couch_menu::VideoOverlay,
    focus: &crate::stream_focus::Focus,
    sdr_white_nits: Option<f32>,
) -> bool {
    let Some(tag) = image.direct_rgb() else {
        return true;
    };
    if !Choice::of(config).converts()
        || s.frame_warp.enabled()
        || menu.has_overlay()
        || focus.on()
        || !at_stream_rate(image, stream)
        || (stream.hdr
            && sdr_white_nits.map(|nits| (nits / 80.0).to_bits()) != Some(tag.values()[9]))
    {
        return false;
    }
    // The encoder sees a cursor-free clone when the client draws it.
    let without_pointer;
    let presented = if leave_pointer_out && image.pointer().is_some() {
        without_pointer = image.clone_for_encode(None, false);
        &without_pointer
    } else {
        image
    };
    encoder.direct_rgb(presented) == Some(tag)
}

/// After a picture went out: ask for a conversion where this stream chose it, and say in its details
/// what came of that.
#[allow(clippy::too_many_arguments)]
pub(super) fn offer(
    s: &Session,
    config: &Config,
    stream: &Negotiated,
    latest: &Source,
    consumer: &Arc<Consumer>,
    backend: &str,
    // As captured, for this encoder, and without a pointer that the client draws.
    raw_image: &Arc<GpuImage>,
    image: &Arc<GpuImage>,
    presented: &GpuImage,
    encoder: &Encoder,
    menu: &crate::couch_menu::VideoOverlay,
    focus: &crate::stream_focus::Focus,
) {
    let chosen = Choice::of(config).converts();
    let captured = backend == "idd-push";
    let mut wait = None;
    if chosen && captured && raw_image.direct_rgb().is_none() {
        let conversion = encoder.direct_rgb(presented);
        wait = if !at_stream_rate(raw_image, stream) {
            Some(Wait::Rate)
        } else if !Arc::ptr_eq(raw_image, image)
            || s.frame_warp.enabled()
            || menu.has_overlay()
            || focus.on()
        {
            Some(Wait::Effect)
        } else if conversion.is_some() {
            None
        } else if stream.hdr && encoder.hdr_stats_blocks_direct() {
            Some(Wait::HdrMetadata)
        } else if presented.pointer().is_some() {
            Some(Wait::Pointer)
        } else {
            Some(Wait::Format)
        };
        latest.offer_direct_rgb(consumer, || conversion.filter(|_| wait.is_none()));
    }
    let stream = display_conversion::Stream {
        chosen,
        captured,
        wait,
        ..Default::default()
    };
    latest.say_direct(consumer, &s.launch.warnings, stream);
}

pub(super) fn at_stream_rate(image: &GpuImage, stream: &Negotiated) -> bool {
    direct_rate(image.gpu.refresh_hz(), stream.fps_millihz())
}
