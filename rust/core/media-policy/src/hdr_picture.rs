//! Games that switch HDR on through the graphics card's own interface (NVIDIA's NVAPI, AMD's AGS)
//! instead of Windows.
//!
//! They cause two problems. Those interfaces only know displays connected to the card, so on a
//! virtual display the game's HDR switch stays grey ([`GAMES`], [`Plan`]). And on a real HDR
//! display the game's 10-bit HDR10 picture (PQ, BT.2020) names no colour space, so Windows takes
//! it for sRGB and composes it that way: the stream looks washed out. The setting [`SETTING`]
//! has the stream read it as HDR10 again; [`Check`] only suggests that, from the picture.
//!
//! Interfaces: `NvAPI_Disp_GetHdrCapabilities` and `NvAPI_Disp_HdrColorControl` in NVIDIA's
//! nvapi.h, `AGSDisplayInfo::HDR10` and `agsSetDisplayMode` in AMD's amd_ags.h (both MIT; nothing
//! is taken from them). Design: `docs/designs/41-hdr-picture.md`.

use butterpollo_config::config::Config;

/// `windows` (the default) or [`HDR10`].
pub const SETTING: &str = "hdr_picture";
/// The game's picture is HDR10 whatever Windows says.
pub const HDR10: &str = "hdr10";

/// Whether the player chose to have this stream's game read as HDR10.
pub fn chosen(config: &Config) -> bool {
    config.get(SETTING, "windows") == HDR10
}

/// A game known to ask the graphics card for an HDR display.
#[derive(Debug, PartialEq, Eq)]
pub struct Game {
    pub steam: u32,
    /// Its program, without a path.
    program: Option<&'static str>,
    /// Its name in lower-case letters and digits, for a copy from another store. `None` where
    /// another game has the same name (the first Resident Evil 2 and 3).
    title: Option<&'static str>,
}

/// Reported by players (sources in `docs/designs/41-hdr-picture.md`). A game that asks Windows
/// does not belong here.
pub const GAMES: &[Game] = &[
    game(1_245_620, Some("eldenring.exe"), Some("eldenring")),
    game(814_380, Some("sekiro.exe"), Some("sekiroshadowsdietwice")),
    game(
        1_888_160,
        Some("armoredcore6.exe"),
        Some("armoredcorevifiresofrubicon"),
    ),
    game(883_710, Some("re2.exe"), None),
    game(952_060, Some("re3.exe"), None),
    game(801_800, None, Some("atomfall")),
];

const fn game(steam: u32, program: Option<&'static str>, title: Option<&'static str>) -> Game {
    Game {
        steam,
        program,
        title,
    }
}

/// The game of [`GAMES`] an app is, by its Steam id, else its program (a path or a name), else
/// its name in the library.
pub fn known(steam: Option<u32>, program: Option<&str>, name: &str) -> Option<&'static Game> {
    if let Some(steam) = steam {
        return GAMES.iter().find(|game| game.steam == steam);
    }
    let program = program
        .and_then(|path| path.trim_matches('"').rsplit(['\\', '/']).next())
        .unwrap_or_default();
    let title: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    GAMES.iter().find(|game| {
        game.program
            .is_some_and(|known| known.eq_ignore_ascii_case(program))
            || game.title.is_some_and(|known| known == title)
    })
}

/// Whether a picture is relabelled as HDR10 now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// The setting, or the remedy tried for this stream.
    pub chosen: bool,
    /// The picture is FP16, the only form the codes survive Windows' composition in.
    pub fp16: bool,
    /// The game's own fullscreen window is in front right now. The desktop, a launcher or
    /// another program is ordinary sRGB: read as HDR10, its white would be 10000 nits.
    pub game_in_front: bool,
    /// The stream can carry the result: it is HDR, or tone-maps HDR to SDR.
    pub carries_hdr: bool,
    /// The streamed display is a real one; `None` while Windows does not say. On a virtual one
    /// the game cannot turn HDR on, so its picture is ordinary.
    pub real_display: Option<bool>,
    /// Windows composes that display in HDR. Without it, as on another monitor after the HDR one
    /// was unplugged, the game's picture is ordinary too.
    pub windows_hdr: Option<bool>,
}

