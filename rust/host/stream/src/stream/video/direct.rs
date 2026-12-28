//! Keep RGB-only work out of a converted display generation.

use super::*;
use butterpollo_media_policy::{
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

pub(super) fn at_stream_rate(image: &GpuImage, stream: &Negotiated) -> bool {
    direct_rate(image.gpu.refresh_hz(), stream.fps_millihz())
}
