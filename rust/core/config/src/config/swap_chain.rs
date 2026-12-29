//! `virtual_display_d3d12`: how the display driver takes a virtual display's pictures. The one
//! place that reads and writes the setting's words.

use super::{Config, invalid, parse_boolean, unquote};

pub const VIRTUAL_DISPLAY_D3D12: &str = "virtual_display_d3d12";

/// How direct conversion is saved. Not `direct`: Rubylight 8.1.6 and older refuse that word, and a
/// host that went back to one could then no longer save an app or a device's settings that hold it.
/// They read `enable` as On, which is D3D12 with the copy, keep it, and never write it themselves:
/// their consoles save `enabled`. So a host that goes back and forth keeps the choice, and On
/// chosen in between stays On.
pub const DIRECT_CONVERSION: &str = "enable";
/// The word for a person who writes the file or calls the API. Saved as [`DIRECT_CONVERSION`].
const DIRECT: &str = "direct";

/// What the setting asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwapChainChoice {
    #[default]
    Automatic,
    /// D3D12, and the driver may convert the picture for the encoder.
    Direct,
    /// D3D12 with the copy.
    On,
    /// D3D11.
    Off,
}

impl SwapChainChoice {
    pub fn of(config: &Config) -> Self {
        let value = config.get(VIRTUAL_DISPLAY_D3D12, "");
        Self::parse(value).unwrap_or_else(|| {
            invalid(VIRTUAL_DISPLAY_D3D12, value);
            Self::default()
        })
    }

    /// Every other word for On that a switch takes, `enabled` first, is D3D12 with the copy: it was
    /// saved before direct conversion existed.
    pub fn parse(value: &str) -> Option<Self> {
        let word = unquote(value.trim()).trim();
        if word.is_empty() {
            return Some(Self::default());
        }
        if word == "auto" {
            return Some(Self::Automatic);
        }
        let bare = unquote(word);
        if [DIRECT_CONVERSION, DIRECT]
            .iter()
            .any(|direct| bare.eq_ignore_ascii_case(direct))
        {
            return Some(Self::Direct);
        }
        parse_boolean(word).map(|on| if on { Self::On } else { Self::Off })
    }

    /// Whether the driver may convert when the swap chain and capture support it.
    pub fn converts(self) -> bool {
        matches!(self, Self::Automatic | Self::Direct)
    }
}

/// How `value` of `key` is saved, where that is another spelling of direct conversion.
pub(super) fn saved(key: &str, value: &str) -> Option<&'static str> {
    (key == VIRTUAL_DISPLAY_D3D12
        && value != DIRECT_CONVERSION
        && SwapChainChoice::parse(value) == Some(SwapChainChoice::Direct))
    .then_some(DIRECT_CONVERSION)
}