/// The choice is saved for the game, so it meets every display the game is streamed from. What
/// Windows does not say counts as no: colors stay washed out instead of blinding.
pub fn reads_as_hdr10(look: Look) -> bool {
    look.chosen
        && look.fp16
        && look.game_in_front
        && look.carries_hdr
        && look.real_display == Some(true)
        && look.windows_hdr == Some(true)
}

/// Whether the check runs: for a game of [`GAMES`] (`known`) only. Told apart by its picture alone,
/// an ordinary dark game could be taken for HDR10, and following that hint would make it blinding.
/// Only a display connected to an AMD or NVIDIA card can show such a picture, so every virtual
/// display is left out.
pub fn check_applies(
    known: bool,
    chosen: bool,
    real_display: bool,
    windows_hdr: Option<bool>,
    vendor: u32,
) -> bool {
    const AMD: u32 = 0x1002;
    const NVIDIA: u32 = 0x10de;
    known && !chosen && real_display && windows_hdr == Some(true) && matches!(vendor, AMD | NVIDIA)
}

/// Whether the player is told that the game needs a real HDR display: a game of [`GAMES`]
/// (`known`) in an HDR stream of a virtual one. Not with RTX HDR, which makes the game's SDR
/// picture HDR: the player already has an answer.
pub fn needs_real_display(
    hdr_stream: bool,
    rtx_hdr: bool,
    known: bool,
    real_display: Option<bool>,
) -> bool {
    hdr_stream && !rtx_hdr && known && real_display == Some(false)
}

/// What [`Check`] makes of the game's pictures so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Verdict {
    #[default]
    Unsure,
    /// They fit HDR10 codes taken for sRGB, and nothing contradicts it.
    LooksHdr10,
    /// They cannot be HDR10, or only by a stretch.
    Ordinary,
}

/// Looks for HDR10 codes in pictures Windows composed as sRGB, from a few rows of pixels about
/// once a second.
///
/// PQ spends its codes on 10000 nits, so a game's white is near code 0.58 and its highlights
/// seldom pass 0.85, while an ordinary picture has text or a sky near 1. And colours made for
/// BT.709 screens stay inside BT.709 once read as BT.2020 PQ, which the saturated colours of an
/// ordinary picture do not. An ordinary picture that shows neither white nor strong colours still
/// looks alike, which is why this runs for known games only and only ever suggests.
#[derive(Clone, Debug, Default)]
pub struct Check {
    samples: u32,
    bright: u32,
    peak: f32,
    coloured: u32,
    inside: u32,
    ordinary: bool,
}

impl Check {
    /// Pictures before a verdict, about one a second.
    pub const PICTURES: u32 = 30;
    /// Pixels a picture needs to count.
    pub const MIN_PIXELS: usize = 1024;
    const MIN_COLOURED: u32 = 1000;

    /// Adds one picture's pixels, in scRGB as captured. `white_scale` is Windows' SDR brightness
    /// over 80 nits.
    pub fn observe(&mut self, pixels: &[[f32; 3]], white_scale: f32) {
        if self.ordinary
            || pixels.len() < Self::MIN_PIXELS
            || !white_scale.is_normal()
            || white_scale < 0.
        {
            return;
        }
        let (mut beyond, mut bright, mut peaks) =
            (0usize, 0usize, Vec::with_capacity(pixels.len()));
        let (mut coloured, mut inside) = (0u32, 0u32);
        for pixel in pixels {
            let linear = pixel.map(|value| value / white_scale);
            // Codes taken for sRGB end at white and are never negative.
            if linear
                .iter()
                .any(|v| !v.is_finite() || *v > 1.02 || *v < -0.01)
            {
                beyond += 1;
                continue;
            }
            let codes = linear.map(srgb_code);
            let high = codes.iter().copied().fold(0., f32::max);
            let low = codes.iter().copied().fold(1., f32::min);
            peaks.push(high);
            bright += usize::from(high > 0.9);
            if high > 0.25 && high - low > 0.05 {
                coloured += 1;
                inside += u32::from(inside_bt709(codes.map(pq_light)));
            }
        }
        if beyond * 1000 > pixels.len() {
            // Windows was told of light above white: this picture has a colour space.
            self.ordinary = true;
            return;
        }
        self.samples += 1;
        self.bright += u32::from(bright * 500 > pixels.len());
        self.coloured += coloured;
        self.inside += inside;
        // The brightest but for one pixel in a thousand.
        let skip = peaks.len() / 1000;
        let at = peaks.len() - 1 - skip;
        self.peak = self
            .peak
            .max(*peaks.select_nth_unstable_by(at, f32::total_cmp).1);
        if self.bright >= 3 || (self.coloured >= Self::MIN_COLOURED && self.inside_share() < 0.85) {
            self.ordinary = true;
        }
    }

