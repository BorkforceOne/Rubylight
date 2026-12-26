//! Windows virtual-key and Set-1 scancode mapping to macOS `CGKeyCode` and modifier flags.

use butterpollo_session::input_dispatch::Key;
use objc2_core_graphics::CGEventFlags;

// Apple Carbon/HIToolbox virtual key codes (`Events.h`).
pub(crate) const KVK_ANSI_A: u16 = 0x00;
pub(crate) const KVK_ANSI_S: u16 = 0x01;
pub(crate) const KVK_ANSI_D: u16 = 0x02;
pub(crate) const KVK_ANSI_F: u16 = 0x03;
pub(crate) const KVK_ANSI_H: u16 = 0x04;
pub(crate) const KVK_ANSI_G: u16 = 0x05;
pub(crate) const KVK_ANSI_Z: u16 = 0x06;
pub(crate) const KVK_ANSI_X: u16 = 0x07;
pub(crate) const KVK_ANSI_C: u16 = 0x08;
pub(crate) const KVK_ANSI_V: u16 = 0x09;
pub(crate) const KVK_ISO_SECTION: u16 = 0x0A;
pub(crate) const KVK_ANSI_B: u16 = 0x0B;
pub(crate) const KVK_ANSI_Q: u16 = 0x0C;
pub(crate) const KVK_ANSI_W: u16 = 0x0D;
pub(crate) const KVK_ANSI_E: u16 = 0x0E;
pub(crate) const KVK_ANSI_R: u16 = 0x0F;
pub(crate) const KVK_ANSI_Y: u16 = 0x10;
pub(crate) const KVK_ANSI_T: u16 = 0x11;
pub(crate) const KVK_ANSI_1: u16 = 0x12;
pub(crate) const KVK_ANSI_2: u16 = 0x13;
pub(crate) const KVK_ANSI_3: u16 = 0x14;
pub(crate) const KVK_ANSI_4: u16 = 0x15;
pub(crate) const KVK_ANSI_6: u16 = 0x16;
pub(crate) const KVK_ANSI_5: u16 = 0x17;
pub(crate) const KVK_ANSI_EQUAL: u16 = 0x18;
pub(crate) const KVK_ANSI_9: u16 = 0x19;
pub(crate) const KVK_ANSI_7: u16 = 0x1A;
pub(crate) const KVK_ANSI_MINUS: u16 = 0x1B;
pub(crate) const KVK_ANSI_8: u16 = 0x1C;
pub(crate) const KVK_ANSI_0: u16 = 0x1D;
pub(crate) const KVK_ANSI_RIGHT_BRACKET: u16 = 0x1E;
pub(crate) const KVK_ANSI_O: u16 = 0x1F;
pub(crate) const KVK_ANSI_U: u16 = 0x20;
pub(crate) const KVK_ANSI_LEFT_BRACKET: u16 = 0x21;
pub(crate) const KVK_ANSI_I: u16 = 0x22;
pub(crate) const KVK_ANSI_P: u16 = 0x23;
pub(crate) const KVK_RETURN: u16 = 0x24;
pub(crate) const KVK_ANSI_L: u16 = 0x25;
pub(crate) const KVK_ANSI_J: u16 = 0x26;
pub(crate) const KVK_ANSI_QUOTE: u16 = 0x27;
pub(crate) const KVK_ANSI_K: u16 = 0x28;
pub(crate) const KVK_ANSI_SEMICOLON: u16 = 0x29;
pub(crate) const KVK_ANSI_BACKSLASH: u16 = 0x2A;
pub(crate) const KVK_ANSI_COMMA: u16 = 0x2B;
pub(crate) const KVK_ANSI_SLASH: u16 = 0x2C;
pub(crate) const KVK_ANSI_N: u16 = 0x2D;
pub(crate) const KVK_ANSI_M: u16 = 0x2E;
pub(crate) const KVK_ANSI_PERIOD: u16 = 0x2F;
pub(crate) const KVK_TAB: u16 = 0x30;
pub(crate) const KVK_SPACE: u16 = 0x31;
pub(crate) const KVK_ANSI_GRAVE: u16 = 0x32;
pub(crate) const KVK_DELETE: u16 = 0x33;
pub(crate) const KVK_ESCAPE: u16 = 0x35;
pub(crate) const KVK_RIGHT_COMMAND: u16 = 0x36;
pub(crate) const KVK_COMMAND: u16 = 0x37;
pub(crate) const KVK_SHIFT: u16 = 0x38;
pub(crate) const KVK_CAPS_LOCK: u16 = 0x39;
pub(crate) const KVK_OPTION: u16 = 0x3A;
pub(crate) const KVK_CONTROL: u16 = 0x3B;
pub(crate) const KVK_RIGHT_SHIFT: u16 = 0x3C;
pub(crate) const KVK_RIGHT_OPTION: u16 = 0x3D;
pub(crate) const KVK_RIGHT_CONTROL: u16 = 0x3E;
pub(crate) const KVK_F17: u16 = 0x40;
pub(crate) const KVK_ANSI_KEYPAD_DECIMAL: u16 = 0x41;
pub(crate) const KVK_ANSI_KEYPAD_MULTIPLY: u16 = 0x43;
pub(crate) const KVK_ANSI_KEYPAD_PLUS: u16 = 0x45;
pub(crate) const KVK_ANSI_KEYPAD_CLEAR: u16 = 0x47;
pub(crate) const KVK_VOLUME_UP: u16 = 0x48;
pub(crate) const KVK_VOLUME_DOWN: u16 = 0x49;
pub(crate) const KVK_MUTE: u16 = 0x4A;
pub(crate) const KVK_ANSI_KEYPAD_DIVIDE: u16 = 0x4B;
pub(crate) const KVK_ANSI_KEYPAD_ENTER: u16 = 0x4C;
pub(crate) const KVK_ANSI_KEYPAD_MINUS: u16 = 0x4E;
pub(crate) const KVK_F18: u16 = 0x4F;
pub(crate) const KVK_F19: u16 = 0x50;
pub(crate) const KVK_ANSI_KEYPAD_EQUALS: u16 = 0x51;
pub(crate) const KVK_ANSI_KEYPAD_0: u16 = 0x52;
pub(crate) const KVK_ANSI_KEYPAD_1: u16 = 0x53;
pub(crate) const KVK_ANSI_KEYPAD_2: u16 = 0x54;
pub(crate) const KVK_ANSI_KEYPAD_3: u16 = 0x55;
pub(crate) const KVK_ANSI_KEYPAD_4: u16 = 0x56;
pub(crate) const KVK_ANSI_KEYPAD_5: u16 = 0x57;
pub(crate) const KVK_ANSI_KEYPAD_6: u16 = 0x58;
pub(crate) const KVK_ANSI_KEYPAD_7: u16 = 0x59;
pub(crate) const KVK_F20: u16 = 0x5A;
pub(crate) const KVK_ANSI_KEYPAD_8: u16 = 0x5B;
pub(crate) const KVK_ANSI_KEYPAD_9: u16 = 0x5C;
pub(crate) const KVK_JIS_YEN: u16 = 0x5D;
pub(crate) const KVK_JIS_UNDERSCORE: u16 = 0x5E;
pub(crate) const KVK_JIS_KEYPAD_COMMA: u16 = 0x5F;
pub(crate) const KVK_F5: u16 = 0x60;
pub(crate) const KVK_F6: u16 = 0x61;
pub(crate) const KVK_F7: u16 = 0x62;
pub(crate) const KVK_F3: u16 = 0x63;
pub(crate) const KVK_F8: u16 = 0x64;
pub(crate) const KVK_F9: u16 = 0x65;
pub(crate) const KVK_JIS_EISU: u16 = 0x66;
pub(crate) const KVK_F11: u16 = 0x67;
pub(crate) const KVK_JIS_KANA: u16 = 0x68;
pub(crate) const KVK_F13: u16 = 0x69;
pub(crate) const KVK_F16: u16 = 0x6A;
pub(crate) const KVK_F14: u16 = 0x6B;
pub(crate) const KVK_F10: u16 = 0x6D;
pub(crate) const KVK_CONTEXTUAL_MENU: u16 = 0x6E;
pub(crate) const KVK_F12: u16 = 0x6F;
pub(crate) const KVK_F15: u16 = 0x71;
pub(crate) const KVK_HELP: u16 = 0x72;
pub(crate) const KVK_HOME: u16 = 0x73;
pub(crate) const KVK_PAGE_UP: u16 = 0x74;
pub(crate) const KVK_FORWARD_DELETE: u16 = 0x75;
pub(crate) const KVK_F4: u16 = 0x76;
pub(crate) const KVK_END: u16 = 0x77;
pub(crate) const KVK_F2: u16 = 0x78;
pub(crate) const KVK_PAGE_DOWN: u16 = 0x79;
pub(crate) const KVK_F1: u16 = 0x7A;
pub(crate) const KVK_LEFT_ARROW: u16 = 0x7B;
pub(crate) const KVK_RIGHT_ARROW: u16 = 0x7C;
pub(crate) const KVK_DOWN_ARROW: u16 = 0x7D;
pub(crate) const KVK_UP_ARROW: u16 = 0x7E;

