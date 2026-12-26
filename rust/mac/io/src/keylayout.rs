//! Client keyboard layout lookup on macOS (US layout via the shared Set-1 table; other
//! Windows KLIDs are reported unavailable honestly).

pub use butterpollo_input_policy::keyboard_layout::SCANCODES;
use butterpollo_input_policy::keyboard_layout::US;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    klid: u32,
    scancodes: [u8; 256],
}

impl Layout {
    pub fn load(klid: u32) -> anyhow::Result<Self> {
        if klid == US {
            return Ok(Self {
                klid,
                scancodes: SCANCODES,
            });
        }
        anyhow::bail!("Keyboard layout {klid:08X} isn't mapped on macOS yet")
    }

    pub fn klid(&self) -> u32 {
        self.klid
    }

    pub fn scancode(&self, vk: u16) -> Option<u8> {
        self.scancodes
            .get(usize::from(vk))
            .copied()
            .filter(|&scan| scan != 0)
    }
}

pub const MAX_LAYOUTS: usize = 16;

/// The layouts read for one peer by id, read or failed: each id's file is loaded at most
/// once however often a device reports it, and at most [`MAX_LAYOUTS`] ids are.
pub struct Layouts {
    load: fn(u32) -> anyhow::Result<Layout>,
    read: std::collections::HashMap<u32, Result<Layout, String>>,
    refused: bool,
}

impl Default for Layouts {
    fn default() -> Self {
        Self::with_loader(Layout::load)
    }
}

impl Layouts {
    /// Reads layouts with `load` instead of [`Layout::load`], for tests.
    pub fn with_loader(load: fn(u32) -> anyhow::Result<Layout>) -> Self {
        Self {
            load,
            read: Default::default(),
            refused: false,
        }
    }

    /// The layout with this id, or why it cannot be read, and whether that is new: the
    /// first time this id was asked for, or the first refusal past [`MAX_LAYOUTS`].
    pub fn get(&mut self, klid: u32) -> (Result<Layout, String>, bool) {
        if let Some(read) = self.read.get(&klid) {
            return (read.clone(), false);
        }
        if self.read.len() >= MAX_LAYOUTS {
            let first = !std::mem::replace(&mut self.refused, true);
            return (
                Err(format!(
                    "keyboard layout {klid:08X} is one more than the {MAX_LAYOUTS} this stream reads"
                )),
                first,
            );
        }
        let read = (self.load)(klid).map_err(|error| format!("{error:#}"));
        self.read.insert(klid, read.clone());
        (read, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn us_layout_loads_and_unmapped_layouts_report_unavailable_once() {
        let us = Layout::load(US).unwrap();
        assert_eq!(us.klid(), US);
        assert_eq!(us.scancode(0x41), Some(30));
        assert_eq!(us.scancode(0x00), None);

        let mut layouts = Layouts::default();
        let (first_res, first_new) = layouts.get(0x0407);
        assert!(first_res.is_err());
        assert!(first_new);
        let (second_res, second_new) = layouts.get(0x0407);
        assert!(second_res.is_err());
        assert!(!second_new);
    }
}