    fn inside_share(&self) -> f32 {
        self.inside as f32 / self.coloured.max(1) as f32
    }

    pub fn verdict(&self) -> Verdict {
        if self.ordinary {
            Verdict::Ordinary
        } else if self.samples >= Self::PICTURES
            && (0.5..=0.9).contains(&self.peak)
            && self.coloured >= Self::MIN_COLOURED
            && self.inside_share() >= 0.95
        {
            Verdict::LooksHdr10
        } else {
            Verdict::Unsure
        }
    }
}

fn srgb_code(linear: f32) -> f32 {
    let linear = linear.clamp(0., 1.);
    if linear <= 0.0031308 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1. / 2.4) - 0.055
    }
}

/// ST.2084's EOTF, 1.0 = 10000 nits.
fn pq_light(code: f32) -> f32 {
    let p = code.clamp(0., 1.).powf(32. / 2523.);
    ((p - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * p).max(1e-6)).powf(16384. / 2610.)
}

/// Whether BT.2020 light lies inside BT.709, but for rounding.
fn inside_bt709(light: [f32; 3]) -> bool {
    let [r, g, b] = light;
    let rgb = [
        1.660491 * r - 0.587641 * g - 0.072850 * b,
        -0.124550 * r + 1.1329 * g - 0.008349 * b,
        -0.018151 * r - 0.100579 * g + 1.11873 * b,
    ];
    let high = rgb.iter().copied().fold(0., f32::max);
    rgb.iter().all(|v| *v >= -0.02 * high)
}

/// A display as the plan needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    /// What the display settings store for it.
    pub id: String,
    /// Its name for people.
    pub name: String,
    /// Not a virtual display.
    pub real: bool,
    pub hdr: bool,
    pub primary: bool,
}

/// The settings a click on [`Plan::PlayOn`] writes for one game, and its undo puts back.
pub const DISPLAY_OUTPUT: &str = "display-output";
pub const DISPLAY_MODE: &str = "virtual-display-mode";

/// What the player can do about the grey HDR switch of one of [`GAMES`] on this PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// The game already streams from this real HDR display.
    Ready(Screen),
    /// One click plays it there from its next start.
    PlayOn(Screen),
    /// No real HDR display is connected: an HDR monitor, a TV or a dummy plug that reports HDR.
    Connect,
}

/// The plan for a game whose own settings name `output` and turn the virtual display off or not.
pub fn plan(screens: &[Screen], output: Option<&str>, virtual_off: bool) -> Plan {
    let mut usable = screens.iter().filter(|screen| screen.real && screen.hdr);
    let configured = output.filter(|id| !id.is_empty()).and_then(|id| {
        usable
            .clone()
            .find(|screen| screen.id.eq_ignore_ascii_case(id))
    });
    if let Some(screen) = configured {
        return if virtual_off {
            Plan::Ready(screen.clone())
        } else {
            Plan::PlayOn(screen.clone())
        };
    }
    usable
        .clone()
        .find(|screen| screen.primary)
        .or_else(|| usable.next())
        .map_or(Plan::Connect, |screen| Plan::PlayOn(screen.clone()))
}

#[cfg(test)]
mod tests;
