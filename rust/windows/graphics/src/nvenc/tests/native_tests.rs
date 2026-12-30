//! Hardware-gated (`#[ignore]`) NVENC native decode and 4:4:4 chroma tests.

use super::hdr_tests::check_decoded_hdr_metadata;
use super::*;

// libaom can decode AV1 while omitting both static HDR fields from
// AVFrame side data. dav1d exposes them, including changes at later IDRs.
fn probe_decoder(av1: bool) -> &'static [&'static str] {
    if av1 { &["-codec:v", "libdav1d"] } else { &[] }
}

#[test]
fn av1_probe_uses_a_decoder_that_reports_static_hdr() {
    assert_eq!(probe_decoder(true), ["-codec:v", "libdav1d"]);
    assert!(probe_decoder(false).is_empty());
}

#[test]
#[ignore = "requires explicitly selected NVIDIA hardware and independent FFmpeg decoding"]
fn native_nvenc_loss_recovery_and_444_hdr_decode() -> Result<()> {
    use std::os::windows::process::CommandExt;
    if std::env::var("BUTTERPOLLO_TEST_NVENC").as_deref() != Ok("1") {
        bail!("set BUTTERPOLLO_TEST_NVENC=1 on an NVIDIA test machine");
    }
    let decoder =
        std::env::var_os("BUTTERPOLLO_TEST_FFMPEG").context("set BUTTERPOLLO_TEST_FFMPEG")?;
    let report = std::path::PathBuf::from(
        std::env::var_os("BUTTERPOLLO_TEST_NVENC_REPORT")
            .context("set BUTTERPOLLO_TEST_NVENC_REPORT")?,
    );
    let directory = report
        .parent()
        .context("report requires a parent directory")?;
    std::fs::create_dir_all(directory)?;
    let _com = crate::capture::ComGuard::new()?;
    let gpu = Device::new(&std::env::var("BUTTERPOLLO_TEST_NVENC_DISPLAY").unwrap_or_default())?;
    if !gpu.display.adapter.to_ascii_lowercase().contains("nvidia") {
        bail!("select an NVIDIA-attached output with BUTTERPOLLO_TEST_NVENC_DISPLAY");
    }
    let cases =
        std::env::var("BUTTERPOLLO_TEST_NVENC_CASES").unwrap_or_else(|_| "h264,hevc-hdr".into());
    let mut reports = Vec::new();
    for name in cases.split(',').map(str::trim) {
        let (codec, hdr, yuv444) = match name {
            "h264" => (0, false, false),
            "hevc-hdr" => (1, true, false),
            "av1-hdr" => (2, true, false),
            // Native 4:4:4: AYUV for 8-bit, the CUDA copy for 10-bit. AV1
            // 4:4:4 is refused (`refuse_native_444`).
            "h264-444" => (0, false, true),
            "hevc-444" => (1, false, true),
            "hevc-444-hdr" => (1, true, true),
            _ => bail!("unknown NVIDIA test case {name}"),
        };
        let config = Negotiated {
            width: 640,
            height: 480,
            codec,
            hdr,
            yuv444,
            bitrate_kbps: 20000,
            ..Default::default()
        };
        let mut encoder = Encoder::new_device_options(&config, gpu.clone(), &Config::default())?;
        let metadata_embedded = hdr && encoder.session.api >= ApiVersion(13, 0);
        let first_metadata = butterpollo_media_policy::hdr::Metadata {
            minimum: 20,
            max_cll: 900,
            max_fall: 400,
            ..Default::default()
        };
        let second_metadata = butterpollo_media_policy::hdr::Metadata {
            maximum_nits: 1400,
            minimum: 10,
            max_cll: 1300,
            max_fall: 800,
            ..first_metadata
        };
        encoder.set_hdr_metadata(first_metadata);
        let supported = encoder.supports_invalidation();
        let mut packets = Vec::new();
        for frame in 1..=64 {
            if frame == 40 {
                encoder.set_hdr_metadata(second_metadata);
            }
            if supported && matches!(frame, 7 | 19) {
                assert!(encoder.invalidate_ref_frames(frame - 2, frame - 1));
            }
            let stride = if hdr { 640 * 8 } else { 640 * 4 };
            let mut image = Image {
                width: 640,
                height: 480,
                stride,
                bytes: vec![0; stride * 480],
                pixel: if hdr { Pixel::RgbaF16 } else { Pixel::Bgra8 },
                captured: Instant::now(),
            };
            for (index, pixel) in image
                .bytes
                .chunks_exact_mut(if hdr { 8 } else { 4 })
                .enumerate()
            {
                if hdr {
                    for channel in 0..3 {
                        let value =
                            ((index / 640 + frame as usize * 3 + channel * 11) % 127) as f32 / 10.;
                        pixel[channel * 2..channel * 2 + 2]
                            .copy_from_slice(&half::f16::from_f32(value).to_bits().to_le_bytes());
                    }
                    pixel[6..].copy_from_slice(&half::f16::ONE.to_bits().to_le_bytes());
                } else {
                    pixel.copy_from_slice(&[
                        (index / 640) as u8,
                        (index + frame as usize * 3) as u8,
                        frame as u8,
                        255,
                    ]);
                }
            }
            packets.extend(encoder.encode(
                &image,
                frame == 1,
                if frame >= 33 { 25000 } else { 20000 },
            )?);
            let deadline = Instant::now() + Duration::from_secs(2);
            while encoder.pending() {
                packets.extend(encoder.poll()?);
                if Instant::now() >= deadline {
                    bail!("NVIDIA output fixture timed out");
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(packets.len(), frame as usize);
        }
        if supported {
            assert!(packets[6].after_invalidation);
            assert!(packets[18].after_invalidation);
        }
        let format = match codec {
            0 => "h264",
            1 => "hevc",
            _ => "obu",
        };
        let path = directory.join(format!("nvenc-{}-{name}.{format}", std::process::id()));
        let bytes: Vec<_> = packets
            .iter()
            .enumerate()
            .filter(|(index, _)| !supported || !matches!(*index, 4 | 5 | 16 | 17))
            .flat_map(|(_, packet)| packet.bytes.iter().copied())
            .collect();
        std::fs::write(&path, bytes)?;
        let ffprobe = std::env::var_os("BUTTERPOLLO_TEST_FFPROBE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(&decoder).with_file_name("ffprobe.exe"));
        let probe = std::process::Command::new(ffprobe)
            .args(probe_decoder(codec == 2))
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_frames",
                "-show_entries",
                "stream=codec_name,width,height,pix_fmt,color_transfer,color_primaries,color_space:frame=key_frame:frame_side_data",
                "-of",
                "json",
            ])
            .arg(&path)
            .creation_flags(0x08000000)
            .output()?;
        assert!(
            probe.status.success() && probe.stderr.is_empty(),
            "{name}: ffprobe failed (AV1 requires libdav1d): {}",
            String::from_utf8_lossy(&probe.stderr)
        );
        let info: serde_json::Value = serde_json::from_slice(&probe.stdout)?;
        let stream = &info["streams"][0];
        assert_eq!(stream["width"], 640);
        assert_eq!(stream["height"], 480);
        assert_eq!(
            stream["codec_name"],
            match codec {
                0 => "h264",
                1 => "hevc",
                _ => "av1",
            }
        );
        assert_eq!(
            stream["pix_fmt"],
            match (yuv444, hdr) {
                (false, false) => "yuv420p",
                (false, true) => "yuv420p10le",
                (true, false) => "yuv444p",
                (true, true) => "yuv444p10le",
            }
        );
        if hdr {
            assert_eq!(stream["color_transfer"], "smpte2084");
            assert_eq!(stream["color_primaries"], "bt2020");
            assert_eq!(stream["color_space"], "bt2020nc");
        }
        if metadata_embedded {
            assert!(
                packets[39].idr,
                "{name}: metadata change did not request a keyframe"
            );
            let frames = info["frames"]
                .as_array()
                .with_context(|| format!("{name}: ffprobe returned no decoded frames"))?;
            let describe = |index: usize, frame: &serde_json::Value| -> String {
                let types: Vec<&str> = frame["side_data_list"]
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .filter_map(|item| item["side_data_type"].as_str())
                            .collect()
                    })
                    .unwrap_or_default();
                format!(
                    "{name}: frame {index} (key_frame={}, side_data={types:?})",
                    frame["key_frame"]
                )
            };
            let first = frames
                .first()
                .with_context(|| format!("{name}: no first decoded frame"))?;
            assert_eq!(
                first["key_frame"].as_u64(),
                Some(1),
                "{}: expected initial keyframe",
                describe(0, first)
            );
            check_decoded_hdr_metadata(first, first_metadata, codec)
                .with_context(|| describe(0, first))?;
            // Four packets (indices 4, 5, 16, 17) are dropped ahead of packet 39
            // when native RFI is supported, shifting the metadata-change keyframe
            // from decoded frame 39 to decoded frame 35.
            let second_idr_idx = if supported { 35 } else { 39 };
            let second_idr = frames.get(second_idr_idx).with_context(|| {
                format!(
                    "{name}: missing metadata-change keyframe at decoded index {second_idr_idx} (total frames={})",
                    frames.len()
                )
            })?;
            assert_eq!(
                second_idr["key_frame"].as_u64(),
                Some(1),
                "{}: expected keyframe at metadata change",
                describe(second_idr_idx, second_idr)
            );
            check_decoded_hdr_metadata(second_idr, second_metadata, codec)
                .with_context(|| describe(second_idr_idx, second_idr))?;
            // Static HDR10 SEI/OBU metadata is emitted on keyframes; if the codec
            // or decoder also carries/propagates static metadata onto the final
            // non-keyframe, verify it reflects `second_metadata` (never stale).
            let last_idx = frames.len() - 1;
            let last = &frames[last_idx];
            let last_has_static = last["side_data_list"].as_array().is_some_and(|list| {
                list.iter().any(|item| {
                    matches!(
                        item["side_data_type"].as_str(),
                        Some("Mastering display metadata" | "Content light level metadata")
                    )
                })
            });
            if last_has_static || last["key_frame"].as_u64() == Some(1) {
                check_decoded_hdr_metadata(last, second_metadata, codec)
                    .with_context(|| describe(last_idx, last))?;
            }
        }
        let output = std::process::Command::new(&decoder)
            .args([
                "-hide_banner",
                "-nostdin",
                "-v",
                "error",
                "-xerror",
                "-err_detect",
                "explode",
                "-f",
                format,
                "-i",
            ])
            .arg(&path)
            .args([
                "-an",
                "-progress",
                "pipe:1",
                "-nostats",
                "-fps_mode",
                "passthrough",
                "-f",
                "null",
                "-",
            ])
            .creation_flags(0x08000000)
            .output()?;
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let decoded = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix("frame=")?.trim().parse::<u32>().ok())
            .next_back()
            .context("decoder reported no frames")?;
        assert_eq!(decoded, if supported { 60 } else { 64 });
        reports.push(serde_json::json!({"case":name,"codec":codec,"hdr":hdr,"yuv444":yuv444,"decoded":decoded,
            "native_rfi":supported,"recovery_frames":packets.iter().filter(|p|p.after_invalidation).count(),"bitrate_reconfigured":true,
            "hdr_metadata_before_and_after_change_verified":metadata_embedded}));
    }
    std::fs::write(report, serde_json::to_vec_pretty(&reports)?)?;
    Ok(())
}
/// Native 4:4:4 end to end on an RTX card: a one-pixel red and blue
/// checkerboard, encoded through the real conversion and session and decoded
/// by FFmpeg, keeps its chroma at full resolution. 4:2:0 would average each
/// pair to the same chroma, so the two sites' means would meet.
///
/// Run on an NVIDIA test machine with `BUTTERPOLLO_TEST_NVENC=1`,
/// `BUTTERPOLLO_TEST_FFMPEG` (ffmpeg.exe) and, when NVIDIA does not drive the
/// first output, `BUTTERPOLLO_TEST_NVENC_DISPLAY`. The decoded pictures stay
/// in the temporary folder the failure names.
#[test]
#[ignore = "requires an NVIDIA GPU whose NVENC reports 4:4:4, and FFmpeg"]
fn native_444_keeps_a_one_pixel_chroma_checkerboard() -> Result<()> {
    use std::os::windows::process::CommandExt;
    if std::env::var("BUTTERPOLLO_TEST_NVENC").as_deref() != Ok("1") {
        bail!("set BUTTERPOLLO_TEST_NVENC=1 on an NVIDIA test machine");
    }
    let decoder =
        std::env::var_os("BUTTERPOLLO_TEST_FFMPEG").context("set BUTTERPOLLO_TEST_FFMPEG")?;
    let id = std::process::id();
    let directory = std::env::temp_dir().join(format!("nvenc-444-{id}"));
    std::fs::create_dir_all(&directory)?;
    let _com = crate::capture::ComGuard::new()?;
    let gpu = Device::new(&std::env::var("BUTTERPOLLO_TEST_NVENC_DISPLAY").unwrap_or_default())?;
    if !gpu.display.adapter.to_ascii_lowercase().contains("nvidia") {
        bail!("select an NVIDIA-attached output with BUTTERPOLLO_TEST_NVENC_DISPLAY");
    }
    let (width, height) = (640usize, 480usize);
    for (codec, hdr) in [(0, false), (1, false), (1, true)] {
        let config = Negotiated {
            width: width as u32,
            height: height as u32,
            codec,
            hdr,
            yuv444: true,
            bitrate_kbps: 80_000,
            ..Default::default()
        };
        let mut encoder = Encoder::new_device_options(&config, gpu.clone(), &Config::default())?;
        // Red where x + y is even, blue where it is odd: BGRA8 for SDR, scRGB
        // at 80 nits for HDR.
        let bytes_per_pixel = if hdr { 8 } else { 4 };
        let mut image = Image {
            width: width as u32,
            height: height as u32,
            stride: width * bytes_per_pixel,
            bytes: vec![0; width * height * bytes_per_pixel],
            pixel: if hdr { Pixel::RgbaF16 } else { Pixel::Bgra8 },
            captured: Instant::now(),
        };
        for (index, pixel) in image.bytes.chunks_exact_mut(bytes_per_pixel).enumerate() {
            // 0 red, 1 blue.
            let site = (index % width + index / width) % 2;
            if hdr {
                let rgba: [f32; 4] = [[1., 0., 0., 1.], [0., 0., 1., 1.]][site];
                for (channel, value) in rgba.into_iter().enumerate() {
                    pixel[channel * 2..channel * 2 + 2]
                        .copy_from_slice(&half::f16::from_f32(value).to_bits().to_le_bytes());
                }
            } else {
                pixel.copy_from_slice(&[[0, 0, 255, 255], [255, 0, 0, 255]][site]);
            }
        }
        let mut packets = Vec::new();
        for frame in 0..4 {
            packets.extend(encoder.encode(&image, frame == 0, config.bitrate_kbps)?);
            let deadline = Instant::now() + Duration::from_secs(2);
            while encoder.pending() {
                packets.extend(encoder.poll()?);
                if Instant::now() >= deadline {
                    bail!("NVENC 4:4:4 frame timed out");
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let format = if codec == 0 { "h264" } else { "hevc" };
        let name = format!("{format}-{}", if hdr { "10bit" } else { "8bit" });
        let stream = directory.join(format!("{name}.{format}"));
        let raw = directory.join(format!("{name}.yuv"));
        let bytes: Vec<u8> = packets.iter().flat_map(|p| p.bytes.clone()).collect();
        std::fs::write(&stream, bytes)?;
        let output = std::process::Command::new(&decoder)
            .args([
                "-hide_banner",
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                format,
                "-i",
            ])
            .arg(&stream)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt"])
            .arg(if hdr { "yuv444p10le" } else { "yuv444p" })
            .arg(&raw)
            .creation_flags(0x08000000)
            .output()?;
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let decoded = std::fs::read(&raw)?;
        let sample_bytes = if hdr { 2 } else { 1 };
        let plane = width * height;
        assert_eq!(decoded.len(), plane * 3 * sample_bytes, "{name}: not 4:4:4");
        let sample = |plane_index: usize, x: usize, y: usize| -> f64 {
            let at = (plane_index * plane + y * width + x) * sample_bytes;
            if hdr {
                f64::from(u16::from_le_bytes([decoded[at], decoded[at + 1]])) / 4.
            } else {
                f64::from(decoded[at])
            }
        };
        // Mean chroma of each site over the picture, away from its edges, in
        // 8-bit codes.
        let mut sums = [[0f64; 2]; 2];
        let mut counts = [0f64; 2];
        for y in 8..height - 8 {
            for x in 8..width - 8 {
                let site = (x + y) % 2;
                sums[site][0] += sample(1, x, y);
                sums[site][1] += sample(2, x, y);
                counts[site] += 1.;
            }
        }
        let mean = |site: usize| sums[site].map(|sum| sum / counts[site]);
        let (red, blue) = (mean(0), mean(1));
        // Red has the higher Cr and blue the higher Cb, by over 100 codes in
        // SDR and some 30 in PQ at 80 nits. The sites of a 4:2:0 picture
        // share chroma and would be equal.
        let margin = if hdr { 12. } else { 64. };
        assert!(
            red[1] - blue[1] > margin && blue[0] - red[0] > margin,
            "{name}: chroma did not survive at full resolution (Cb red {:.1} blue {:.1}, Cr red {:.1} blue {:.1}); see {}",
            red[0],
            blue[0],
            red[1],
            blue[1],
            directory.display()
        );
    }
    Ok(())
}

/// Hardware-gated Windows NVIDIA matrix exercising H.264, HEVC 10-bit, AV1
/// (including hardware 8->10-bit SDR NV12 upconversion), D3D11 async vs D3D12
/// compute fences (`max_in_flight = 1` and `2`), split-frame encode, weighted
/// prediction, in-place bitrate step, RFI, and `probe_focus()` using synthetic
/// shared GPU textures only.
///
/// Run on an NVIDIA Windows host (e.g., GCP Windows Server + NVIDIA L4 smoke
/// bench) with `BUTTERPOLLO_TEST_NVENC=1` and optional
/// `BUTTERPOLLO_TEST_NVENC_BENCH_REPORT=<path>` /
/// `BUTTERPOLLO_TEST_NVENC_BENCH_CASES=<csv>`.
#[test]
#[ignore = "requires an NVIDIA Windows GPU (run with BUTTERPOLLO_TEST_NVENC=1)"]
fn native_nvenc_d3d12_fences_split_weighted_and_timing() -> Result<()> {
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    };

    if std::env::var("BUTTERPOLLO_TEST_NVENC").as_deref() != Ok("1") {
        bail!("set BUTTERPOLLO_TEST_NVENC=1 on an NVIDIA test machine");
    }
    let report = std::env::var_os("BUTTERPOLLO_TEST_NVENC_BENCH_REPORT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("nvenc-bench-report.json"));
    if let Some(parent) = report.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _com = crate::capture::ComGuard::new()?;
    let gpu = Device::new(&std::env::var("BUTTERPOLLO_TEST_NVENC_DISPLAY").unwrap_or_default())?;
    if !gpu.display.adapter.to_ascii_lowercase().contains("nvidia") {
        bail!("select an NVIDIA GPU with BUTTERPOLLO_TEST_NVENC_DISPLAY");
    }
    let compute = crate::compute::Compute::for_device(&gpu.device)
        .context("D3D12 compute device unavailable on NVIDIA adapter")?;

    struct BenchCase {
        name: &'static str,
        width: u32,
        height: u32,
        fps: u32,
        codec: u8,
        hdr: bool,
        sdr_10bit: bool,
        bitrate_kbps: u32,
        d3d12: bool,
        options: &'static str,
    }
    let all_cases = [
        BenchCase {
            name: "h264-1080p-d3d11",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 0,
            hdr: false,
            sdr_10bit: false,
            bitrate_kbps: 25_000,
            d3d12: false,
            options: "",
        },
        BenchCase {
            name: "h264-1080p-d3d12",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 0,
            hdr: false,
            sdr_10bit: false,
            bitrate_kbps: 25_000,
            d3d12: true,
            options: "",
        },
        BenchCase {
            name: "h264-1080p-d3d12-ll",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 0,
            hdr: false,
            sdr_10bit: false,
            bitrate_kbps: 25_000,
            d3d12: true,
            options: "stream_preset = lowest_latency\n",
        },
        BenchCase {
            name: "hevc10-hdr-1080p-d3d11",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 1,
            hdr: true,
            sdr_10bit: false,
            bitrate_kbps: 40_000,
            d3d12: false,
            options: "",
        },
        BenchCase {
            name: "hevc10-hdr-1080p-d3d12",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 1,
            hdr: true,
            sdr_10bit: false,
            bitrate_kbps: 40_000,
            d3d12: true,
            options: "",
        },
        BenchCase {
            name: "hevc10-hdr-4k-d3d12-split-auto",
            width: 3840,
            height: 2160,
            fps: 60,
            codec: 1,
            hdr: true,
            sdr_10bit: false,
            bitrate_kbps: 80_000,
            d3d12: true,
            options: "nvenc_split_encode = auto\n",
        },
        BenchCase {
            name: "hevc10-hdr-4k-d3d12-split-off",
            width: 3840,
            height: 2160,
            fps: 60,
            codec: 1,
            hdr: true,
            sdr_10bit: false,
            bitrate_kbps: 80_000,
            d3d12: true,
            options: "nvenc_split_encode = disabled\n",
        },
        BenchCase {
            name: "hevc10-hdr-4k-d3d12-split-on",
            width: 3840,
            height: 2160,
            fps: 60,
            codec: 1,
            hdr: true,
            sdr_10bit: false,
            bitrate_kbps: 80_000,
            d3d12: true,
            options: "nvenc_split_encode = enabled\n",
        },
        BenchCase {
            name: "hevc-1080p-d3d11-weighted",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 1,
            hdr: false,
            sdr_10bit: false,
            bitrate_kbps: 25_000,
            d3d12: false,
            options: "nvenc_weighted_prediction = true\n",
        },
        BenchCase {
            name: "av1-1080p-d3d12",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 2,
            hdr: false,
            sdr_10bit: false,
            bitrate_kbps: 25_000,
            d3d12: true,
            options: "",
        },
        BenchCase {
            name: "av1-10bit-sdr-1080p-d3d12",
            width: 1920,
            height: 1080,
            fps: 60,
            codec: 2,
            hdr: false,
            sdr_10bit: true,
            bitrate_kbps: 25_000,
            d3d12: true,
            options: "",
        },
        BenchCase {
            name: "av1-hdr-4k-d3d12-split-on",
            width: 3840,
            height: 2160,
            fps: 60,
            codec: 2,
            hdr: true,
            sdr_10bit: false,
            bitrate_kbps: 80_000,
            d3d12: true,
            options: "nvenc_split_encode = enabled\n",
        },
        BenchCase {
            name: "av1-hdr-4k-d3d12-split-off",
            width: 3840,
            height: 2160,
            fps: 60,
            codec: 2,
            hdr: true,
            sdr_10bit: false,
            bitrate_kbps: 80_000,
            d3d12: true,
            options: "nvenc_split_encode = disabled\n",
        },
    ];

    let filter: Option<Vec<String>> = std::env::var("BUTTERPOLLO_TEST_NVENC_BENCH_CASES")
        .ok()
        .map(|csv| {
            csv.split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        });

    let make_scenes = |width: u32, height: u32, hdr: bool| -> Result<Vec<GpuImage>> {
        let mut pool = crate::capture::GpuPool::shared();
        let format = if hdr {
            DXGI_FORMAT_R16G16B16A16_FLOAT
        } else {
            DXGI_FORMAT_B8G8R8A8_UNORM
        };
        let pixel = if hdr { Pixel::RgbaF16 } else { Pixel::Bgra8 };
        let bpp = if hdr { 8usize } else { 4usize };
        let mut scenes = Vec::with_capacity(4);
        for scene in 0..4usize {
            let texture = pool
                .acquire_texture(&gpu, width, height, format)?
                .context("synthetic scene texture")?;
            let mut bytes = vec![0u8; width as usize * height as usize * bpp];
            for y in 0..height as usize {
                let row = y * width as usize * bpp;
                let band = ((y / 16 + scene * 7) & 0xff) as u8;
                for x in 0..width as usize {
                    let at = row + x * bpp;
                    let grad = ((x / 8 + scene * 13) & 0xff) as u8;
                    if hdr {
                        let r = half::f16::from_f32(f32::from(band) / 128.0).to_bits();
                        let g = half::f16::from_f32(f32::from(grad) / 128.0).to_bits();
                        let b = half::f16::from_f32(0.5).to_bits();
                        let a = half::f16::ONE.to_bits();
                        bytes[at..at + 2].copy_from_slice(&r.to_le_bytes());
                        bytes[at + 2..at + 4].copy_from_slice(&g.to_le_bytes());
                        bytes[at + 4..at + 6].copy_from_slice(&b.to_le_bytes());
                        bytes[at + 6..at + 8].copy_from_slice(&a.to_le_bytes());
                    } else {
                        bytes[at..at + 4].copy_from_slice(&[grad, band, (band ^ grad), 255]);
                    }
                }
            }
            // SAFETY: `texture` is live on `gpu.device` with `(width, height, format)` and
            // `bytes` holds `height` rows of `width * bpp` bytes.
            unsafe {
                gpu.context.UpdateSubresource(
                    &*texture,
                    0,
                    None,
                    bytes.as_ptr().cast(),
                    width * bpp as u32,
                    0,
                );
            }
            scenes.push(GpuImage::from_texture(
                gpu.clone(),
                texture,
                width,
                height,
                pixel,
                None,
            ));
        }
        crate::gpu_color::finished(&gpu, Duration::from_secs(5))?;
        Ok(scenes)
    };

    let mut scene_cache: std::collections::HashMap<(u32, u32, bool), Vec<GpuImage>> =
        std::collections::HashMap::new();
    let mut results = Vec::new();
    const WARMUP: usize = 10;
    const TOTAL: usize = 60;

    for case in &all_cases {
        if let Some(wanted) = &filter
            && !wanted.iter().any(|name| name == case.name)
        {
            continue;
        }
        let scenes = match scene_cache.entry((case.width, case.height, case.hdr)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(make_scenes(case.width, case.height, case.hdr)?)
            }
        };
        let stream = Negotiated {
            width: case.width,
            height: case.height,
            fps: case.fps,
            codec: case.codec,
            hdr: case.hdr,
            sdr_10bit: case.sdr_10bit,
            bitrate_kbps: case.bitrate_kbps,
            ..Default::default()
        };
        let options = Config::parse(case.options)?;
        let warnings: Arc<dyn Warnings> =
            Arc::new(butterpollo_media_policy::RecordedWarnings::default());
        let mut encoder = Encoder::new_gpu(
            &stream,
            gpu.clone(),
            &options,
            &warnings,
            case.d3d12.then(|| compute.clone()),
        )?;
        assert_eq!(
            encoder.converts_on_compute(),
            case.d3d12,
            "{}: compute path mismatch",
            case.name
        );
        let engines = encoder
            .session
            .cap(_NV_ENC_CAPS_NV_ENC_CAPS_NUM_ENCODER_ENGINES)
            .unwrap_or(1);
        let split_mode = encoder.session.initialize.splitEncodeMode();
        let weighted = encoder.session.initialize.enableWeightedPrediction() != 0;
        let av1_nv12 = encoder.session.av1_nv12.is_some();
        if case.name == "av1-10bit-sdr-1080p-d3d12" && encoder.session.api.modern_depth() {
            assert!(
                av1_nv12,
                "AV1 10-bit SDR on API 12.2+ should use NV12 HW 8->10 upconversion"
            );
        }
        if case.name == "hevc-1080p-d3d11-weighted"
            && weighted
            && encoder.session.api.modern_depth()
        {
            assert_eq!(split_mode, SPLIT_DISABLED);
        }

        struct BenchStats {
            submitted_at: VecDeque<(usize, Instant)>,
            latencies_ms: Vec<f64>,
            total_bytes: usize,
            frames_out: usize,
        }
        impl BenchStats {
            fn record(&mut self, packets: Vec<Encoded>) {
                for pkt in packets {
                    let Some((idx, start)) = self.submitted_at.pop_front() else {
                        continue;
                    };
                    let ms = pkt
                        .ready_at
                        .unwrap_or_else(Instant::now)
                        .saturating_duration_since(start)
                        .as_secs_f64()
                        * 1e3;
                    if idx >= WARMUP {
                        self.latencies_ms.push(ms);
                        self.total_bytes += pkt.bytes.len();
                    }
                    self.frames_out += 1;
                }
            }
        }
        let drain_until = |encoder: &mut Encoder,
                           stats: &mut BenchStats,
                           target_backlog: usize,
                           context_label: &str|
         -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(3);
            while encoder.backlog() > target_backlog || (target_backlog == 0 && encoder.pending()) {
                stats.record(encoder.poll()?);
                if encoder.backlog() <= target_backlog && (target_backlog > 0 || !encoder.pending())
                {
                    break;
                }
                if Instant::now() >= deadline {
                    bail!("{}: {context_label} timed out", case.name);
                }
                crate::timing::wait(Duration::from_micros(200));
            }
            Ok(())
        };

        let mut stats = BenchStats {
            submitted_at: VecDeque::new(),
            latencies_ms: Vec::with_capacity(TOTAL - WARMUP),
            total_bytes: 0,
            frames_out: 0,
        };
        let mut rfi_applied = false;
        let rfi_supported = encoder.supports_invalidation();

        let overlap = encoder.backlog_limit().saturating_sub(1);
        for frame in 0..TOTAL {
            if frame == 40 && rfi_supported {
                rfi_applied = encoder.invalidate_ref_frames((frame - 2) as u64, (frame - 1) as u64);
            }
            let rate = if frame >= 30 {
                case.bitrate_kbps + case.bitrate_kbps / 4
            } else {
                case.bitrate_kbps
            };
            let t0 = Instant::now();
            stats.submitted_at.push_back((frame, t0));
            let returned = encoder.encode_gpu(&scenes[frame % scenes.len()], frame == 0, rate)?;
            stats.record(returned);
            drain_until(&mut encoder, &mut stats, overlap, "frame")?;
        }
        drain_until(&mut encoder, &mut stats, 0, "final drain")?;
        assert_eq!(
            stats.frames_out, TOTAL,
            "{}: frame count mismatch",
            case.name
        );
        assert!(
            !encoder.compute_fell_back(),
            "{}: unexpected D3D12->D3D11 demotion",
            case.name
        );
        stats.latencies_ms.sort_by(f64::total_cmp);
        let pct = |p: usize| -> f64 {
            let idx = ((stats.latencies_ms.len().saturating_sub(1)) * p) / 100;
            (stats.latencies_ms[idx] * 100.0).round() / 100.0
        };
        let ring = encoder.session.d3d12_ring_stats();
        results.push(serde_json::json!({
            "case": case.name,
            "api": format!("{}.{}", encoder.session.api.0, encoder.session.api.1),
            "engines": engines,
            "d3d12": encoder.converts_on_compute(),
            "d3d12_max_in_flight": encoder.session.d3d12_max_in_flight(),
            "d3d12_ring_hits": ring.map(|r| r.ring_hits),
            "d3d12_registrations": ring.map(|r| r.registrations),
            "split_mode": split_mode,
            "weighted_prediction": weighted,
            "av1_hw_8_to_10_nv12": av1_nv12,
            "rfi_supported": rfi_supported,
            "rfi_applied": rfi_applied,
            "p50_ms": pct(50),
            "p95_ms": pct(95),
            "p99_ms": pct(99),
            "avg_bytes": stats.total_bytes / stats.latencies_ms.len().max(1),
            "demoted": encoder.compute_fell_back(),
        }));
    }

    // Run encoder focus probe on 1080p HEVC to verify qp_map + block_stats on L4.
    let focus_stream = Negotiated {
        width: 1920,
        height: 1080,
        fps: 60,
        codec: 1,
        bitrate_kbps: 25_000,
        ..Default::default()
    };
    let mut focus_encoder =
        Encoder::new_device_options(&focus_stream, gpu.clone(), &Config::default())?;
    let focus_probe = focus_encoder.probe_focus()?;

    let payload = serde_json::json!({
        "adapter": gpu.display.adapter,
        "cases": results,
        "hevc_focus_probe": format!("{focus_probe:?}"),
    });
    std::fs::write(&report, serde_json::to_vec_pretty(&payload)?)?;
    Ok(())
}
