//! Measurements for a release build, printed. Run one with
//! `cargo test --release -p rubylight-mac-graphics --lib -- --ignored --nocapture measure_`.
#![allow(clippy::print_stdout)]
use super::{size::there_and_back, *};

struct Run {
    codec: u8,
    size: (u32, u32),
    fps: u32,
    kbps: u32,
}

/// Captured pictures as the stream has them: already in memory that the GPU reads.
fn surfaces(width: u32, height: u32) -> Vec<GpuImage> {
    let plan = Plan::new(&stream(1, width, height), &Config::default()).unwrap();
    let mut converter = convert::Converter::new(plan).unwrap();
    there_and_back(width, height)
        .iter()
        .map(|image| {
            let now = Instant::now();
            let buffer = converter.upload(image).unwrap();
            GpuImage::from_pixel_buffer(Device::none(), buffer, now, now).unwrap()
        })
        .collect()
}

fn measure(run: &Run, images: &[GpuImage], seconds: u32) {
    let &Run {
        codec,
        size: (width, height),
        fps,
        kbps,
    } = run;
    let config = Negotiated {
        fps,
        bitrate_kbps: kbps,
        ..stream(codec, width, height)
    };
    let share = u64::from(kbps) * 125 / u64::from(fps);
    let mut encoder = Encoder::new_gpu(&config, &images[0]).unwrap();
    encoder.set_frame_cap(share * 4, 0);
    let count = fps * seconds;
    let timer = crate::timing::Timer::new().unwrap();
    let began = Instant::now();
    let (mut out, mut due_at, mut skipped, mut key_sent) = (Vec::new(), Vec::new(), 0, false);
    for turn in 0..count {
        let due = began + Duration::from_secs(1) * turn / fps;
        let newer = due + Duration::from_secs(1) / fps;
        // The host claims a picture when there is room for it, and by then takes the newest.
        while Instant::now() < due
            || encoder.backlog() >= encoder.backlog_limit() && Instant::now() < newer
        {
            out.extend(encoder.poll().unwrap());
            let until = if Instant::now() < due { due } else { newer };
            let event = encoder.output_event().unwrap();
            if encoder.backlog() >= encoder.backlog_limit() || Instant::now() < due {
                timer.until_or_signal(until, event).unwrap();
            }
        }
        if encoder.backlog() >= encoder.backlog_limit() {
            skipped += 1;
            continue;
        }
        let image = &images[turn as usize % images.len()];
        let key = !key_sent && turn >= count * 3 / 4;
        key_sent |= key;
        let before = encoder.last_submitted();
        out.extend(encoder.encode_gpu(image, key, 0).unwrap());
        assert_ne!(encoder.last_submitted(), before);
        due_at.push(due);
    }
    out.extend(encoder.finish().unwrap());
    // A picture the encoder left out has no output, and nothing tells which one it was.
    let left_out = due_at.len() - out.len();
    for index in 0..seconds {
        let group = out.iter().filter(|picture| {
            let at = picture
                .ready_at
                .unwrap()
                .saturating_duration_since(began)
                .as_secs();
            at.min(u64::from(seconds - 1)) == u64::from(index)
        });
        println!(
            "second {}: {:.2} Mbps",
            index + 1,
            group.map(|p| p.bytes.len()).sum::<usize>() as f64 / 125000.
        );
    }
    let since_due: Vec<_> = (left_out == 0)
        .then(|| out.iter().zip(&due_at))
        .into_iter()
        .flatten()
        .map(|(picture, &due)| (picture.ready_at.unwrap() - due).as_secs_f64() * 1e3)
        .collect();
    let millis = |picture: &Encoded| picture.latency.unwrap().as_secs_f64() * 1e3;
    // The first pictures wait for the media engine to wake.
    let sorted = |mut times: Vec<f64>| {
        times.sort_by(f64::total_cmp);
        times
    };
    let times = sorted(out[10..].iter().map(millis).collect());
    let waited = sorted(since_due.into_iter().skip(10).collect());
    let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize];
    let steady = &out[fps as usize / 2..];
    let bytes: usize = steady.iter().map(|picture| picture.bytes.len()).sum();
    let shares = |bytes: usize| bytes as f64 / share as f64;
    // The first keyframe comes before anything is known of the content.
    let largest = |idr: bool| {
        let sizes = out[1..].iter().filter(|picture| picture.idr == idr);
        shares(sizes.map(|picture| picture.bytes.len()).max().unwrap_or(0))
    };
    println!(
        "{} {width}x{height}@{fps} {:>3} Mbps {:?}: first {:.1} ms, median {:.2}, p99 {:.2}, worst {:.2} ms, since due {:.2} | {:.1} Mbps, keyframe first {:.1}x, later {:.1}x, largest other {:.1}x, again {} | {} of {count} out, {skipped} skipped, {left_out} left out",
        ["H.264", "HEVC "][codec as usize],
        kbps / 1000,
        encoder.plan.control,
        millis(&out[0]),
        at(0.5),
        at(0.99),
        at(1.),
        waited.get(waited.len() / 2).copied().unwrap_or(f64::NAN),
        bytes as f64 * 8. * f64::from(fps) / steady.len() as f64 / 1e6,
        shares(out[0].bytes.len()),
        largest(true),
        largest(false),
        encoder.reencoded_cuts(),
        out.len(),
    );
}

