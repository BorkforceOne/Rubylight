//! The display restore hotkey (`dd_snapshot_restore_hotkey`), parsed as a single
//! chord string (e.g. `Ctrl+Alt+Shift+F9`, `Win+F12`, `None+F9`, or a bare key
//! such as `F9` which defaults to `Ctrl+Alt+Shift` for backwards compatibility).
use butterpollo_config::config::{Config, unquote};

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;
const DEFAULT_MODIFIERS: u32 = MOD_CONTROL | MOD_ALT | MOD_SHIFT;

/// The key and modifiers to register, or `None` when the hotkey is off.
pub fn restore_hotkey(config: &Config) -> Option<(u32, u32)> {
    parse_chord(config.get("dd_snapshot_restore_hotkey", ""))
}

/// Parse a display restore hotkey chord string into `(virtual_key, modifiers)`.
///
/// Accepts `Ctrl+Alt+Shift+F9`, `Win+R`, `None+F9` (explicitly no modifiers),
/// or a bare key (`F9`, `0x2E`) which defaults to `Ctrl+Alt+Shift`.
pub fn parse_chord(value: &str) -> Option<(u32, u32)> {
    let trimmed = unquote(value.trim()).trim();
    if trimmed.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = trimmed
        .split(|c: char| c.is_whitespace() || matches!(c, '+' | '|' | ',' | ';'))
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    if tokens.len() == 1 {
        let key = key_code(tokens[0]);
        return (key != 0).then_some((key, DEFAULT_MODIFIERS));
    }
    let mut mods = 0u32;
    let mut saw_modifier_token = false;
    let mut key = 0u32;
    for token in tokens {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => {
                mods |= MOD_CONTROL;
                saw_modifier_token = true;
            }
            "alt" => {
                mods |= MOD_ALT;
                saw_modifier_token = true;
            }
            "shift" => {
                mods |= MOD_SHIFT;
                saw_modifier_token = true;
            }
            "win" | "windows" | "meta" => {
                mods |= MOD_WIN;
                saw_modifier_token = true;
            }
            "default" => {
                mods |= DEFAULT_MODIFIERS;
                saw_modifier_token = true;
            }
            "none" | "off" | "disabled" => {
                saw_modifier_token = true;
            }
            _ => {
                let code = key_code(token);
                if code != 0 && key == 0 {
                    key = code;
                }
            }
        }
    }
    let final_mods = if saw_modifier_token {
        mods
    } else {
        DEFAULT_MODIFIERS
    };
    (key != 0).then_some((key, final_mods))
}

/// A virtual-key code: `F1`–`F24`, a letter or digit, `0x..` or a decimal
/// code, with an optional `VK_` prefix. 0 means off.
pub fn key_code(value: &str) -> u32 {
    let lower = value.trim().to_ascii_lowercase();
    // "0" is Vibepollo's stored default, so it means off rather than the 0 key.
    if matches!(lower.as_str(), "" | "0" | "disabled" | "none" | "off") {
        return 0;
    }
    let lower = lower.strip_prefix("vk_").unwrap_or(&lower);
    let valid = |code: u32| if (1..=0xff).contains(&code) { code } else { 0 };
    if let Some(hex) = lower.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).map_or(0, valid);
    }
    if let Some(number) = lower.strip_prefix('f')
        && let Ok(n @ 1..=24) = number.parse::<u32>()
    {
        return 0x70 + n - 1;
    }
    if let [c] = lower.as_bytes() {
        if c.is_ascii_lowercase() {
            return u32::from(c.to_ascii_uppercase());
        }
        if c.is_ascii_digit() {
            return u32::from(*c);
        }
    }
    lower.parse().map_or(0, valid)
}
/// `ctrl+alt+shift`, `win`, ... separated by spaces, `+`, `|`, `,` or `;`.
pub fn modifiers(value: &str) -> u32 {
    let lower = value.trim().to_ascii_lowercase();
    match lower.as_str() {
        "default" => return DEFAULT_MODIFIERS,
        "" | "disabled" | "none" | "off" => return 0,
        _ => {}
    }
    lower
        .split(|c: char| c.is_whitespace() || matches!(c, '+' | '|' | ',' | ';'))
        .map(|token| match token {
            "ctrl" | "control" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            "win" | "windows" | "meta" => MOD_WIN,
            _ => 0,
        })
        .fold(0, |all, modifier| all | modifier)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_and_modifiers_read_like_vibepollo() {
        assert_eq!(key_code("F12"), 0x7b);
        assert_eq!(key_code("vk_f1"), 0x70);
        assert_eq!(key_code("r"), u32::from(b'R'));
        assert_eq!(key_code("7"), u32::from(b'7'));
        assert_eq!(key_code("0x2E"), 0x2e);
        assert_eq!(key_code("46"), 46);
        for off in ["", "off", "None", "0", "0x100", "f25", "pause"] {
            assert_eq!(key_code(off), 0, "{off}");
        }
        assert_eq!(modifiers("Ctrl+Alt"), MOD_CONTROL | MOD_ALT);
        assert_eq!(modifiers("win; shift"), MOD_WIN | MOD_SHIFT);
        assert_eq!(modifiers("default"), DEFAULT_MODIFIERS);
        assert_eq!(modifiers("none"), 0);
        // Bare key defaults to Ctrl+Alt+Shift for backwards compatibility.
        let config = Config::parse("dd_snapshot_restore_hotkey=F9\n").unwrap();
        assert_eq!(restore_hotkey(&config), Some((0x78, DEFAULT_MODIFIERS)));
        assert_eq!(restore_hotkey(&Config::default()), None);
        // Single-string chords parse modifiers + key directly.
        assert_eq!(
            parse_chord("Ctrl+Alt+F9"),
            Some((0x78, MOD_CONTROL | MOD_ALT))
        );
        assert_eq!(
            parse_chord("Win+Shift+R"),
            Some((u32::from(b'R'), MOD_WIN | MOD_SHIFT))
        );
        assert_eq!(parse_chord("None+F12"), Some((0x7b, 0)));
        assert_eq!(
            parse_chord("Ctrl+Alt+Shift+0x2E"),
            Some((0x2e, DEFAULT_MODIFIERS))
        );
        assert_eq!(parse_chord("off"), None);
        // Folded legacy pair from Config::parse resolves identically.
        let folded = Config::parse(
            "dd_snapshot_restore_hotkey=F9\ndd_snapshot_restore_hotkey_modifiers=ctrl+alt\n",
        )
        .unwrap();
        assert_eq!(restore_hotkey(&folded), Some((0x78, MOD_CONTROL | MOD_ALT)));
        let single_key = Config::parse(
            "dd_snapshot_restore_hotkey=F9\ndd_snapshot_restore_hotkey_modifiers=none\n",
        )
        .unwrap();
        assert_eq!(restore_hotkey(&single_key), Some((0x78, 0)));
    }
}
