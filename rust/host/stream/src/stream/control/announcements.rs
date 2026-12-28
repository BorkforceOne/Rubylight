//! Controller announcements remembered for one guest control peer across a view-only gap.
//!
//! A guest sends its controller setup once; while it is view-only the host drops the
//! packets and unplugs the pads, so these are replayed before its next controller state.

use butterpollo_input_policy::input::Input;
use butterpollo_input_policy::input_policy::CTYPE_STEAM;
use butterpollo_input_policy::steam_pad::LI_CCAP_STEAM_ATTRIBUTES;

#[derive(Default)]
struct Slot {
    identity: Option<Input>,
    arrival: Option<Input>,
    attributes: Option<Input>,
    battery: Option<Input>,
    active: bool,
}

#[derive(Default)]
pub(super) struct Announcements {
    slots: [Slot; 16],
    epoch: u64,
    replay: bool,
}

impl Announcements {
    pub(super) fn new(epoch: u64) -> Self {
        Self {
            epoch,
            ..Self::default()
        }
    }

    /// The pads may have been unplugged and allowed again between states.
    pub(super) fn observe_epoch(&mut self, epoch: u64) {
        if self.epoch != epoch {
            self.epoch = epoch;
            self.require_replay();
        }
    }

    /// Notes one decoded controller event, admitted or not.
    pub(super) fn observe(&mut self, event: &Input) {
        match event {
            Input::Controller { active, .. } => {
                for (id, slot) in self.slots.iter_mut().enumerate() {
                    if *active & (1u16 << id) != 0 {
                        slot.active = true;
                    } else if slot.arrival.is_some() || slot.active {
                        *slot = Slot::default();
                    } else {
                        slot.battery = None;
                    }
                }
            }
            Input::ControllerIdentity(identity) => {
                self.update(identity.controller, |slot| {
                    slot.identity = Some(event.clone())
                });
            }
            Input::Arrival {
                id,
                kind,
                capabilities,
                ..
            } => self.update(*id, |slot| {
                slot.arrival = Some(event.clone());
                if *kind != CTYPE_STEAM || *capabilities & LI_CCAP_STEAM_ATTRIBUTES == 0 {
                    slot.attributes = None;
                }
            }),
            Input::SteamAttributes(attributes) => {
                self.update(attributes.controller, |slot| {
                    slot.attributes = Some(event.clone())
                });
            }
            Input::Battery { id, .. } => {
                self.update(*id, |slot| slot.battery = Some(event.clone()));
            }
            _ => {}
        }
    }

    fn update(&mut self, id: u8, change: impl FnOnce(&mut Slot)) {
        if let Some(slot) = self.slots.get_mut(usize::from(id)) {
            change(slot);
        }
    }

    /// The pads were unplugged or input refused: put the announcements back before
    /// the next admitted controller state.
    pub(super) fn require_replay(&mut self) {
        self.replay = true;
    }

    /// Announcements for slots in `active`, in setup order, if a replay is due.
    pub(super) fn take_replay(&mut self, active: u16) -> Vec<Input> {
        if !std::mem::take(&mut self.replay) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for id in 0..16u8 {
            if active & (1u16 << id) == 0 {
                continue;
            }
            let slot = &self.slots[usize::from(id)];
            for event in [
                &slot.identity,
                &slot.arrival,
                &slot.attributes,
                &slot.battery,
            ]
            .into_iter()
            .flatten()
            {
                out.push(event.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
