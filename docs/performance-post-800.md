# Profiling after 8.0.0

[Performance and validation](performance.md) · [Building and testing](building.md)

The starting revision for this pass was `d72502478a`. The largest improvement was in Nightjar's native AV1 parser. A tile group used to cost more to parse as its compressed image grew. The parser now reads tile sizes and skips payloads by checked offsets. The time saved depends on the number of bytes and tiles. Most of the time in a full software decode is spent elsewhere.

## What the measurements show

These release measurements compare separate stages. The native parser, hardware pipeline and software receiver use different paths. Their savings cannot be added together.

| Workload | Starting revision | Changed build | Unit of work |
| --- | ---: | ---: | --- |
| AV1, 4×2 tiles, 10-bit | 89.16 µs | 1.87 µs | Parse one picture in a generated 1080p clip |
| AV1, bundled 8-bit | 2.17 µs | 1.82 µs | Parse one picture |
| AV1, bundled Main 10-bit | 1.73 µs | 1.47 µs | Parse one picture, counting hidden and repeated pictures |
| AV1, D3D12 8-bit | 4.502 ms | 4.095 ms | Decode and copy per displayed output at depth three |
| AV1, D3D12 10-bit | 3.978 ms | 3.610 ms | Same pipeline with P010 output |
| HDR statistics, 1,024 occupied bins | 34.93 µs | 2.53 µs | One histogram |
| Dolby Vision 10.1 | 1.82 µs | 0.48 µs | One changing measurement and RPU, periodic refresh |
| DVR, H.264 / HEVC | 446 / 417 µs | 32 / 36 µs | One 24-frame fragment, counting sink |
| DVR, AV1 | 989 ns | 646 ns | One 24-frame fragment, counting sink |
| GF16, encrypted 1 MiB | 260.60 µs | 211.78 µs | Packetize one frame on a Ryzen 7 8845HS with GFNI |
| GF16, encrypted 1 MiB | 184.24 µs | 185.90 µs | Same workload on a Ryzen 7 5800X3D without GFNI |
| AV1, loopback at 1080p60 | 10.812 ms | 10.785 ms | Median of four run medians, RTP timestamp to estimated end of software decode |

**CPU probes.** On a Ryzen 7 H 255 running CachyOS Linux, the offline comparison compiled the production modules with Rust 1.98.1 at optimization level 3 and pinned measurement to one logical CPU. The values above are medians over 11 alternating pairs. Allocation counters ran separately. The multi-tile input was 24 frames of 1080p120 `testsrc2`, encoded with libaom at CRF 18 and a keyframe interval of 12. All 123 parsed picture records matched across this and four bundled clips. The multi-tile case improved in every pair. The bundled clips each improved in 10 of 11 pairs, with smaller, load-sensitive differences. Allocation calls per picture fell from 14.17 to 2 on the generated clip and from 12.08 to 1 on the bundled 8-bit clip.

The offline HDR, Dolby Vision and DVR timing harnesses are outside this repository. They compile the production modules directly with the CPU settings above. The HDR probes compared 2,780,516 bytes of histogram results and Dolby Vision units. The recorder compared 4,160,370 bytes of complete fragments, including the second AV1 input. Both comparisons were byte-exact. Recorder timing excludes file I/O. A separate Workstation probe in one Windows build compared a full journal lookup to a per-packet recheck. At 128 packets per picture it measured 165 µs and 95 µs per packet, respectively, with a warm temporary journal.

**Hardware.** Both Windows systems ran Windows 11 build 26300. The D3D12 tests used a Ryzen 7 8845HS and Radeon 780M with driver 32.0.32031.5009. The 8-bit and 10-bit AV1 clips each contain 24 displayed 1920×1080 pictures at 60 fps (0.4 seconds). The results pool two series of four runs per revision. Each run takes the median of seven passes over a pre-parsed clip. The pass with readback is excluded. Both plane digests matched at both depths and all eight paired runs improved. The measurement excludes rendering and display latency.

