//! Reproducible CPU cost of frame packetization, FEC and optional encryption.
//! Pass `--slab` to measure the paced sender's pooled slabs, including smaller frames.
//! Pass `--gf16` for the GF(2^16) slab sender, including a 1 MiB picture.
use anyhow::Result;
use butterpollo_crypto::crypto;
use butterpollo_media_policy::fec_gf16::{Gf16Fec, slice_bytes};
use butterpollo_media_policy::packet::{
    PacketSlab, SlabPool, VideoPacketizer, avx512_gfni_active, gfni_active,
};
use std::{
    hint::black_box,
    time::{Duration, Instant},
};

fn packetizer(encrypted: bool) -> VideoPacketizer {
    VideoPacketizer {
        sequence: 65000,
        iv_counter: 65534,
        frame: 7,
        packet_size: 1392,
        fec_percent: 20,
        min_fec: 2,
        key: encrypted.then(|| std::array::from_fn(|i| i as u8)),
    }
}

fn slab_frame(
    wire: &mut VideoPacketizer,
    pool: &SlabPool,
    payload: &[u8],
    gf16: bool,
    consume: impl FnMut(&[u8]),
) -> Result<()> {
    if gf16 {
        let (_, layout, next) = wire.gf16_blocks_slab_with_options(
            payload,
            true,
            false,
            9000,
            500,
            Gf16Fec::of(wire),
            Default::default(),
        )?;
        return drain_slabs(pool, layout.len(), next, consume);
    }
    let (_, plan, next) = wire.conventional_blocks_slab_with_options(
        payload,
        true,
        false,
        9000,
        500,
        Default::default(),
    )?;
    drain_slabs(pool, plan.layout.len(), next, consume)
}

fn drain_slabs(
    pool: &SlabPool,
    blocks: usize,
    mut next: impl FnMut(&mut PacketSlab) -> Result<usize>,
    mut consume: impl FnMut(&[u8]),
) -> Result<()> {
    for _ in 0..blocks {
        let mut slab = pool.take();
        next(&mut slab)?;
        consume(slab.as_bytes());
        pool.give(slab);
    }
    Ok(())
}

fn main() -> Result<()> {
    let gf16 = std::env::args_os().skip(1).any(|arg| arg == "--gf16");
    let slab = gf16 || std::env::args_os().skip(1).any(|arg| arg == "--slab");
    let sizes: &[usize] = if gf16 {
        &[8, 32, 192, 512, 2048]
    } else if slab {
        &[8, 32, 64, 96, 128, 192, 576]
    } else {
        &[32, 192, 576]
    };
    let reuse_modes: &[bool] = if slab { &[true] } else { &[false, true] };
    // Keep the legacy GF8 field. Both GF16 paths use the same FEC dispatch.
    let comparison_key = if gf16 {
        "slab_matches_vectors"
    } else {
        "slab_matches_scalar"
    };
    let slice = if gf16 {
        slice_bytes(packetizer(false).packet_size).expect("known packet size")
    } else {
        1376
    };
    let mut cases = Vec::new();
    for bytes in sizes
        .iter()
        .map(|n| n * slice - 8)
        .chain(gf16.then_some(1 << 20))
    {
        let shards = (bytes + 8).div_ceil(slice);
        let payload: Vec<u8> = (0..bytes)
            .map(|i| ((i * 73 + (i >> 3)) & 255) as u8)
            .collect();
        for encrypted in [false, true] {
            let mut reference = packetizer(encrypted);
            let packets = if gf16 {
                reference.encode_gf16(
                    &payload[..],
                    true,
                    false,
                    9000,
                    500,
                    Gf16Fec::of(&reference),
                )?
            } else {
                reference.encode(&payload, true, 9000, 500)?
            };
            let packet_count = packets.len();
            let wire_bytes: usize = packets.iter().map(Vec::len).sum();
            let fingerprint = hex::encode(crypto::hash(&packets.concat()));
            let slab_fingerprint = {
                let mut flat = Vec::with_capacity(wire_bytes);
                slab_frame(
                    &mut packetizer(encrypted),
                    &SlabPool::default(),
                    &payload,
                    gf16,
                    |bytes| {
                        flat.extend_from_slice(bytes);
                    },
                )?;
                hex::encode(crypto::hash(&flat))
            };
            anyhow::ensure!(
                slab_fingerprint == fingerprint,
                "slab SHA-256 {slab_fingerprint} differs from vector {fingerprint} for gf16={gf16} data_shards={shards} encrypted={encrypted}"
            );
            for &reusable in reuse_modes {
                let mut samples = Vec::new();
                for _ in 0..7 {
                    let mut wire = packetizer(encrypted);
                    let mut buffers = Vec::new();
                    let pool = SlabPool::default();
                    let started = Instant::now();
                    let mut count = 0;
                    loop {
                        for _ in 0..8 {
                            if slab {
                                slab_frame(&mut wire, &pool, black_box(&payload), gf16, |bytes| {
                                    black_box(bytes);
                                })?;
                            } else if reusable {
                                let (_, mut next) = wire.conventional_blocks(
                                    black_box(&payload),
                                    true,
                                    false,
                                    9000,
                                    500,
                                )?;
                                loop {
                                    let packets = next(&mut buffers)?;
                                    if packets == 0 {
                                        break;
                                    }
                                    black_box(&buffers[..packets]);
                                }
                            } else {
                                black_box(wire.encode(black_box(&payload), true, 9000, 500)?);
                            }
                            count += 1;
                        }
                        if started.elapsed() >= Duration::from_millis(250) {
                            break;
                        }
                    }
                    samples.push(started.elapsed().as_secs_f64() * 1_000_000. / f64::from(count));
                }
                samples.sort_by(f64::total_cmp);
                let case = serde_json::json!({
                    "data_shards": shards, "payload_bytes": bytes, "encrypted": encrypted,
                    "reusable": reusable, "fec_percent": 20, "packets": packet_count,
                    "wire_bytes": wire_bytes, "first_frame_sha256": fingerprint,
                    "slab_first_frame_sha256": slab_fingerprint,
                    (comparison_key): slab_fingerprint == fingerprint,
                    "median_us": samples[3], "samples_us": samples,
                });
                eprintln!("{case}");
                cases.push(case);
            }
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "scope":"CPU frame packetization, FEC, optional AES-GCM and packet release; excludes capture, encode and UDP sending; seven 250 ms rounds per case",
            "storage": if slab { "slab" } else { "vectors" },
            "fec_scheme": if gf16 { "gf16" } else { "gf8" },
            "gfni": gfni_active(), "avx512_gfni": avx512_gfni_active(),
            "cases": cases,
        }))?
    );
    Ok(())
}
