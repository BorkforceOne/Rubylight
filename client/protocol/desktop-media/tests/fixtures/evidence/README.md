# Native decoder loss evidence

Small 60-picture, 256x144 clips with three IDRs (pictures 0, 20 and 40) for the loss patterns in
`docs/designs/30-native-desktop-decoders.md`, plus the Intel Quick Sync recording used by the
client-view tests. Every clip has a known software-decode checksum in `checksums.json`; the
`evidence_clip_checksums_match_software_decode` unit test checks them against FFmpeg's software
decoder without a GPU.

| Clip | Encoder | Origin |
| --- | --- | --- |
| `h264-amf.mp4` | AMD AMF (`h264_amf`) | Radeon RX 7900 XT (Windows gaming PC), FFmpeg |
| `hevc-amf.mp4` | AMD AMF (`hevc_amf`) | Radeon RX 7900 XT (Windows gaming PC), FFmpeg |
| `h264-x264.mp4`, `hevc-x265.mp4` | libx264 / libx265 | the libraries of the host's software encoder; generated on CachyOS Linux |
| `h264-slices.mp4` | libx264 | 4 slices per picture, for damaged-slice checks |
| `hevc-qsv.mp4` | Intel Quick Sync | `rust/core/media-policy/src/bitstream/fixtures/intel-hevc-repair.bin` (UHD Graphics Gen 9.5 recording), remuxed with `-c copy` |

`generate.py --write` regenerates the portable x264/x265 and four-slice clips, remuxes the Quick
Sync recording and writes `checksums.json`; `--amf` also runs `h264_amf`/`hevc_amf` where an AMD
AMF runtime is present. The exact FFmpeg commands are in the script. No encoder rewrites or synthetic header edits
were made for these clips; the Quick Sync recording retains its original headers, including the
lost pictures in its reference set. No NVIDIA recording exists in the repository, so no NVENC clip
is included or claimed.

The VA-API loss tests in `stream/pipeline/vaapi_submit_tests.rs` use these clips without a file
system path: `vaapi_loss_patterns_h264_and_hevc_match_software` checks a lost P picture held to
the next IDR, bursts of 5 and 30 pictures, two bursts 100 ms apart, a lost first picture, a lost
second IDR and the last picture before an IDR; `vaapi_hevc_quick_sync_repair_after_lost_pictures_matches_software`
drops pictures 27-30 of the Quick Sync recording and checks its repair at 31; and
`vaapi_three_losses_within_ten_seconds_fall_back_to_ffmpeg_once` drives the three-loss fallback,
and `vaapi_fallback_keeps_a_new_decoder_on_ffmpeg` checks that a fresh Automatic decoder stays on
FFmpeg without repeating the notice. Every shown picture is compared sample for sample with
FFmpeg's software decode of the full clip, matching by source frame number.
`vaapi_damaged_frames_do_not_panic_or_show_wrong_pictures` feeds a truncated picture and pictures
missing the first, a middle or the last of four slices. `vaapi_built_in_check_clips_match_software_on_real_hardware`
runs Automatic's built-in clip checks on the real device. The commands are:

```
python3 tools/dev.py cargo --client -- test -p nightjar-desktop-media --lib --locked -- --ignored --exact --nocapture vaapi_loss_patterns_h264_and_hevc_match_software
python3 tools/dev.py cargo --client -- test -p nightjar-desktop-media --lib --locked -- --ignored --exact --nocapture vaapi_hevc_quick_sync_repair_after_lost_pictures_matches_software
python3 tools/dev.py cargo --client -- test -p nightjar-desktop-media --lib --locked -- --ignored --exact --nocapture vaapi_three_losses_within_ten_seconds_fall_back_to_ffmpeg_once
python3 tools/dev.py cargo --client -- test -p nightjar-desktop-media --lib --locked -- --ignored --exact --nocapture vaapi_fallback_keeps_a_new_decoder_on_ffmpeg
python3 tools/dev.py cargo --client -- test -p nightjar-desktop-media --lib --locked -- --ignored --exact --nocapture vaapi_damaged_frames_do_not_panic_or_show_wrong_pictures
python3 tools/dev.py cargo --client -- test -p nightjar-desktop-media --lib --locked -- --ignored --exact --nocapture vaapi_built_in_check_clips_match_software_on_real_hardware
```

Not yet covered by this suite: size changes mid-stream; a pending repair when the size changes;
the presenter holding every surface; reconnect during a loss; and a long live stream with shaped
random loss. Those remain to be run and recorded before a driver family can be claimed proven. The
evidence here is for the configuration tested, not every GPU with the same driver name.