On a Ryzen 7 5800X3D and Radeon RX 7900 XT with driver 32.0.32029.2010, 24 unpaced, five-second AMF trials at 1920×1080 and 20 Mbps completed all 92,301 submissions. Median frame rates for AV1 SDR, AV1 HDR and HEVC HDR differed by less than 0.4%. In a separate test, FFprobe decoded 336 pictures across seven HEVC and AV1 configurations using both conversion paths. The test checks compressed metadata on every picture and a dark-to-bright change. The strict AV1 dimension test still fails on this driver. Both revisions returned identical bytes and metadata, including 1920×1082 for 1920×1080.

**Packets and streams.** The GF16 packet tests used 20% FEC on both Windows 11 systems. All 192 GF16 first-frame fingerprints, lengths and packet counts matched across vector and slab storage and both revisions. On the GFNI machine all 40 paired cases at 32 or more data shards improved. The smallest encrypted case varied in both directions. The fallback CPU showed no reliable gain.

On the same Windows 11 system with the Ryzen 7 5800X3D and RX 7900 XT, eight isolated 24-second AV1 loopback streams compared the builds in four balanced pairs (AB, BA, BA, AB). Each used 1080p60 at 50 Mbps with negotiated GF16 and a Nightjar CLI receiver using FFmpeg and libdav1d. They decoded all 11,421 received pictures. After excluding the first four seconds of each stream, the median of four run medians was 10.812 ms before and 10.785 ms after. The corresponding medians of the four within-run p95 values were 11.579 and 11.558 ms. This is essentially flat. The timing report adds the decode duration to the assembly timestamp. It omits any queue between assembly and submission. This headless test does not measure display latency or exercise the native AV1 parser.

The software HEVC tests used libde265 and the bundled 24-frame, 1920×1080, 60 fps, 8-bit 4:2:0 clip on the Ryzen 7 H 255 running CachyOS Linux. Several trials missed the 60 fps target on both revisions during concurrent builds. With the build lanes idle, all 32 release trials met the target. On four physical cores, the medians were 6.93 and 6.94 ms per frame. On eight cores, they were 4.89 and 4.80 ms. These are medians of eight run medians per revision and core count.

### Shared-baseline AV1 comparison

These eight Windows release trials do **not** establish a latency or smoothness gain for this change alone. They compare `230e666265` (A) with `5a2e7d81f5` (B) on the 5800X3D and RX 7900 XT above. The order was ABBA, then BAAB. Each 24-second WGC stream used AV1 at 1080p60, 50 Mbps, GF16 and motion at the stream rate. Both test clients recorded the actual FFmpeg/libdav1d output timestamp and picture ID with the same external instrumentation. All 11,410 pictures matched the host trace. Excluding the first three seconds of each stream left 9,960 pictures. There was no display timestamp.

| Median of four run percentiles, in ms | A p50 | B p50 | A p95 | B p95 | A p99 | B p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Captured picture's presentation time to decoder output | 7.551 | 7.513 | 8.677 | 8.702 | 9.378 | 9.274 |
| Host claim to decoder output | 7.218 | 7.185 | 8.252 | 8.214 | 8.984 | 8.839 |
| Host claim to encoded picture | 2.249 | 2.246 | 2.322 | 2.319 | 2.352 | 2.351 |
| Encoded picture to last packet sent | 0.040 | 0.039 | 0.058 | 0.056 | 0.072 | 0.069 |

Across all steady intervals, 13 of 4,972 (0.26%) for A and 24 of 4,980 (0.48%) for B exceeded one frame period by more than 3 ms. A repeated picture followed by a skipped picture occurred twice on A and 26 times on B. Trial 3B accounted for 25 of those 26 pairs and all 33 waits over 3 ms between acquisition and the host claiming a picture. The reversed block did not reproduce that cluster. Both blocks are included. Neither build needed another keyframe during the steady portion. These headless measurements end at decoder output and cannot establish what reached the viewer's screen.

### Loss and requested keyframes

Two further ABBA blocks used the same Windows builds, stream settings and receiver clock. The first block dropped all video datagrams for 100 ms at 5, 10, 15 and 20 seconds of each 24-second stream. The sender counted the datagrams as sent. The receiver missed seven wire pictures per outage and decoded all 5,622 pictures it received. The continuous-delivery check failed on all four runs for the expected gaps. No other check failed.

