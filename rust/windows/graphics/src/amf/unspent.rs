//! Counts the rate budget AMD firmware carries unspent since the encoder's last
//! initialization and decides when it is both due and visibly hurting pictures.
//! VCN before generation 4 and UVD 6 (Polaris) add each picture's unspent budget
//! to a signed 32-bit counter that overflows after 2^31 bits (Polaris HEVC near
//! a fifth of that); afterward pictures come out too small until `Init` again.
//! Adapted from Punktfunk (`crates/host/pf-encode-core/src/unspent.rs` and
//! `crates/host/pf-encode-win/src/windows/amf.rs`), Copyright (c) 2026 unom -
//! Enrico Bühler, MIT OR Apache-2.0, used under MIT.

use crate::qsv::{Blur, Stall};
use butterpollo_media_policy::{
    codec_support::{Codec, engine, expected},
    encoder_gpu::AMD_VENDOR,
    rtsp::Negotiated,
};

/// Half a VCN 1–3 firmware's 2^31-bit limit.
pub(super) const DUE_BITS: u64 = 1 << 30;
/// UVD 6 (Polaris HEVC) breaks near a fifth of 2^31; 2^27 is under a third.
pub(super) const UVD_6_DUE_BITS: u64 = 1 << 27;

/// Whether the adapter has no AV1 encoder, from the documented AMD name table.
pub(super) fn carries_unspent(adapter: &str) -> bool {
    expected(engine(adapter), Codec::new(2, false, false)) == Some(false)
}

/// The count at which an encoder for `codec` on this PCI device is due.
pub(super) fn due_bits(codec: u8, vendor: u32, device: u32) -> u64 {
    let polaris = matches!(
        device,
        0x67C0..=0x67FF | 0x6FDF | 0x6980..=0x699F | 0x694C..=0x694F
    );
    if codec == 1 && vendor == AMD_VENDOR && polaris {
        UVD_6_DUE_BITS
    } else {
        DUE_BITS
    }
}

pub(super) fn rate_control_name(codec: u8) -> &'static str {
    match codec {
        0 => "RateControlMethod",
        1 => "HevcRateControlMethod",
        _ => "Av1RateControlMethod",
    }
}

/// CBR and High Quality CBR leave almost the whole budget unspent; VBR carries a
/// twentieth. The enum values differ between H.264 and HEVC/AV1.
pub(super) fn is_cbr(codec: u8, method: Option<i64>) -> bool {
    let Some(method) = method else {
        return false;
    };
    match codec {
        0 => matches!(method, 1 | 6),
        _ => matches!(method, 3 | 6),
    }
}

pub(super) fn statistics_feedback_name(codec: u8) -> &'static str {
    match codec {
        0 => "StatisticsFeedback",
        _ => "HevcStatisticsFeedback",
    }
}

pub(super) fn average_qp_name(codec: u8) -> &'static str {
    match codec {
        0 => "StatisticsFeedbackAvgQP",
        _ => "HevcStatisticsFeedbackAvgQP",
    }
}

/// The unspent count of one initialization and its blurred-or-too-small evidence.
pub(super) struct Watch {
    bits: u64,
    due_bits: u64,
    cbr: bool,
    blur: Blur,
    stall: Stall,
    feedback: bool,
    refused: bool,
    triggered: bool,
}

impl Watch {
    pub(super) fn new(cbr: bool, due_bits: u64) -> Self {
        debug_assert!(due_bits > 0);
        Self {
            bits: 0,
            due_bits,
            cbr,
            blur: Blur::default(),
            stall: Stall::default(),
            feedback: false,
            refused: false,
            triggered: false,
        }
    }

    pub(super) fn bits(&self) -> u64 {
        self.bits
    }

    pub(super) fn due_bits(&self) -> u64 {
        self.due_bits
    }

    pub(super) fn due(&self) -> bool {
        self.bits >= self.due_bits
    }

