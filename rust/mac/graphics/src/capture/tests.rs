//! Capture API checks, including a manually selected live display.

use super::*;
use anyhow::Context;

#[test]
fn windows_are_refused_before_accessing_a_display() {
    for (name, hdr, reason) in [
        (WAITING_WINDOW, false, "Window"),
        (WAITING_WINDOW, true, "Window"),
    ] {
        let error = Capture::new_format(name, "wgc", hdr).err().unwrap();
        assert!(error.to_string().contains(reason));
    }
}

fn stats(mut samples: Vec<f64>) -> String {
    if samples.is_empty() {
        return "n/a".into();
    }
    samples.sort_by(f64::total_cmp);
    let worst = &samples[samples.len() - samples.len().div_ceil(100)..];
    format!(
        "median {:.3} ms, p99 {:.3} ms, worst 1% mean {:.3} ms",
        samples[samples.len() / 2],
        samples[(samples.len() * 99).div_ceil(100) - 1],
        worst.iter().sum::<f64>() / worst.len() as f64
    )
}

#[test]
#[ignore = "Captures RUBYLIGHT_TEST_DISPLAY for four seconds. Requires recording access and an awake display with moving content."]
#[allow(clippy::print_stderr)]
fn live_display_capture() -> Result<()> {
    let name = std::env::var("RUBYLIGHT_TEST_DISPLAY")
        .context("Set RUBYLIGHT_TEST_DISPLAY to display-N")?;
    ensure!(!name.is_empty(), "Select a named display");
    let mut capture = Capture::new(&name, "screencapturekit")?;
    let timer = crate::timing::Timer::new()?;
    let mut shown = Vec::new();
    let mut published = Vec::new();
    let mut delay = Vec::new();
    let start = Instant::now();
    let end = start + Duration::from_secs(4);
    while Instant::now() < end {
        if let Some(image) = capture.next_gpu(shown.len() as u64 + 1)? {
            ensure!(
                image.pixel_buffer().is_some(),
                "The display returned a CPU picture"
            );
            shown.push(image.captured);
            published.push(image.published);
            delay.push((image.published - image.captured).as_secs_f64() * 1000.0);
        } else {
            capture.wait_until(&timer, end)?;
        }
    }
    let intervals = |times: &[Instant]| {
        stats(
            times
                .windows(2)
                .map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0)
                .collect(),
        )
    };
    eprintln!(
        "{name} {}x{} {:?} Hz, {} frames in {:.3} s\ndisplay intervals {}\npublication intervals {}\ndisplay to publication {}",
        capture.gpu.display.width,
        capture.gpu.display.height,
        capture.gpu.refresh_hz(),
        shown.len(),
        start.elapsed().as_secs_f64(),
        intervals(&shown),
        intervals(&published),
        stats(delay)
    );
    ensure!(!shown.is_empty(), "No complete frames");
    Ok(())
}