| Recovery at decoder output | A | B |
| --- | ---: | ---: |
| Outages followed by a new picture on the first keyframe | 8 of 8 | 8 of 8 |
| Steady keyframes | 8 | 8 |
| Median gap between distinct pictures across the outage | 159.850 ms | 160.359 ms |
| Longest such gap | 167.350 ms | 167.845 ms |
| Steady output intervals over one period plus 3 ms | 13 of 2,447 | 13 of 2,447 |
| Repeat followed by skip | 1 | 0 |

The gap includes one normal frame period. It spans the last distinct decoded picture before the interruption and the next distinct one. The medians pool eight gaps per build. Recovery was similar on both builds.

In the second block, each 14-second stream requested five keyframes at least 500 ms apart without injecting loss. Each request matched a separate decoded keyframe in its stream. Across all ten requests per build, including those during warm-up, the median and maximum times from request to decoded keyframe were 34.824 and 45.673 ms for A, and 33.730 and 43.930 ms for B.

The host reported a new capture for every request. On A, eight of ten requested keyframes repeated the previous picture's motion barcode and render timestamp. On B, nine of ten did. In all 17 cases the next decoded output showed new motion 1.599 to 3.349 ms later. A successful keyframe request alone does not establish when motion resumed.

Motion was less even for B in this block. After warm-up, A had 14 late intervals out of 1,295 and one repeat followed by a skip. B had 37 out of 1,300 and 32 such pairs. The third run (B) accounted for 29 pairs and 373 waits over 3 ms from acquisition to claim. The other runs had 49, 49 and 45 such waits, respectively. That third run also had the shortest claim-to-output p99 of the four at 11.689 ms. These trials cannot establish a change in display latency.

## How to repeat the checks

Run these commands from the repository root in an idle checkout. Use pinned release builds, the same power mode and the same CPU set for both revisions. Keep the fixtures, benchmark and compiler options identical. Warm the caches, alternate which revision goes first and record individual runs. The ignored tests print their own units and sample counts.

```sh
python3 tools/dev.py cargo --client -- test --locked --release -p nightjar-desktop-media --lib bench_av1_parser -- --ignored --nocapture --test-threads=1
python3 tools/dev.py cargo --client -- test --locked --release -p nightjar-desktop-media --lib bench_sw_ -- --ignored --nocapture --test-threads=1
python3 tools/dev.py cargo -- test --locked --release -p butterpollo-session --lib workstation::access::tests::bench_video_recheck -- --ignored --exact --nocapture --test-threads=1
python3 tools/dev.py cargo -- run --locked --release -p butterpollo-probes --bin butterpollo-video-packet-performance -- --gf16
```

* The parser test counts decoded-order events, including hidden frames and `show_existing_frame`. Its two synthetic 4×2 inputs differ only in tile payload length. The 10-bit fixture has 35 events for 24 displayed pictures.
* The Workstation test compares a full lookup with a picture-scoped recheck in the same build. Both exercise the temporary journal. The result excludes encoding, IPC and the socket write.
* The packet probe compares first-frame SHA-256 values between contiguous and vector storage, then times seven batches of at least 250 ms each. Both GF16 paths use the same backend. Compare the fingerprint, packet count and wire bytes against the other revision too. Omit the argument for the original GF8 vector cases or use `--slab` for the GF8 slab cases. The timings exclude capture, the encoder, pacing and UDP.
* For the loopback row, use isolated release builds, a separate work directory and port, and the [hardware validation procedure](../rust/release/README.md). Run `python rust/release/e2e.py --package <package> --work <isolated-directory> --client <nightjar-cli> --port <isolated-port> --name <run-name> --codec av1 --mode 1920x1080x60 --seconds 24 --skip-first 4 --record --bitrate 50000`. For both builds, set `NIGHTJAR_CLI_GF16=1` on the **test client** before starting to require the GF16 offer. The starting revision needs the same CLI opt-in backported for this comparison. Verify `FEC gf16` in the receiver log. The CLI stops on a missing offer. Unset the variable for its conventional profile. This option leaves the apps and the protocol version unchanged.
* For the shared-baseline trials, use the same isolated loopback command with `--skip-first 3` and `--motion-at-rate`. Only the outage block sets `BUTTERPOLLO_TEST_SEND_OUTAGE=5000:100:air` on the isolated test host. For the separate request block use `--seconds 14 --recovery 5` in place of `--seconds 24 --motion-at-rate`. Match the request to the decoded picture by wire ID in `frames.csv.idr.csv`. The external timing probe samples the Windows performance counter after the decoder returns each picture and before checking the barcode. The stock CLI timing report alone cannot reproduce those output timestamps.
* Use the [hardware validation procedure](../rust/release/README.md) for GPU and live-stream tests. Check the decoder's supported hardware before selecting ignored tests. The D3D12 AV1 pipeline probe checks NV12 and P010 plane digests and measures time per displayed frame with up to three in flight. Its seven whole-clip runs measure pipeline throughput. For latency use the joined timing record and identify the final stage actually observed by the receiver.
* On supported Windows hardware, select `gpu_bench_av1_d3d12_pipeline` in the desktop media library. For AMF, set `BUTTERPOLLO_TEST_FFPROBE` to an independent FFprobe executable and select `changing_pq_metadata_reaches_the_bitstream` and `hlg_and_dolby_vision_8_4_reach_the_bitstream` in `butterpollo-win-graphics`. Run each hardware suite serially and in isolation.

