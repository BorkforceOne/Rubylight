//! EDID refresh validation with the same range/timing precedence as the host.
use serde::Serialize;
#[derive(Default, Serialize)]
pub struct Refresh {
    pub edid_present: bool,
    /// Smallest vertical rate (Hz) from an EDID 1.4 Range Limits descriptor.
    pub min_vertical_hz: Option<u32>,
    pub max_vertical_hz: Option<u32>,
    pub max_timing_hz: Option<f64>,
}
impl Refresh {
    pub fn parse(bytes: &[u8]) -> Self {
        let mut info = Self {
            edid_present: !bytes.is_empty(),
            ..Default::default()
        };
        if bytes.len() < 128 {
            return info;
        }
        info.descriptors(&bytes[54..126]);
        for block in bytes[128..]
            .as_chunks::<128>()
            .0
            .iter()
            .take(usize::from(bytes[126]))
        {
            if block[0] == 2 {
                info.cta_descriptors(block);
            }
        }
        info
    }
    /// CTA-861 extension: tagged data blocks walk from byte 4 up to the
    /// DTD offset in byte 2; only the bytes from that offset on are 18-byte
    /// detailed timings. Chunking from any other offset would misread the
    /// tagged blocks as timings.
    fn cta_descriptors(&mut self, block: &[u8]) {
        let dtd_offset = usize::from(block[2]);
        if !(4..127).contains(&dtd_offset) {
            return;
        }
        let mut offset = 4usize;
        while offset < dtd_offset {
            let length = usize::from(block[offset] & 0x1f);
            if length == 0 || offset + 1 + length > dtd_offset {
                break;
            }
            offset += 1 + length;
        }
        self.descriptors(&block[dtd_offset..127]);
    }
    fn descriptors(&mut self, bytes: &[u8]) {
        for d in bytes.as_chunks::<18>().0 {
            let clock = u16::from_le_bytes([d[0], d[1]]);
            if clock == 0 {
                // VESA E-EDID 1.4 Table 3.25 Display Range Limits:
                // [3]=tag 0xFD, [4]=offset flags (bits 1:0 vertical: 10b max +255 Hz,
                // 11b min & max +255 Hz), [5]=min vertical, [6]=max vertical,
                // [7]=min horizontal, [8]=max horizontal, [9]=max pixel clock.
                if d[3] == 0xfd && d[6] > 0 {
                    let v_flags = d[4] & 0x03;
                    let max_v = u32::from(d[6]) + if v_flags & 0x02 != 0 { 255 } else { 0 };
                    self.max_vertical_hz = Some(self.max_vertical_hz.unwrap_or(0).max(max_v));
                    if d[5] > 0 {
                        let min_v = u32::from(d[5]) + if v_flags == 0x03 { 255 } else { 0 };
                        self.min_vertical_hz =
                            Some(self.min_vertical_hz.unwrap_or(u32::MAX).min(min_v));
                    }
                }
                continue;
            }
            let width = u32::from(d[2])
                + (u32::from(d[4] & 0xf0) << 4)
                + u32::from(d[3])
                + (u32::from(d[4] & 15) << 8);
            let height = u32::from(d[5])
                + (u32::from(d[7] & 0xf0) << 4)
                + u32::from(d[6])
                + (u32::from(d[7] & 15) << 8);
            if width > 0 && height > 0 {
                let hz = f64::from(clock) * 10000.0 / f64::from(width * height)
                    * if d[17] & 0x80 != 0 { 2.0 } else { 1.0 };
                self.max_timing_hz = Some(self.max_timing_hz.unwrap_or(0.0).max(hz));
            }
        }
    }
    pub fn support(&self, hz: u32) -> (Option<bool>, &'static str) {
        if !self.edid_present {
            return (None, "unknown");
        }
        if self
            .max_vertical_hz
            .is_some_and(|v| f64::from(v) + 0.5 >= f64::from(hz))
        {
            return (Some(true), "range");
        }
        if self.max_timing_hz.is_some_and(|v| v + 0.5 >= f64::from(hz)) {
            return (Some(true), "timing");
        }
        if self.max_vertical_hz.is_some() {
            (Some(false), "range")
        } else if self.max_timing_hz.is_some() {
            (Some(false), "timing")
        } else {
            (None, "unknown")
        }
    }
}
/// Whether the display says it takes HDR10: ST 2084 among the EOTFs of its HDR static metadata
/// data block (CTA-861.3: extended tag 6 of a CTA-861 extension, bit 2 of the byte after it).
/// The answer for a monitor that is connected but switched off, which Windows does not give.
pub fn declares_hdr10(bytes: &[u8]) -> bool {
    if bytes.len() < 256 {
        return false;
    }
    bytes[128..]
        .as_chunks::<128>()
        .0
        .iter()
        .take(usize::from(bytes[126]))
        .filter(|block| block[0] == 2)
        .any(|block| {
            // The data blocks end where the detailed timings start; 0 is a block without either.
            let end = usize::from(block[2]).min(127);
            let mut at = 4;
            while at < end {
                let length = usize::from(block[at] & 0x1f);
                let Some(data) = block
                    .get(at + 1..at + 1 + length)
                    .filter(|_| at + length < end)
                else {
                    return false;
                };
                if block[at] >> 5 == 7 && data.len() >= 2 && data[0] == 6 {
                    return data[1] & 4 != 0;
                }
                at += 1 + length;
            }
            false
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    /// A VESA E-EDID 1.4 Table 3.25 Range Limits descriptor at `base`: tag,
    /// offset flags, min/max vertical, min/max horizontal, max pixel clock.
    fn range_limits(base: &mut [u8], flags: u8, min_v: u8, max_v: u8, min_h: u8, max_px_clk: u8) {
        base[3] = 0xfd;
        base[4] = flags;
        base[5] = min_v;
        base[6] = max_v;
        base[7] = min_h;
        base[8] = 90;
        base[9] = max_px_clk;
        base[10] = 0x01;
    }

    #[test]
    fn detailed_1080p60_and_vertical_range_use_the_retained_tolerance() {
        let mut bytes = vec![0; 128];
        bytes[54..72].copy_from_slice(&[
            2, 58, 128, 24, 113, 56, 45, 64, 88, 44, 69, 0, 0, 0, 0, 0, 0, 0,
        ]);
        // Second descriptor (offset 72): Range Limits per VESA E-EDID 1.4 Table 3.25.
        range_limits(&mut bytes[72..90], 0, 50, 120, 30, 60);
        let info = Refresh::parse(&bytes);
        assert!((info.max_timing_hz.unwrap() - 60.0).abs() < 0.01);
        assert_eq!(info.min_vertical_hz, Some(50));
        assert_eq!(info.max_vertical_hz, Some(120));
        assert_eq!(info.support(120), (Some(true), "range"));
        assert_eq!(info.support(180), (Some(false), "range"));
        assert_eq!(Refresh::parse(&[]).support(120), (None, "unknown"));
        for length in 0..256 {
            let _ = Refresh::parse(&vec![0x02; length]);
        }
    }

    #[test]
    fn edid_14_vertical_rate_offset_supports_360hz_and_480hz_monitors() {
        for (raw, expected) in [(105u8, 360u32), (225, 480)] {
            let mut bytes = vec![0; 128];
            // Bits 1:0 of byte 4 (`0x02`) add 255 Hz to the max vertical rate (byte 6);
            // byte 5 is the min vertical rate, byte 7 the min horizontal.
            range_limits(&mut bytes[54..72], 0x02, 30, raw, 25, 60);
            let info = Refresh::parse(&bytes);
            assert_eq!(info.min_vertical_hz, Some(30));
            assert_eq!(info.max_vertical_hz, Some(expected));
            assert_eq!(info.support(expected), (Some(true), "range"));
            assert_eq!(info.support(288), (Some(true), "range"));
            assert_eq!(info.support(expected + 60), (Some(false), "range"));
        }
    }

    #[test]
    fn vesa_14_range_limits_parses_144hz_without_pixel_clock_bit_leak_and_supports_min_offset() {
        // Real 48..144 Hz display with 350 MHz max pixel clock (d[9] = 35 = 0x23, bit 1 set)
        // and no vertical rate offsets (d[4] = 0x00).
        let mut bytes = vec![0; 128];
        range_limits(&mut bytes[54..72], 0x00, 48, 144, 30, 35);
        let info = Refresh::parse(&bytes);
        assert_eq!(info.min_vertical_hz, Some(48));
        assert_eq!(info.max_vertical_hz, Some(144));
        assert_eq!(info.support(144), (Some(true), "range"));
        assert_eq!(info.support(240), (Some(false), "range"));

        // 48..144 Hz with 600 MHz pixel clock (d[9] = 60, bit 1 clear) must not cap to 48 Hz.
        range_limits(&mut bytes[54..72], 0x00, 48, 144, 30, 60);
        let info = Refresh::parse(&bytes);
        assert_eq!(info.min_vertical_hz, Some(48));
        assert_eq!(info.max_vertical_hz, Some(144));

        // Vertical offset 0b11 (0x03) adds 255 Hz to both min and max vertical rates.
        range_limits(&mut bytes[54..72], 0x03, 5, 105, 30, 60);
        let info = Refresh::parse(&bytes);
        assert_eq!(info.min_vertical_hz, Some(260));
        assert_eq!(info.max_vertical_hz, Some(360));

        // Horizontal offset bits (bits 3:2) must not trigger min vertical offset.
        range_limits(&mut bytes[54..72], 0x0E, 48, 105, 30, 60);
        let info = Refresh::parse(&bytes);
        assert_eq!(info.min_vertical_hz, Some(48));
        assert_eq!(info.max_vertical_hz, Some(360));
    }

    #[test]
    fn cta_extension_data_blocks_are_walked_before_the_detailed_timings() {
        let mut bytes = vec![0u8; 256];
        bytes[126] = 1;
        // CTA-861.3 extension: header, one tagged data block, then a DTD.
        bytes[128] = 2;
        bytes[129] = 3;
        bytes[130] = 4 + 4; // DTD offset: header plus one 4-byte data block.
        bytes[131] = 0;
        bytes[132..136].copy_from_slice(&[0xe3, 0x05, 0x80, 0x00]);
        bytes[136..154].copy_from_slice(&[
            2, 58, 128, 24, 113, 56, 45, 64, 88, 44, 69, 0, 0, 0, 0, 0, 0, 0,
        ]);
        let info = Refresh::parse(&bytes);
        assert!((info.max_timing_hz.unwrap() - 60.0).abs() < 0.01);
        // A malformed data-block length stops the walk without a panic and
        // without inventing a timing from the tagged bytes.
        bytes[132] = 0xe0; // tag 7, length 0
        let info = Refresh::parse(&bytes);
        assert!((info.max_timing_hz.unwrap() - 60.0).abs() < 0.01);
    }

    #[test]
    fn hdr10_is_read_from_the_static_metadata_block() {
        // One CTA extension: a video block of two modes, then the HDR static metadata block.
        let with = |eotfs: u8| {
            let mut edid = vec![0u8; 256];
            edid[126] = 1;
            edid[128..130].copy_from_slice(&[2, 3]);
            let blocks = [0x42, 0x61, 0x5f, 0xe3, 0x06, eotfs, 0x01];
            edid[132..132 + blocks.len()].copy_from_slice(&blocks);
            edid[130] = 4 + blocks.len() as u8;
            edid
        };
        assert!(declares_hdr10(&with(0b0101)));
        assert!(declares_hdr10(&with(0b1101)));
        assert!(!declares_hdr10(&with(0b0001)), "SDR only");
        assert!(!declares_hdr10(&with(0b1001)), "HLG only");
        assert!(!declares_hdr10(&[]));
        assert!(!declares_hdr10(&with(0b0101)[..255]));
        let mut none = with(0b0101);
        none[126] = 0;
        assert!(!declares_hdr10(&none), "the extension is not counted");
        // A block longer than the room for it is no block.
        let mut broken = with(0b0101);
        broken[132] = 0x5f;
        assert!(!declares_hdr10(&broken));
        // Any bytes: no panic.
        let mut seed = 1u32;
        for _ in 0..2000 {
            let bytes: Vec<u8> = (0..384)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            declares_hdr10(&bytes);
        }
    }
}
