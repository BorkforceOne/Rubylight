//! A foldable may switch the timing of its own, unshared virtual display.

use super::{Guard, find_monitor, monitors, virtual_display::Reservation};
use anyhow::{Result, ensure};
use butterpollo_media_policy::{
    screen_change::{
        Reason, Size,
        desktop::{self, Desktop, Shown},
    },
    topology::Position,
};

#[derive(Clone, Copy, Default, Debug)]
pub struct ScaleRule {
    pub configured: i64,
    pub wanted: Option<u32>,
}

pub struct SizeChange {
    reservation: Reservation,
    device_id: String,
}

impl Guard {
    pub fn lists_both(&self, sizes: [Size; 2]) -> bool {
        !self.attached_existing()
            && self
                .virtual_display
                .as_ref()
                .is_some_and(|display| display.lists(sizes))
    }

    pub fn reserve_size(&self, sizes: [Size; 2], scale: ScaleRule) -> Result<SizeChange, Reason> {
        if !self.lists_both(sizes)
            || !matches!(scale.configured, 0 | 100)
            || scale.wanted.is_some_and(|percent| percent != 100)
        {
            return Err(Reason::Ineligible);
        }
        let display = self.virtual_display.as_ref().ok_or(Reason::Ineligible)?;
        let reservation = display
            .reserve(sizes)
            .map_err(|_| Reason::Busy)?
            .ok_or(Reason::Busy)?;
        Ok(SizeChange {
            device_id: display.device_id(),
            reservation,
        })
    }
}

impl SizeChange {
    pub fn asked_to_end(&self) -> bool {
        self.reservation
            .view()
            .is_none_or(|view| !view.resizing || view.users != 1)
    }

    pub fn keep(self, _size: Size) {
        // The owner records the timing once applySettings is observed.
    }
}

fn placed(monitor: &super::Monitor) -> desktop::Placed {
    let (x, y) = monitor.position();
    desktop::Placed {
        id: monitor.device_id.clone(),
        position: Position { x, y },
        size: monitor.logical_size(),
        refresh: (monitor.refresh_mhz(), 1000),
        primary: monitor.primary,
    }
}

impl Desktop for SizeChange {
    fn look(&mut self) -> Result<Shown> {
        let monitor = find_monitor(&self.device_id)?;
        let mut others: Vec<_> = monitors()?
            .iter()
            .filter(|m| m.device_id != self.device_id)
            .map(placed)
            .collect();
        others.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(Shown {
            display: placed(&monitor),
            active: monitor.pixel_size(),
            hdr: false,
            scale: Some(monitor.scale_percent()),
            others,
        })
    }

    fn lists(&mut self, size: Size, refresh: (u32, u32)) -> Result<bool> {
        Ok(self.reservation.view().is_some_and(|view| {
            view.screens.is_some_and(|screens| screens.contains(&size))
                && desktop::millihertz(refresh) == view.mode.2
        }))
    }

    fn check(&mut self, from: &Shown, size: Size) -> Result<()> {
        ensure!(
            !self.asked_to_end() && self.lists(size, from.display.refresh)?,
            "the virtual display cannot take this size"
        );
        Ok(())
    }

    fn note_intent(&mut self, _: &Shown, _: Size) -> Result<()> {
        // WindowServer discards this owned display when its owner exits and the output is awake.
        Ok(())
    }

    fn note_result(&mut self, _: &Shown, _: Size) -> Result<()> {
        Ok(())
    }

    fn set(&mut self, _from: &Shown, size: Size) -> Result<()> {
        self.reservation.reshape(size)
    }

    fn scale_at(&mut self, _size: Size, _before: Option<u32>) -> Option<u32> {
        None
    }

    fn set_scale(&mut self, percent: u32) -> Result<()> {
        ensure!(
            percent == 100,
            "Display scale changes aren't available on macOS yet"
        );
        Ok(())
    }
}
