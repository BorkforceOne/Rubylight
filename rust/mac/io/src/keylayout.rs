//! The scan codes of the keyboard layouts clients report.

pub use butterpollo_input_policy::keyboard_layout::SCANCODES;
use butterpollo_input_policy::keyboard_layout::US;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    klid: u32,
    scancodes: [u8; 256],
}

impl Layout {
    pub fn load(klid: u32) -> anyhow::Result<Self> {
        let mut scancodes = SCANCODES;
        // The layout is the client's. The Mac input source still selects the
        // character at each physical key. Normalized packets never use this table.
        match klid {
            US | 0x0002_0409 => (),
            0x0809 => {
                scancodes[0xc0] = 40;
                scancodes[0xde] = 43;
                scancodes[0xdf] = 41;
                scancodes[0xdc] = 86;
            }
            0x0407 => {
                scancodes.swap(0x59, 0x5a);
                for (vk, scan) in [
                    (0xba, 26),
                    (0xbb, 27),
                    (0xbd, 53),
                    (0xbf, 43),
                    (0xc0, 39),
                    (0xdb, 12),
                    (0xdc, 41),
                    (0xdd, 13),
                    (0xde, 40),
                ] {
                    scancodes[vk] = scan;
                }
            }
            0x040c => {
                scancodes.swap(0x41, 0x51);
                scancodes.swap(0x57, 0x5a);
                for (vk, scan) in [
                    (0x4d, 39),
                    (0xba, 27),
                    (0xbc, 50),
                    (0xbd, 0),
                    (0xbe, 51),
                    (0xbf, 52),
                    (0xc0, 40),
                    (0xdb, 12),
                    (0xdc, 43),
                    (0xdd, 26),
                    (0xde, 41),
                    (0xdf, 53),
                ] {
                    scancodes[vk] = scan;
                }
            }
            _ => anyhow::bail!("Keyboard layout {klid:08X} isn't mapped on macOS yet"),
        }
        Ok(Self { klid, scancodes })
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
    fn client_layouts_follow_physical_letter_positions() {
        for (id, vk, scan) in [
            (0x0407, 0x59, 44),
            (0x0407, 0x5a, 21),
            (0x040c, 0x41, 16),
            (0x040c, 0x5a, 17),
            (0x040c, 0x4d, 39),
            (0x0809, 0xdc, 86),
        ] {
            let layout = Layout::load(id).unwrap();
            assert_eq!(layout.scancode(vk), Some(scan));
            assert_eq!(layout.scancode(0x31), Some(2));
        }
    }

    #[test]
    fn us_layout_loads_and_unmapped_layouts_report_unavailable_once() {
        let us = Layout::load(US).unwrap();
        assert_eq!(us.klid(), US);
        assert_eq!(us.scancode(0x41), Some(30));
        assert_eq!(us.scancode(0x00), None);

        let mut layouts = Layouts::default();
        let (first_res, first_new) = layouts.get(0xffff_0407);
        assert!(first_res.is_err());
        assert!(first_new);
        let (second_res, second_new) = layouts.get(0xffff_0407);
        assert!(second_res.is_err());
        assert!(!second_new);
    }
}