    /// Set the per-surface statistics feedback only once the count is due.
    pub(super) fn feedback_needed(&self) -> bool {
        self.due() && !self.refused && !self.triggered
    }

    pub(super) fn feedback_on(&mut self) {
        self.feedback = true;
    }

    pub(super) fn refuse(&mut self) {
        self.refused = true;
        self.feedback = false;
    }

    pub(super) fn measuring(&self) -> bool {
        self.feedback && !self.refused && !self.triggered
    }

    /// One completed picture: bytes, average QP (0 until feedback is on),
    /// whether it was a keyframe and a repeat, and the applied rate.
    pub(super) fn picture(
        &mut self,
        bytes: usize,
        quantizer: u16,
        idr: bool,
        repeat: bool,
        coded: &Negotiated,
        applied_kbps: u32,
    ) -> bool {
        if self.refused || self.triggered {
            return false;
        }
        let fps = u64::from(coded.fps_millihz().max(1000));
        let budget_bits = u64::from(applied_kbps) * 1_000_000 / fps;
        let vbr = budget_bits / 20;
        self.bits = self.bits.saturating_add(if self.cbr {
            budget_bits.saturating_sub(bytes as u64 * 8).max(vbr)
        } else {
            vbr
        });
        // Skips can start at the last IDR before QP feedback becomes available.
        self.stall.picture(bytes, idr, repeat, coded);
        if !self.feedback || !self.due() {
            return false;
        }
        // Repeat pictures are still pictures: neither rule counts them; a sharp
        // page with a caret also stays under the blur rule's tenth-per-second floor.
        self.blur.picture(bytes, quantizer, repeat, coded);
        if self.blur.lasts(applied_kbps) || self.stall.lasts(coded) {
            self.triggered = true;
            true
        } else {
            false
        }
    }