// Device-dependent left/right modifier bits (`IOKit/hidsystem/IOLLEvent.h`).
pub(crate) const NX_DEVICE_LCTL_MASK: u64 = 0x0000_0001;
pub(crate) const NX_DEVICE_LSHIFT_MASK: u64 = 0x0000_0002;
pub(crate) const NX_DEVICE_RSHIFT_MASK: u64 = 0x0000_0004;
pub(crate) const NX_DEVICE_LCMD_MASK: u64 = 0x0000_0008;
pub(crate) const NX_DEVICE_RCMD_MASK: u64 = 0x0000_0010;
pub(crate) const NX_DEVICE_LALT_MASK: u64 = 0x0000_0020;
pub(crate) const NX_DEVICE_RALT_MASK: u64 = 0x0000_0040;
pub(crate) const NX_DEVICE_RCTL_MASK: u64 = 0x0000_2000;

/// Modifier keys on macOS emit `kCGEventFlagsChanged` rather than `KeyDown`/`KeyUp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModifierKey {
    LeftShift,
    RightShift,
    LeftControl,
    RightControl,
    LeftOption,
    RightOption,
    LeftCommand,
    RightCommand,
    CapsLock,
}

impl ModifierKey {
    pub(crate) fn from_keycode(keycode: u16) -> Option<Self> {
        Some(match keycode {
            KVK_SHIFT => Self::LeftShift,
            KVK_RIGHT_SHIFT => Self::RightShift,
            KVK_CONTROL => Self::LeftControl,
            KVK_RIGHT_CONTROL => Self::RightControl,
            KVK_OPTION => Self::LeftOption,
            KVK_RIGHT_OPTION => Self::RightOption,
            KVK_COMMAND => Self::LeftCommand,
            KVK_RIGHT_COMMAND => Self::RightCommand,
            KVK_CAPS_LOCK => Self::CapsLock,
            _ => return None,
        })
    }
}