## What changed

The numbers in the first column identify the original profiling candidates. Each row describes the work retained after checking the source and testing the proposed shortcut.

### 1. AV1, HDR and recording

| ID | Outcome |
| --- | --- |
| 1.1 | Parse an AV1 frame header once and walk checked tile ranges in raster order. Reject malformed or incomplete groups and recover on the next valid sequence. |
| 1.2 | Inline the common single-tile case and the bounded axes. Share operating points and build Vulkan and D3D12 arguments in place. Keep large pictures out of small inline containers. |
| 1.3 | Reuse an identical, validated sequence header of at most 512 bytes. Keep a structural preflight to reject excess input before updating parser state. The native parser accepts up to 64 picture starts and 16,384 OBUs per access unit. |
| 1.4 | Lend owned input storage to rav1d and retain its output through FFmpeg buffer references. Copy for unsupported layouts or borrowed input. Release empty metadata on unsuccessful receives. Scope rav1d symbols to the Linux executable so that system FFmpeg can use its own libdav1d. |
| 1.5 | Cache the PQ bin centres and unchanged Dolby Vision units. Reuse bitstream storage and scan static HDR fields together. Keep refresh and scene-cut handling. Preserve the existing ownership boundary when inserting late AMF metadata. |
| 1.6 | Reuse bounded DVR sample ranges for sizing and muxing, coalesce adjacent sized AV1 OBUs and retain a streaming fallback. Share audio bytes, avoid repeated parameter-set extraction and return evicted frames in batches. |

### 2. Workstation, PyroWave and input

| ID | Outcome |
| --- | --- |
| 2.1 | Reuse verified roster comparisons and parsed journal contents for one picture. Reopen and check the journal on every packet. A changed roster, revoked grant or unreadable file still takes effect immediately. |
| 2.2 | Return the post-input workspace check with the worker acknowledgement. An intervening command invalidates that result. Keep the initial focus check and the final permission check. |
| 2.3 | Pass ordered PyroWave chunks together. Validate every VRR record while sampling movement. Retain the complete frame envelope for recovery, missed starts and CPU fallback. |
| 2.4 | Avoid repeated controller removal walks after reconciling the exact active mask. Invalidate this state on identity and policy changes, asynchronous attachment and release. |
| 2.5 | Bound Android Workstation media wipes by the written range. Invalidate cached surfaces on changes and perform full cleanup on loss. Retire video and audio sinks even when refusal arrives partway through a poll burst. |

### 3. Error correction and transport

| ID | Outcome |
| --- | --- |
| 3.1 | Share the Leopard GF16 engine through the optional wire-crate feature. Retain CPU dispatch and the host opt-out. Reuse GF8 repair slices on the client. Discard slower host GF8 tiling and table experiments. |
| 3.2 | Open in-order encrypted GF16 shards in their borrowed receive slots. Future and reordered packets retain owned storage. Reuse checked receive descriptors and reset ancillary lengths on touched slots. |
| 3.3 | Remove a redundant traversal address clear. Keep live peer-table lookups and delivery ordering across rebinds, control packets and teardown. The shortcut for an empty table slowed populated lookups. |
| 3.4 | Skip the empty input poll only when the queue has neither work nor held state. Retain serialization across direct sends, ordering, synchronous failures and fallback. |
| 3.5 | Share packet construction between streamed slabs and the vector API. Reuse HEVC reference lists and scan bounded AVC prefixes. The main slab saving is one backing allocation per block. Small protected slices showed mixed timing. |

