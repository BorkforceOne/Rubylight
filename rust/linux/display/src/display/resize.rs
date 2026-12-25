//! A stream can switch between its two negotiated sizes on its own virtual output.
//! The compositor acknowledges modes synchronously. Removing the lease on exit or
//! process death also removes the output, so there's no persistent size to undo.
use super::{Guard, Monitor, Timing, modes, monitors, virtual_display::DisplayLease};
use crate::lock_unpoisoned;
use anyhow::{Context, Result, ensure};
use butterpollo_media_policy::{
    screen_change::{
        Reason, Size,
        desktop::{self, Desktop, Placed, Shown},
    },
    topology::Position,
};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Default, Debug)]
pub struct ScaleRule {
    pub configured: i64,
    pub wanted: Option<u32>,
}

pub struct SizeChange {
    lease: DisplayLease,
    generation: u64,
    output: String,
    sizes: [Size; 2],
    mode: Arc<Mutex<Timing>>,
    scale: ScaleRule,
}

impl Guard {
    pub fn lists_both(&self, sizes: [Size; 2]) -> bool {
        !self.attached_existing()
            && super::rubylight_vdd::second_size_supported()
            && self
                .virtual_display
                .as_ref()
                .is_some_and(|lease| lock_unpoisoned(lease).options.screens == Some(sizes))
    }

    pub fn reserve_size(&self, sizes: [Size; 2], scale: ScaleRule) -> Result<SizeChange, Reason> {
        if !self.lists_both(sizes) {
            return Err(Reason::Ineligible);
        }
        let lease = self.virtual_display.as_ref().ok_or(Reason::Ineligible)?;
        let size = self.virtual_size().ok_or(Reason::OwnershipChanged)?;
        let mut display = lock_unpoisoned(lease);
        if Arc::strong_count(lease) != 1
            || display.resizing
            || display.generation != self.generation()
        {
            return Err(Reason::Busy);
        }
        if !sizes.contains(&size) || display.modes() != *lock_unpoisoned(&self.mode) {
            return Err(Reason::Ineligible);
        }
        display.resizing = true;
        Ok(SizeChange {
            lease: lease.clone(),
            generation: self.generation(),
            output: self.output.clone(),
            sizes,
            mode: self.mode.clone(),
            scale,
        })
    }
}

impl SizeChange {
    pub fn asked_to_end(&self) -> bool {
        Arc::strong_count(&self.lease) < 2
            || lock_unpoisoned(&self.lease).generation != self.generation
    }

    pub fn keep(self, (width, height): Size) {
        let mut mode = lock_unpoisoned(&self.mode);
        (mode.0, mode.1) = (width, height);
    }
}

impl Drop for SizeChange {
    fn drop(&mut self) {
        lock_unpoisoned(&self.lease).resizing = false;
    }
}

fn placed(monitor: &Monitor) -> Result<Placed> {
    let mode = modes::of(&monitor.head).context("display has no active mode")?;
    let (x, y) = monitor.head.position;
    Ok(Placed {
        id: monitor.device_id.clone(),
        position: Position { x, y },
        size: (mode.dmPelsWidth, mode.dmPelsHeight),
        refresh: (mode.refresh_mhz, 1000),
        primary: monitor.primary,
    })
}

impl Desktop for SizeChange {
    fn look(&mut self) -> Result<Shown> {
        ensure!(!self.asked_to_end(), "the virtual display was replaced");
        let mut all = monitors()?;
        let index = all
            .iter()
            .position(|m| m.is_rubylight() && m.display_name == self.output)
            .context("the virtual display disappeared")?;
        let own = all.swap_remove(index);
        ensure!(own.head.transform == 0, "the output was rotated");
        let display = placed(&own)?;
        let mut others = all.iter().map(placed).collect::<Result<Vec<_>>>()?;
        others.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Shown {
            active: display.size,
            display,
            hdr: own.hdr_enabled,
            scale: Some(modes::percent(own.head.scale)),
            others,
        })
    }

    fn lists(&mut self, size: Size, refresh: (u32, u32)) -> Result<bool> {
        let rate = lock_unpoisoned(&self.mode).2;
        Ok(self.sizes.contains(&size) && desktop::millihertz(refresh) == rate)
    }

    fn check(&mut self, from: &Shown, size: Size) -> Result<()> {
        let (w, h, _) = *lock_unpoisoned(&self.mode);
        ensure!(
            from.display.size == (w, h) && self.lists(size, from.display.refresh)?,
            "display mode changed"
        );
        Ok(())
    }

    fn note_intent(&mut self, _: &Shown, _: Size) -> Result<()> {
        Ok(())
    }
    fn note_result(&mut self, _: &Shown, _: Size) -> Result<()> {
        Ok(())
    }

    fn set(&mut self, from: &Shown, (w, h): Size) -> Result<()> {
        let mut display = lock_unpoisoned(&self.lease);
        ensure!(
            display.generation == self.generation && display.name == self.output,
            "the virtual display was replaced"
        );
        display.retime((w, h, desktop::millihertz(from.display.refresh)))
    }

    fn scale_at(&mut self, (width, height): Size, before: Option<u32>) -> Option<u32> {
        let scale = if self.scale.configured < 0 {
            modes::scale_percent(self.scale.configured, width, height).ok()?
        } else {
            self.scale.wanted.or(before)?
        };
        Some(scale.min(modes::largest_scale(&self.output).unwrap_or(scale)))
    }

    fn set_scale(&mut self, percent: u32) -> Result<()> {
        let display = lock_unpoisoned(&self.lease);
        ensure!(
            display.generation == self.generation,
            "the virtual display was replaced"
        );
        modes::set_dpi_scale(
            &display
                .monitor()?
                .context("the virtual display disappeared")?,
            percent,
        )
    }
}