/// Held left/right modifiers and Caps Lock toggle state, turned into `CGEventFlags`
/// attached to every posted keyboard, mouse, and scroll event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModifierState {
    lshift: bool,
    rshift: bool,
    lctrl: bool,
    rctrl: bool,
    lopt: bool,
    ropt: bool,
    lcmd: bool,
    rcmd: bool,
    caps_lock: bool,
}

impl ModifierState {
    pub(crate) fn with_caps_lock(caps_lock: bool) -> Self {
        Self {
            caps_lock,
            ..Self::default()
        }
    }

    /// Updates held state for `modifier` and returns the new `CGEventFlags` bitmask.
    pub(crate) fn apply(&mut self, modifier: ModifierKey, down: bool) -> u64 {
        match modifier {
            ModifierKey::LeftShift => self.lshift = down,
            ModifierKey::RightShift => self.rshift = down,
            ModifierKey::LeftControl => self.lctrl = down,
            ModifierKey::RightControl => self.rctrl = down,
            ModifierKey::LeftOption => self.lopt = down,
            ModifierKey::RightOption => self.ropt = down,
            ModifierKey::LeftCommand => self.lcmd = down,
            ModifierKey::RightCommand => self.rcmd = down,
            // Caps Lock toggles on press; releasing the physical key leaves the lock state intact.
            ModifierKey::CapsLock => {
                if down {
                    self.caps_lock = !self.caps_lock;
                }
            }
        }
        self.flags()
    }