fn matrix(size: (u32, u32)) {
    let _alone = alone();
    let images = surfaces(size.0, size.1);
    for fps in [60, 120] {
        for kbps in [20_000, 50_000, 150_000] {
            for codec in [0, 1] {
                measure(
                    &Run {
                        codec,
                        size,
                        fps,
                        kbps,
                    },
                    &images,
                    // Long enough to see macOS slow the media engine down.
                    5,
                );
            }
        }
    }
}

/// Few bits for each pixel: here a limit on single pictures is hardest to keep.
#[test]
#[ignore = "a measurement: run it in a release build on an idle Mac"]
fn measure_low_bitrate() {
    let _alone = alone();
    for (size, fps) in [((1920, 1080), 120), ((2560, 1440), 60)] {
        let images = surfaces(size.0, size.1);
        for codec in [0, 1] {
            measure(
                &Run {
                    codec,
                    size,
                    fps,
                    kbps: 20_000,
                },
                &images,
                2,
            );
        }
    }
}

#[test]
#[ignore = "a measurement: run it in a release build on an idle Mac"]
fn measure_1080p() {
    matrix((1920, 1080));
}

#[test]
#[ignore = "a measurement: run it in a release build on an idle Mac"]
fn measure_1440p() {
    matrix((2560, 1440));
}

#[test]
#[ignore = "a measurement: run it in a release build on an idle Mac"]
fn measure_2160p() {
    matrix((3840, 2160));
}

/// A still screen, on which the host sends two pictures a second, and then motion again.
#[test]
#[ignore = "a measurement: run it in a release build on an idle Mac"]
fn measure_after_stillness() {
    let _alone = alone();
    let images = surfaces(3456, 2170);
    let config = Negotiated {
        fps: 120,
        bitrate_kbps: 80_000,
        ..stream(1, 3456, 2170)
    };
    let mut encoder = Encoder::new_gpu(&config, &images[0]).unwrap();
    let still: Vec<_> = (0..44).map(|_| images[0].clone()).collect();
    size::paced(&mut encoder, &images, 120, 120, |_| false);
    encoder.set_repeat(true);
    size::paced(&mut encoder, &still, 2, 44, |_| false);
    encoder.set_repeat(false);
    for second in 1..=4 {
        let began = Instant::now();
        let out = size::paced(&mut encoder, &images, 120, 120, |_| false);
        let mut took: Vec<_> = out.iter().filter_map(|picture| picture.latency).collect();
        took.sort();
        assert_eq!(out.len(), 120);
        assert!(
            out.iter().map(|p| p.bytes.len()).sum::<usize>() <= 12_500_000,
            "over 100 Mbps in second {second}"
        );
        println!(
            "second {second}: {:.2} Mbps, {} pictures in {:.2} s, half within {:.1} ms",
            out.iter().map(|p| p.bytes.len()).sum::<usize>() as f64 / 125000.,
            out.len(),
            began.elapsed().as_secs_f64(),
            took[took.len() / 2].as_secs_f64() * 1000.
        );
    }
}

#[test]
#[ignore = "release measurement on an idle Mac"]
fn measure_motion() {
    let _alone = alone();
    for (size, fps) in [
        ((1920, 1080), 120),
        ((2560, 1440), 120),
        ((3456, 2170), 120),
        ((3840, 2160), 60),
    ] {
        let images = surfaces(size.0, size.1);
        for kbps in [10_000, 20_000, 80_000] {
            if kbps == 20_000 && size.0 != 1920 {
                continue;
            }
            for codec in [1, 0] {
                measure(
                    &Run {
                        codec,
                        size,
                        fps,
                        kbps,
                    },
                    &images,
                    3,
                );
            }
        }
    }
}