    /// A reopen starts a new count period.
    #[cfg(test)]
    pub(super) fn restart(&mut self) {
        self.bits = 0;
        self.blur = Blur::default();
        self.stall = Stall::default();
        self.feedback = false;
        self.refused = false;
        self.triggered = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(codec: u8) -> Negotiated {
        Negotiated {
            width: 1920,
            height: 1080,
            fps: 60,
            codec,
            ..Default::default()
        }
    }

    #[test]
    fn count_due_thresholds_restart_and_polaris() {
        let mut vbr = Watch::new(false, DUE_BITS);
        let mut frames = 0;
        while !vbr.due() {
            frames += 1;
            assert!(!vbr.picture(4_000, 0, frames == 1, false, &stream(1), 17_986));
        }
        assert_eq!(frames, 71_641);
        let mut cbr = Watch::new(true, DUE_BITS);
        let mut frames = 0;
        while !cbr.due() {
            frames += 1;
            cbr.picture(4_000, 0, frames == 1, false, &stream(1), 17_986);
        }
        assert_eq!(frames, 4_011);
        let mut uvd6 = Watch::new(false, UVD_6_DUE_BITS);
        let mut frames = 0;
        while !uvd6.due() {
            frames += 1;
            uvd6.picture(4_000, 0, frames == 1, false, &stream(1), 17_986);
        }
        assert_eq!(frames, 8_956);
        assert_eq!(due_bits(1, 0x1002, 0x67DF), UVD_6_DUE_BITS);
        assert_eq!(due_bits(0, 0x1002, 0x67DF), DUE_BITS);
        assert_eq!(due_bits(1, 0x1002, 0x73BF), DUE_BITS);
        assert_eq!(due_bits(1, 0x10DE, 0x67DF), DUE_BITS);
        assert!(is_cbr(0, Some(1)) && is_cbr(1, Some(3)) && !is_cbr(1, Some(1)));
        vbr.restart();
        assert_eq!((vbr.bits(), vbr.due()), (0, false));
    }

    #[test]
    fn a_due_count_reopens_only_for_a_moving_blurred_picture_and_once() {
        let coded = stream(1);
        let blurred = |watch: &mut Watch| watch.picture(4_500, 49, false, false, &coded, 12_000);
        // Blurred for four seconds is not enough while the count is below due.
        let mut watch = Watch::new(false, u64::MAX);
        assert!(!watch.feedback_needed());
        watch.feedback_on();
        assert!((0..300).all(|_| !blurred(&mut watch)));
        // Due and feedback on: after four seconds it triggers once.
        let mut watch = Watch::new(false, 1);
        watch.feedback_on();
        assert_eq!((0..300).find(|_| blurred(&mut watch)), Some(239));
        assert!((0..100).all(|_| !blurred(&mut watch)));
        watch.restart();
        assert!(!watch.due() && !watch.feedback);
        assert!(!watch.picture(4_500, 49, false, false, &coded, 12_000));
        assert!(watch.due() && watch.feedback_needed());
        watch.feedback_on();
        assert_eq!((0..300).find(|_| blurred(&mut watch)), Some(239));
        // H.264 skipped frames that move are caught by the stall rule.
        let h264 = stream(0);
        let mut watch = Watch::new(false, 1);
        watch.feedback_on();
        assert!((0..240).any(|frame| watch.picture(
            if frame == 0 { 49_700 } else { 80 },
            0,
            frame == 0,
            false,
            &h264,
            12_000,
        )));
    }

    #[test]
    fn skipped_pictures_after_an_earlier_idr_survive_feedback_start() {
        let coded = stream(0);
        // At 12 Mbps and 60 fps, VBR counts 10,000 bits per picture.
        let mut watch = Watch::new(false, 20_000);
        assert!(!watch.picture(49_700, 0, true, false, &coded, 12_000));
        assert!(!watch.feedback_needed());
        let skipped = |watch: &mut Watch| watch.picture(80, 0, false, false, &coded, 12_000);
        assert!(!skipped(&mut watch));
        assert!(watch.feedback_needed());
        watch.feedback_on();
        assert!((1..29).all(|_| !skipped(&mut watch)));
        assert!(skipped(&mut watch));
        assert!(!skipped(&mut watch));
    }

    #[test]
    fn calm_normal_and_sharp_pages_never_trigger() {
        let coded = stream(1);
        // Calm: a still picture repeats; normal: it spends its full share at fine QP.
        let mut watch = Watch::new(false, 1);
        watch.feedback_on();
        assert!((0..600).all(|_| !watch.picture(4_500, 49, false, true, &coded, 12_000)));
        let mut watch = Watch::new(false, 1);
        watch.feedback_on();
        assert!((0..600).all(|_| !watch.picture(25_000, 20, false, false, &coded, 12_000)));
        // A sharp page with a caret uses under a tenth per second and fine QP.
        let mut watch = Watch::new(false, 1);
        watch.feedback_on();
        assert!((0..600).all(|_| !watch.picture(1_900, 39, false, false, &coded, 12_000)));
    }

    #[test]
    fn a_refused_property_leaves_the_encoder_alone() {
        let coded = stream(1);
        let mut watch = Watch::new(false, 1);
        assert!(!watch.feedback_needed());
        assert!(!watch.picture(100, 0, false, false, &coded, 12_000));
        assert!(watch.feedback_needed());
        watch.feedback_on();
        assert!(watch.measuring());
        watch.refuse();
        assert!(!watch.feedback_needed() && !watch.measuring());
        assert!((0..600).all(|_| !watch.picture(4_500, 49, false, false, &coded, 12_000)));
    }

    #[test]
    fn cards_with_av1_and_uvd6_are_identified() {
        assert!(!carries_unspent("AMD Radeon RX 7900 XT"));
        assert!(!carries_unspent("AMD Radeon RX 9060 XT"));
        assert!(carries_unspent("AMD Radeon RX 6800 XT"));
        assert!(carries_unspent("AMD Radeon RX 570"));
        assert!(!carries_unspent("AMD Radeon(TM) Graphics"));
        assert_eq!(due_bits(1, 0x1002, 0x67DF), UVD_6_DUE_BITS);
    }
}