    /// Current modifier flag bitmask (both device-independent and side-specific bits).
    pub(crate) fn flags(&self) -> u64 {
        let mut bits = 0u64;
        if self.caps_lock {
            bits |= CGEventFlags::MaskAlphaShift.bits();
        }
        if self.lshift || self.rshift {
            bits |= CGEventFlags::MaskShift.bits();
        }
        if self.lshift {
            bits |= NX_DEVICE_LSHIFT_MASK;
        }
        if self.rshift {
            bits |= NX_DEVICE_RSHIFT_MASK;
        }
        if self.lctrl || self.rctrl {
            bits |= CGEventFlags::MaskControl.bits();
        }
        if self.lctrl {
            bits |= NX_DEVICE_LCTL_MASK;
        }
        if self.rctrl {
            bits |= NX_DEVICE_RCTL_MASK;
        }
        if self.lopt || self.ropt {
            bits |= CGEventFlags::MaskAlternate.bits();
        }
        if self.lopt {
            bits |= NX_DEVICE_LALT_MASK;
        }
        if self.ropt {
            bits |= NX_DEVICE_RALT_MASK;
        }
        if self.lcmd || self.rcmd {
            bits |= CGEventFlags::MaskCommand.bits();
        }
        if self.lcmd {
            bits |= NX_DEVICE_LCMD_MASK;
        }
        if self.rcmd {
            bits |= NX_DEVICE_RCMD_MASK;
        }
        bits
    }
}

/// Extra key-specific `CGEventFlags` macOS sets on keypad, arrow, navigation, and function keys.
pub(crate) fn key_extra_flags(keycode: u16) -> u64 {
    let mut bits = 0u64;
    if matches!(
        keycode,
        KVK_ANSI_KEYPAD_DECIMAL
            | KVK_ANSI_KEYPAD_MULTIPLY
            | KVK_ANSI_KEYPAD_PLUS
            | KVK_ANSI_KEYPAD_CLEAR
            | KVK_ANSI_KEYPAD_DIVIDE
            | KVK_ANSI_KEYPAD_ENTER
            | KVK_ANSI_KEYPAD_MINUS
            | KVK_ANSI_KEYPAD_EQUALS
            | KVK_ANSI_KEYPAD_0
            | KVK_ANSI_KEYPAD_1
            | KVK_ANSI_KEYPAD_2
            | KVK_ANSI_KEYPAD_3
            | KVK_ANSI_KEYPAD_4
            | KVK_ANSI_KEYPAD_5
            | KVK_ANSI_KEYPAD_6
            | KVK_ANSI_KEYPAD_7
            | KVK_ANSI_KEYPAD_8
            | KVK_ANSI_KEYPAD_9
            | KVK_JIS_KEYPAD_COMMA
            | KVK_LEFT_ARROW
            | KVK_RIGHT_ARROW
            | KVK_DOWN_ARROW
            | KVK_UP_ARROW
    ) {
        bits |= CGEventFlags::MaskNumericPad.bits();
    }
    if matches!(
        keycode,
        KVK_F1
            | KVK_F2
            | KVK_F3
            | KVK_F4
            | KVK_F5
            | KVK_F6
            | KVK_F7
            | KVK_F8
            | KVK_F9
            | KVK_F10
            | KVK_F11
            | KVK_F12
            | KVK_F13
            | KVK_F14
            | KVK_F15
            | KVK_F16
            | KVK_F17
            | KVK_F18
            | KVK_F19
            | KVK_F20
            | KVK_HELP
            | KVK_HOME
            | KVK_PAGE_UP
            | KVK_FORWARD_DELETE
            | KVK_END
            | KVK_PAGE_DOWN
            | KVK_LEFT_ARROW
            | KVK_RIGHT_ARROW
            | KVK_DOWN_ARROW
            | KVK_UP_ARROW
    ) {
        bits |= CGEventFlags::MaskSecondaryFn.bits();
    }
    bits
}

/// Maps a session key record (`Key::Scan` or `Key::Virtual`, plus `extended`) to its macOS `CGKeyCode`.
pub(crate) fn mac_keycode(code: Key, extended: bool) -> Option<u16> {
    match code {
        Key::Scan(scan) => scan_to_mac(scan, extended),
        Key::Virtual(vk) => vk_to_mac(vk, extended),
    }
}

