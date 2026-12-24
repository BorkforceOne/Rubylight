//! Stream-specific variants of `yuv420_cs` and `pyro_cs` from color.hlsl. Shared by the build
//! script and the converters so the compiled constants agree with the stream at dispatch.

/// One such shader.
pub struct Fixed {
    /// Its name among the precompiled shaders, NUL-terminated.
    pub name: &'static str,
    /// Its three-plane equivalent for the stream kinds measured on Radeon.
    pub pyro_name: &'static str,
    /// `hdr` in color.hlsl: 0 for SDR, 1 for PQ, 2 for HLG.
    pub hdr: u32,
    /// `pixel` in color.hlsl: 0 for BGRA8, 1 for scRGB, 2 for HDR10, 3 for HDR10 in FP16.
    pub pixel: u32,
    /// `toneMap` in color.hlsl; 0 where it changes nothing.
    pub tone_map: u32,
    /// The capture has the stream's size.
    pub native: bool,
}

impl Fixed {
    /// BGRA8 SDR, tone-mapped scRGB, and scRGB or HDR10 to PQ.
    pub fn radeon(&self) -> bool {
        matches!(
            (self.pixel, self.hdr, self.tone_map),
            (0, 0, 0) | (1, 0, 1) | (1 | 2, 1, 0)
        )
    }
}

macro_rules! fixed {
    ($($kind:literal: $hdr:literal $pixel:literal $tone_map:literal,)*) => {
        &[$(
            Fixed {
                name: concat!("yuv420_", $kind, "_cs\0"),
                pyro_name: concat!("pyro_", $kind, "_cs\0"),
                hdr: $hdr,
                pixel: $pixel,
                tone_map: $tone_map,
                native: true,
            },
            Fixed {
                name: concat!("yuv420_", $kind, "_scaled_cs\0"),
                pyro_name: concat!("pyro_", $kind, "_scaled_cs\0"),
                hdr: $hdr,
                pixel: $pixel,
                tone_map: $tone_map,
                native: false,
            },
        )*]
    };
}

/// Every pair of a stream and a capture that a converter accepts.
pub const ALL: &[Fixed] = fixed![
    "sdr_bgra8": 0 0 0,
    "sdr_scrgb": 0 1 0,
    "sdr_scrgb_mapped": 0 1 1,
    "sdr_hdr10_mapped": 0 2 1,
    "sdr_composed_mapped": 0 3 1,
    "pq_bgra8": 1 0 0,
    "pq_scrgb": 1 1 0,
    "pq_hdr10": 1 2 0,
    "pq_composed": 1 3 0,
    "hlg_bgra8": 2 0 0,
    "hlg_scrgb": 2 1 0,
    "hlg_hdr10": 2 2 0,
    "hlg_composed": 2 3 0,
];

/// The shader for the start of a `cbuffer Config` and its `toneMap`, if there is one.
pub fn find(config: &[u32], tone_map: u32) -> Option<&'static Fixed> {
    let &[from_x, from_y, to_x, to_y, pixel, hdr, ..] = config else {
        return None;
    };
    let tone_map = u32::from(hdr == 0 && pixel != 0 && tone_map != 0);
    let native = (from_x, from_y) == (to_x, to_y);
    ALL.iter()
        .find(|f| (f.hdr, f.pixel, f.tone_map, f.native) == (hdr, pixel, tone_map, native))
}
