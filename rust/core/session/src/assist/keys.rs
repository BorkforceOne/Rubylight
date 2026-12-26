//! Settings the owner can let an assistant propose, shared with the catalogue build.
/// In the order an assistant reads them.
pub const KEYS: [&str; 20] = [
    "stream_preset",
    "max_bitrate",
    "bitrate_adaptation",
    "packet_pacing",
    "fec_percentage",
    "dscp_tagging",
    "max_stream_resolution",
    "limit_framerate",
    "frame_pacing",
    "phase_lock",
    "minimum_fps_target",
    "capture",
    "virtual_display_refresh",
    "frame_limiter_enable",
    "amd_quality",
    "amd_preanalysis",
    "nvenc_preset",
    "dd_hdr_option",
    "hdr_dynamic_metadata",
    "stream_audio",
];