/// Maps a PS/2 Set-1 scancode (plus `E0` extended bit) by physical key position to a macOS `CGKeyCode`.
pub(crate) fn scan_to_mac(scan: u16, extended: bool) -> Option<u16> {
    if extended {
        return Some(match scan {
            0x1C => KVK_ANSI_KEYPAD_ENTER,
            0x1D => KVK_RIGHT_CONTROL,
            0x20 => KVK_MUTE,
            0x2E => KVK_VOLUME_DOWN,
            0x30 => KVK_VOLUME_UP,
            0x35 => KVK_ANSI_KEYPAD_DIVIDE,
            0x37 => KVK_F13, // Print Screen -> F13 on Apple keyboards
            0x38 => KVK_RIGHT_OPTION,
            0x45 => KVK_ANSI_KEYPAD_CLEAR, // Num Lock -> Keypad Clear
            0x46 => KVK_F15,               // Ctrl+Break / Pause -> F15
            0x47 => KVK_HOME,
            0x48 => KVK_UP_ARROW,
            0x49 => KVK_PAGE_UP,
            0x4B => KVK_LEFT_ARROW,
            0x4D => KVK_RIGHT_ARROW,
            0x4F => KVK_END,
            0x50 => KVK_DOWN_ARROW,
            0x51 => KVK_PAGE_DOWN,
            0x52 => KVK_HELP, // Insert -> Help on Apple keyboards
            0x53 => KVK_FORWARD_DELETE,
            0x5B => KVK_COMMAND,       // Left Win -> Left Command
            0x5C => KVK_RIGHT_COMMAND, // Right Win -> Right Command
            0x5D => KVK_CONTEXTUAL_MENU,
            _ => return None,
        });
    }
    Some(match scan {
        0x01 => KVK_ESCAPE,
        0x02 => KVK_ANSI_1,
        0x03 => KVK_ANSI_2,
        0x04 => KVK_ANSI_3,
        0x05 => KVK_ANSI_4,
        0x06 => KVK_ANSI_5,
        0x07 => KVK_ANSI_6,
        0x08 => KVK_ANSI_7,
        0x09 => KVK_ANSI_8,
        0x0A => KVK_ANSI_9,
        0x0B => KVK_ANSI_0,
        0x0C => KVK_ANSI_MINUS,
        0x0D => KVK_ANSI_EQUAL,
        0x0E => KVK_DELETE,
        0x0F => KVK_TAB,
        0x10 => KVK_ANSI_Q,
        0x11 => KVK_ANSI_W,
        0x12 => KVK_ANSI_E,
        0x13 => KVK_ANSI_R,
        0x14 => KVK_ANSI_T,
        0x15 => KVK_ANSI_Y,
        0x16 => KVK_ANSI_U,
        0x17 => KVK_ANSI_I,
        0x18 => KVK_ANSI_O,
        0x19 => KVK_ANSI_P,
        0x1A => KVK_ANSI_LEFT_BRACKET,
        0x1B => KVK_ANSI_RIGHT_BRACKET,
        0x1C => KVK_RETURN,
        0x1D => KVK_CONTROL,
        0x1E => KVK_ANSI_A,
        0x1F => KVK_ANSI_S,
        0x20 => KVK_ANSI_D,
        0x21 => KVK_ANSI_F,
        0x22 => KVK_ANSI_G,
        0x23 => KVK_ANSI_H,
        0x24 => KVK_ANSI_J,
        0x25 => KVK_ANSI_K,
        0x26 => KVK_ANSI_L,
        0x27 => KVK_ANSI_SEMICOLON,
        0x28 => KVK_ANSI_QUOTE,
        0x29 => KVK_ANSI_GRAVE,
        0x2A => KVK_SHIFT,
        0x2B => KVK_ANSI_BACKSLASH,
        0x2C => KVK_ANSI_Z,
        0x2D => KVK_ANSI_X,
        0x2E => KVK_ANSI_C,
        0x2F => KVK_ANSI_V,
        0x30 => KVK_ANSI_B,
        0x31 => KVK_ANSI_N,
        0x32 => KVK_ANSI_M,
        0x33 => KVK_ANSI_COMMA,
        0x34 => KVK_ANSI_PERIOD,
        0x35 => KVK_ANSI_SLASH,
        0x36 => KVK_RIGHT_SHIFT,
        0x37 => KVK_ANSI_KEYPAD_MULTIPLY,
        0x38 => KVK_OPTION, // Left Alt -> Left Option
        0x39 => KVK_SPACE,
        0x3A => KVK_CAPS_LOCK,
        0x3B => KVK_F1,
        0x3C => KVK_F2,
        0x3D => KVK_F3,
        0x3E => KVK_F4,
        0x3F => KVK_F5,
        0x40 => KVK_F6,
        0x41 => KVK_F7,
        0x42 => KVK_F8,
        0x43 => KVK_F9,
        0x44 => KVK_F10,
        0x45 => KVK_ANSI_KEYPAD_CLEAR,
        0x46 => KVK_F14, // Scroll Lock -> F14 on Apple keyboards
        0x47 => KVK_ANSI_KEYPAD_7,
        0x48 => KVK_ANSI_KEYPAD_8,
        0x49 => KVK_ANSI_KEYPAD_9,
        0x4A => KVK_ANSI_KEYPAD_MINUS,
        0x4B => KVK_ANSI_KEYPAD_4,
        0x4C => KVK_ANSI_KEYPAD_5,
        0x4D => KVK_ANSI_KEYPAD_6,
        0x4E => KVK_ANSI_KEYPAD_PLUS,
        0x4F => KVK_ANSI_KEYPAD_1,
        0x50 => KVK_ANSI_KEYPAD_2,
        0x51 => KVK_ANSI_KEYPAD_3,
        0x52 => KVK_ANSI_KEYPAD_0,
        0x53 => KVK_ANSI_KEYPAD_DECIMAL,
        0x54 => KVK_F13, // SysRq / Print Screen
        0x56 => KVK_ISO_SECTION,
        0x57 => KVK_F11,
        0x58 => KVK_F12,
        0x59 => KVK_ANSI_KEYPAD_EQUALS,
        0x5B => KVK_COMMAND,
        0x5C => KVK_RIGHT_COMMAND,
        0x5D => KVK_CONTEXTUAL_MENU,
        0x63 => KVK_HELP, // VK_HELP entry in SCANCODES
        0x64 => KVK_F13,
        0x65 => KVK_F14,
        0x66 => KVK_F15,
        0x67 => KVK_F16,
        0x68 => KVK_F17,
        0x69 => KVK_F18,
        0x6A => KVK_F19,
        0x6B => KVK_F20,
        0x70 => KVK_JIS_KANA,
        0x73 => KVK_JIS_UNDERSCORE,
        0x79 => KVK_JIS_KANA,
        0x7B => KVK_JIS_EISU,
        0x7D => KVK_JIS_YEN,
        0x7E => KVK_JIS_KEYPAD_COMMA,
        _ => return None,
    })
}

