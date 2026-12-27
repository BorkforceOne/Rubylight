//! Picks a virtual display's mode when macOS brings it up at another one.
//!
//! macOS remembers displays. One it knows from an earlier stream can come back at that stream's
//! size, and applying the wanted mode again does not change it. Picking the mode as System Settings
//! does works, from a process of its own (`helper.rs`).

use super::platform::density;
use crate::{
    display::{Timing, timing_matches_exact},
    helper::{self, Helper},
};
use anyhow::{Context, Result, ensure};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFRetained};
use objc2_core_graphics::{
    CGConfigureDisplayWithDisplayMode, CGConfigureOption, CGDisplayCopyAllDisplayModes,
    CGDisplayMode, kCGDisplayShowDuplicateLowResolutionModes,
};
use std::time::Instant;

/// The host's side. macOS keeps the mode after the helper ended.
pub(super) fn pick(display: u32, mode: Timing, until: Instant) -> Result<()> {
    // Such a display would stay connected when it is released; see `density`.
    ensure!(
        mode.0 < 3840 || density(mode.0, mode.1) == 2,
        "macOS has no safe mode for an odd size this wide"
    );
    let numbers = [display, mode.0, mode.1, mode.2];
    Helper::of_host("--pick-display-mode", &numbers, until).map(drop)
}

/// The helper process: `numbers` are the display's id, width, height and refresh in millihertz.
pub fn pick_display_mode(numbers: &[u32]) -> Result<()> {
    let &[display, width, height, mhz] = numbers else {
        anyhow::bail!("expected a display and its mode");
    };
    let change = offered(display, (width, height, mhz)).and_then(|mode| {
        // SAFETY: The transaction is live and the mode is one of this display's own.
        helper::configure(CGConfigureOption::ForSession, |transaction| unsafe {
            CGConfigureDisplayWithDisplayMode(transaction, display, Some(&mode), None)
        })
    });
    helper::answer(change)
}

fn offered(display: u32, wanted: Timing) -> Result<CFRetained<CGDisplayMode>> {
    // SAFETY: CoreGraphics' own constant. Without it the double density modes are left out.
    let every = unsafe { kCGDisplayShowDuplicateLowResolutionModes };
    let options = CFDictionary::from_slices(&[every], &[CFBoolean::new(true)]);
    // SAFETY: the option's key and value have the types CoreGraphics documents.
    let modes = unsafe { CGDisplayCopyAllDisplayModes(display, Some(options.as_opaque())) }
        .context("macOS lists no modes for the display")?;
    // SAFETY: CoreGraphics documents the elements as display modes.
    let modes = unsafe { CFRetained::cast_unchecked::<CFArray<CGDisplayMode>>(modes) };
    let points = wanted.0 / density(wanted.0, wanted.1);
    modes
        .iter()
        .find(|mode| {
            let mode = Some(&**mode);
            let shown = (
                CGDisplayMode::pixel_width(mode) as u32,
                CGDisplayMode::pixel_height(mode) as u32,
                (CGDisplayMode::refresh_rate(mode) * 1000.0).round() as u32,
            );
            timing_matches_exact(wanted, shown) && CGDisplayMode::width(mode) as u32 == points
        })
        .context("macOS does not offer the display's mode")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_that_would_leave_its_display_behind_is_not_picked() {
        let error = pick(0, (3841, 2160, 60_000), Instant::now()).unwrap_err();
        assert!(error.to_string().contains("odd size"));
    }
}