### 4. Rendering and colour

| ID | Outcome |
| --- | --- |
| 4.1 | Specialize the Android packed 4:4:4 layout at creation. Keep transfer precision and linear-light interpolation for scaled pictures. |
| 4.2 | Bypass cancelling colour transforms only under matching transfer, scale, tone and fade conditions. Limit the PQ shortcut to a code spread of at most 0.25 to protect saturated near-black values. Keep a neutral P010 ramp and account for half-float quantization in the wide-gamut reference. |
| 4.3 | Use four ordered green gathers for the twelve SGSR taps. Cache unchanged SDL uniforms only after a successful update. |
| 4.4 | Branch on uniform transfer modes in the direct and RTX shaders. Leave per-pixel transfer choices intact. |
| 4.5 | Process adjacent frame-warp thumbnail boxes together and accumulate bounded HUD cell counts. Retain the original point samples, independent channels and edge clipping. Reject slower tree reductions. |
| 4.6 | Skip unused PyroWave texture fetches and repeated HUD checks. Keep the SDL flushes that report render-target errors. Retire a plane pool on a failed reuse signal and prevent retries from reading a returned set. Regenerate and validate SPIR-V, Metal and shader digests together. |
| 4.7 | Share the Android RCAS texture dimensions across five taps, reuse HUD texture storage and retain existing border and precision rules. |
| 4.8 | Clear only touched PyroWave coefficient blocks for sparse pictures. Keep contiguous clearing for dense ones. Expand bitplanes with a small lookup table and use F16C where available. |

### 5. Decoder and host queues

| ID | Outcome |
| --- | --- |
| 5.1 | Split D3D12 decode and copy timelines. Track read dependencies per surface, bound outstanding work and preserve the presenter lease. A failed presenter signal cannot become a wait on an unsignalled value. |
| 5.2 | Share immutable H.264 and HEVC parameter snapshots, use small reference lists and batch VA-API render buffers. Limit each software decoder's planar cache to 16 pictures and 128 MiB of backing buffers. Clear it on flush and shape changes. In-flight frames keep their own references. |
| 5.3 | Arm the transport wake event only for timed waits, retire the duplicate sender queue and skip an unused frame-cap lookup for PyroWave. Keep recovery, wake ordering and the existing NVENC retry interval. |
| 5.4 | Return encoded buffers to the pool after the last WebRTC consumer. Avoid disabled loss simulation work and combine cursor bookkeeping under one lock without reducing cursor sampling frequency. |

### 6. Application and device loops

| ID | Outcome |
| --- | --- |
| 6.1 | Skip steady-state Android pacer sorts only after a full window. Preserve mode changes, metadata ordering and resets. Avoid unchanged thread-hint calls and move steady AAudio gain off the Java copy path. |
| 6.2 | Reuse overlay geometry, avoid idle UI reads and shorten queue locks. Vectorize Workstation pixel conversion on supported x86-64 CPUs. Keep both event pumps and the existing decoder selection. |
| 6.3 | Reuse PCM output storage and rectangular mix coefficients. Drain microphone blocks in slices and erase consumed data. Keep rounding, channel order, resampling, wake behaviour and callback boundaries. |
| 6.4 | Return consumed Workstation video buffers to their connection, use endpoint-specific USB wakes, handle unlink while waiting and batch ready replies. Keep generation checks, transfer ordering and driver lock boundaries. |
| 6.5 | Reuse browser and cursor buffers. Defer matching PNG baseline decoding, order MCP results by exchange, retire cancelled connections and invalidate stale display selections. Preserve capture, permission and transfer limits. |
| 6.6 | Avoid repeated Apple display bridge calls within a frame, move webOS timing sorts outside the lock and reuse timing CSV formatting storage. Keep live display metrics, decoder unload synchronization and the CSV schema. |