/// Maps a Windows Virtual-Key (`VK_*`) by physical position on a US keyboard to a macOS `CGKeyCode`.
pub(crate) fn vk_to_mac(vk: u16, extended: bool) -> Option<u16> {
    Some(match vk {
        0x03 => KVK_F15, // VK_CANCEL (Break)
        0x08 => KVK_DELETE,
        0x09 => KVK_TAB,
        0x0C => KVK_ANSI_KEYPAD_CLEAR,
        0x0D => {
            if extended {
                KVK_ANSI_KEYPAD_ENTER
            } else {
                KVK_RETURN
            }
        }
        0x10 | 0xA0 => KVK_SHIFT,
        0xA1 => KVK_RIGHT_SHIFT,
        0x11 | 0xA2 => KVK_CONTROL,
        0xA3 => KVK_RIGHT_CONTROL,
        0x12 | 0xA4 => KVK_OPTION,
        0xA5 => KVK_RIGHT_OPTION,
        0x13 => KVK_F15, // VK_PAUSE
        0x14 => KVK_CAPS_LOCK,
        0x15 | 0x1C | 0xF2 => KVK_JIS_KANA,
        0x19 | 0x1D => KVK_JIS_EISU,
        0x1B => KVK_ESCAPE,
        0x20 => KVK_SPACE,
        0x21 => KVK_PAGE_UP,
        0x22 => KVK_PAGE_DOWN,
        0x23 => KVK_END,
        0x24 => KVK_HOME,
        0x25 => KVK_LEFT_ARROW,
        0x26 => KVK_UP_ARROW,
        0x27 => KVK_RIGHT_ARROW,
        0x28 => KVK_DOWN_ARROW,
        0x2C => KVK_F13, // VK_SNAPSHOT (Print Screen)
        0x2D | 0x2F => KVK_HELP,
        0x2E => KVK_FORWARD_DELETE,
        0x30 => KVK_ANSI_0,
        0x31 => KVK_ANSI_1,
        0x32 => KVK_ANSI_2,
        0x33 => KVK_ANSI_3,
        0x34 => KVK_ANSI_4,
        0x35 => KVK_ANSI_5,
        0x36 => KVK_ANSI_6,
        0x37 => KVK_ANSI_7,
        0x38 => KVK_ANSI_8,
        0x39 => KVK_ANSI_9,
        0x41 => KVK_ANSI_A,
        0x42 => KVK_ANSI_B,
        0x43 => KVK_ANSI_C,
        0x44 => KVK_ANSI_D,
        0x45 => KVK_ANSI_E,
        0x46 => KVK_ANSI_F,
        0x47 => KVK_ANSI_G,
        0x48 => KVK_ANSI_H,
        0x49 => KVK_ANSI_I,
        0x4A => KVK_ANSI_J,
        0x4B => KVK_ANSI_K,
        0x4C => KVK_ANSI_L,
        0x4D => KVK_ANSI_M,
        0x4E => KVK_ANSI_N,
        0x4F => KVK_ANSI_O,
        0x50 => KVK_ANSI_P,
        0x51 => KVK_ANSI_Q,
        0x52 => KVK_ANSI_R,
        0x53 => KVK_ANSI_S,
        0x54 => KVK_ANSI_T,
        0x55 => KVK_ANSI_U,
        0x56 => KVK_ANSI_V,
        0x57 => KVK_ANSI_W,
        0x58 => KVK_ANSI_X,
        0x59 => KVK_ANSI_Y,
        0x5A => KVK_ANSI_Z,
        0x5B => KVK_COMMAND,
        0x5C => KVK_RIGHT_COMMAND,
        0x5D => KVK_CONTEXTUAL_MENU,
        0x60 => KVK_ANSI_KEYPAD_0,
        0x61 => KVK_ANSI_KEYPAD_1,
        0x62 => KVK_ANSI_KEYPAD_2,
        0x63 => KVK_ANSI_KEYPAD_3,
        0x64 => KVK_ANSI_KEYPAD_4,
        0x65 => KVK_ANSI_KEYPAD_5,
        0x66 => KVK_ANSI_KEYPAD_6,
        0x67 => KVK_ANSI_KEYPAD_7,
        0x68 => KVK_ANSI_KEYPAD_8,
        0x69 => KVK_ANSI_KEYPAD_9,
        0x6A => KVK_ANSI_KEYPAD_MULTIPLY,
        0x6B => KVK_ANSI_KEYPAD_PLUS,
        0x6C => KVK_ANSI_KEYPAD_ENTER,
        0x6D => KVK_ANSI_KEYPAD_MINUS,
        0x6E => KVK_ANSI_KEYPAD_DECIMAL,
        0x6F => KVK_ANSI_KEYPAD_DIVIDE,
        0x70 => KVK_F1,
        0x71 => KVK_F2,
        0x72 => KVK_F3,
        0x73 => KVK_F4,
        0x74 => KVK_F5,
        0x75 => KVK_F6,
        0x76 => KVK_F7,
        0x77 => KVK_F8,
        0x78 => KVK_F9,
        0x79 => KVK_F10,
        0x7A => KVK_F11,
        0x7B => KVK_F12,
        0x7C => KVK_F13,
        0x7D => KVK_F14,
        0x7E => KVK_F15,
        0x7F => KVK_F16,
        0x80 => KVK_F17,
        0x81 => KVK_F18,
        0x82 => KVK_F19,
        0x83 => KVK_F20,
        0x90 => KVK_ANSI_KEYPAD_CLEAR,
        0x91 => KVK_F14,
        0x92 => KVK_ANSI_KEYPAD_EQUALS,
        0xAD => KVK_MUTE,
        0xAE => KVK_VOLUME_DOWN,
        0xAF => KVK_VOLUME_UP,
        0xBA => KVK_ANSI_SEMICOLON,
        0xBB => KVK_ANSI_EQUAL,
        0xBC => KVK_ANSI_COMMA,
        0xBD => KVK_ANSI_MINUS,
        0xBE => KVK_ANSI_PERIOD,
        0xBF => KVK_ANSI_SLASH,
        0xC0 => KVK_ANSI_GRAVE,
        0xC1 => KVK_JIS_UNDERSCORE,
        0xC2 => KVK_JIS_KEYPAD_COMMA,
        0xDB => KVK_ANSI_LEFT_BRACKET,
        0xDC => KVK_ANSI_BACKSLASH,
        0xDD => KVK_ANSI_RIGHT_BRACKET,
        0xDE => KVK_ANSI_QUOTE,
        0xE2 => KVK_ISO_SECTION,
        _ => return None,
    })
}
