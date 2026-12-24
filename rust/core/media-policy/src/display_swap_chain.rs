//! Which swap chain the display driver takes a virtual display's pictures from Windows with:
//! D3D11, or the D3D12 copy queue of Windows 11 24H2 (`virtual_display_d3d12`).
//!
//! The copy queue does not wait behind a game that fills the graphics card, which makes a stream
//! beside such a game smoother on RDNA 3. On an RX 9070 XT it slowed 4K HDR down (issue #256), and
//! nothing is known about the other cards. So Automatic turns it on for RDNA 3 only, and stays on
//! D3D11 wherever something is not certain, and where the display driver encodes the pictures itself. The choice is made when a display is created. A display
//! that fails with the copy queue is created again on D3D11 and stays there until the host restarts
//! ([`Ledger`]).
//!
//! The copy's GPU priority is chosen with it ([`CopyPriority`]): the driver always copies first on
//! AMD, and on NVIDIA when the host asks for it.

use crate::encoder_gpu::{AMD_VENDOR, is_nvidia};
use butterpollo_config::config::Config;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

/// The setting that chooses the swap chain.
pub const SETTING: &str = "virtual_display_d3d12";
/// Windows 11 24H2, the first Windows with D3D12 swap chains for display drivers (IddCx 1.11).
pub const FIRST_BUILD: u32 = 26100;
/// How long a display may stay without its first picture after Windows gave it a swap chain.
/// Windows often assigns the first one twice, which took well under a second.
pub const FIRST_PICTURE: Duration = Duration::from_secs(3);
/// An encoder that stops answering this soon after a display was created with the highest copy
/// priority ends that priority. Later, a game or the graphics driver is the likelier cause.
const SOON: Duration = Duration::from_secs(10 * 60);
/// The host's own device and the driver's report the same loss moments apart.
const SAME_LOSS: Duration = Duration::from_secs(2);

/// PCI device IDs of the RDNA 3 graphics cards (Navi 31, 32 and 33), from the PCI ID database
/// (pci.ids, hwdata 0.414), which names the chip, and libdrm's `amdgpu.ids` (2.4.134), which names
/// the products. The integrated RDNA 3 graphics (Phoenix, Hawk Point), RDNA 3.5 and RDNA 4 are left
/// out on purpose, and so are Navi 32 and 33 parts that are no PC graphics card or have no product
/// name: 0x7460 and 0x7461 (PRO V710, a server card), 0x7481 (Steam Machine), 0x7487 and 0x748b.
///
/// Only the RX 7900 XT (Navi 31) and the Radeon 780M (Phoenix) were measured; Navi 32 and 33 were
/// not. They are in the list because the largest chip of the generation and its integrated graphics
/// behave alike: beside a full card the slowest pictures come 38 to 68 % sooner, and on an idle one a
/// 4K picture takes 0.40 and 0.47 ms longer. All of RDNA 3 has the same generation of copy engine:
/// SDMA 6.0.0 (Navi 31), 6.0.3 (Navi 32), 6.0.2 (Navi 33) and 6.0.1 (Phoenix). The RX 9070 XT,
/// which loses (issue #256), has SDMA 7.0.1. The versions are in the kernel's
/// `Documentation/gpu/amdgpu/dgpu-asic-info-table.csv` and `apu-asic-info-table.csv`.
///
/// In this order: six of Navi 31 (RX 7900 XTX, XT, GRE and M, PRO W7900 and W7800), two of Navi 32
/// (RX 7800 XT, 7700 XT and 7800M, PRO W7700), six of Navi 33 (RX 7600, 7600 XT, 7700S and 7600M, PRO
/// W7600 and W7500).
const RDNA3: [u32; 14] = [
    0x7448, 0x7449, 0x744a, 0x744b, 0x744c, 0x745e, 0x7470, 0x747e, 0x73f0, 0x7480, 0x7483, 0x7489,
    0x7499, 0x749f,
];

/// A graphics card as Windows lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub luid: (u32, i32),
}
impl Card {
    /// Whether this is a known RDNA 3 card, by its PCI IDs and never by its name.
    pub fn rdna3(&self) -> bool {
        self.vendor == AMD_VENDOR && RDNA3.contains(&self.device)
    }
}

/// The card that will render a virtual display: the only one in the PC, or the one the display
/// driver took as its render adapter (`accepted`). None when Windows picks among several.
pub fn rendering(cards: &[Card], accepted: Option<(u32, i32)>) -> Option<&Card> {
    match cards {
        [only] => Some(only),
        several => several.iter().find(|card| Some(card.luid) == accepted),
    }
}

/// The GPU priority the display driver is asked to copy a display's pictures at on an NVIDIA card,
/// beside a game that may fill it. AMD and Intel cards don't depend on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyPriority {
    /// The setting is off, no NVIDIA card can draw the display, or the driver is older.
    #[default]
    Normal,
    Highest,
    /// Normal, because of what happened while a display was copied at the highest.
    Lowered(Lowered),
}
/// What ended the highest copy priority until the host restarts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lowered {
    /// The card was reset or lost.
    CardReset,
    /// The encoder stopped returning pictures, or the whole card stopped answering.
    EncoderStopped,
}
impl CopyPriority {
    /// Whether the setting allows the highest: High GPU priority for capture.
    pub fn wanted(config: &Config) -> bool {
        config.boolean("capture_gpu_priority", true)
    }
    /// For a display that `card` will draw, or one of `cards` where that is not certain. `wanted`:
    /// [`Self::wanted`]; `driver`: the display driver can; `lowered`: [`Ledger::lowered`].
    pub fn choose(
        wanted: bool,
        driver: bool,
        card: Option<&Card>,
        cards: &[Card],
        lowered: Option<Lowered>,
    ) -> Self {
        let nvidia = card.map_or_else(
            || cards.iter().any(|card| is_nvidia(card.vendor)),
            |card| is_nvidia(card.vendor),
        );
        if !(wanted && driver && nvidia) {
            return Self::Normal;
        }
        lowered.map_or(Self::Highest, Self::Lowered)
    }
    /// The warning on the stream's card.
    pub fn warning(self) -> Option<&'static str> {
        match self {
            Self::Normal | Self::Highest => None,
            Self::Lowered(Lowered::CardReset) => Some(
                "The graphics card was reset while the virtual display's picture was copied at the highest GPU priority, so it is copied at normal priority until Rubylight restarts. If this happens again, turn off High GPU priority for capture.",
            ),
            Self::Lowered(Lowered::EncoderStopped) => Some(
                "The encoder stopped answering while the virtual display's picture was copied at the highest GPU priority, so it is copied at normal priority until Rubylight restarts. If this happens again, turn off High GPU priority for capture.",
            ),
        }
    }
}

/// What the setting asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    Automatic,
    On,
    Off,
}
impl Choice {
    /// `true` and `false`, as saved before Automatic existed, are On and Off.
    pub fn of(config: &Config) -> Self {
        match crate::encoder_policy::tristate(config, SETTING, None) {
            None => Self::Automatic,
            Some(true) => Self::On,
            Some(false) => Self::Off,
        }
    }
}

/// What went wrong with a display on the D3D12 copy queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Windows assigned a swap chain, and no picture came.
    NoPicture,
    /// The driver took pictures, and their copies did not finish.
    CopyTimeout,
    /// The graphics device was lost twice.
    DeviceLost,
    /// Windows renders the display on another card than the one Automatic decided for.
    OtherCard,
}
impl Trouble {
    /// The warning on the stream's card.
    pub fn warning(self) -> &'static str {
        match self {
            Self::NoPicture => {
                "The virtual display stayed black with the D3D12 copy queue, so it uses D3D11 until Rubylight restarts. If this happens again, set D3D12 copy queue for virtual displays to Off."
            }
            Self::CopyTimeout => {
                "The D3D12 copy queue stopped delivering the virtual display's picture, so the display uses D3D11 until Rubylight restarts. If this happens again, set D3D12 copy queue for virtual displays to Off."
            }
            Self::DeviceLost => {
                "The graphics card was reset twice while the virtual display used the D3D12 copy queue, so the display uses D3D11 until Rubylight restarts. If this happens again, set D3D12 copy queue for virtual displays to Off."
            }
            Self::OtherCard => {
                "Windows draws the virtual display on another graphics card than expected, so the display uses D3D11 until Rubylight restarts. Choose the card under Graphics card."
            }
        }
    }
}

/// Why a display has the swap chain it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    SetOn,
    SetOff,
    /// The display driver encodes the pictures itself, which it does from D3D11.
    DriverEncodes,
    Rdna3(String),
    NotRdna3(String),
    UnknownCard,
    OldWindows,
    Driver,
    Trouble(Trouble),
}

/// The swap chain of one display, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub d3d12: bool,
    pub why: Why,
    pub priority: CopyPriority,
}
impl Decision {
    /// The log's name of the swap chain.
    pub fn path(&self) -> &'static str {
        path(self.d3d12)
    }
    /// What went wrong, when the display went back to D3D11.
    pub fn trouble(&self) -> Option<Trouble> {
        match self.why {
            Why::Trouble(trouble) => Some(trouble),
            _ => None,
        }
    }
    /// What the console says: which one is active, and why.
    pub fn sentence(&self) -> String {
        match &self.why {
            Why::SetOn => "The virtual display uses the D3D12 copy queue because it is set to On.".into(),
            Why::SetOff => "The virtual display uses D3D11 because the D3D12 copy queue is set to Off.".into(),
            Why::DriverEncodes => "The virtual display uses D3D11, because the display driver encodes its picture itself.".into(),
            Why::Rdna3(gpu) => format!("The virtual display uses the D3D12 copy queue: Automatic turns it on for this graphics card ({gpu}, RDNA 3)."),
            Why::NotRdna3(gpu) => format!("The virtual display uses D3D11: Automatic turns the D3D12 copy queue on for RDNA 3 cards only (Radeon RX 7000), and this PC draws it on {gpu}."),
            Why::UnknownCard => "The virtual display uses D3D11: it is not certain which graphics card draws it. Choose one under Graphics card.".into(),
            Why::OldWindows => "The virtual display uses D3D11: the D3D12 copy queue needs Windows 11 24H2 or later.".into(),
            Why::Driver => "The virtual display uses D3D11: the installed display driver does not offer the D3D12 copy queue on this PC.".into(),
            Why::Trouble(trouble) => trouble.warning().into(),
        }
    }
}

/// What the PC can do.
#[derive(Clone, Copy, Debug)]
pub struct Pc<'a> {
    /// The Windows build; None when it could not be read.
    pub build: Option<u32>,
    /// The installed display driver offers the copy queue, which it asks Windows for.
    pub driver: bool,
    /// The card that will render the display ([`rendering`]).
    pub card: Option<&'a Card>,
    /// The display driver is to encode this display's pictures itself. False where that is off,
    /// was given up or doesn't cover the card or the stream: everything is then as without it.
    pub driver_encodes: bool,
}

/// The swap chain for a display about to be created. A person's choice wins wherever the PC can
/// honour it. Automatic leaves the display on D3D11 when the driver encodes, and otherwise turns
/// the copy queue on only when everything about the PC is known.
pub fn decide(choice: Choice, pc: Pc<'_>, trouble: Option<Trouble>) -> Decision {
    let old = |unknown| pc.build.map_or(unknown, |build| build < FIRST_BUILD);
    let why = match (choice, trouble) {
        (Choice::Off, _) => Why::SetOff,
        (Choice::Automatic, None) if pc.driver_encodes => Why::DriverEncodes,
        (_, Some(trouble)) => Why::Trouble(trouble),
        (_, None) if old(false) => Why::OldWindows,
        (_, None) if !pc.driver => Why::Driver,
        (Choice::On, None) => Why::SetOn,
        (Choice::Automatic, None) if old(true) => Why::OldWindows,
        (Choice::Automatic, None) => match pc.card {
            Some(card) if card.rdna3() => Why::Rdna3(card.name.clone()),
            Some(card) => Why::NotRdna3(card.name.clone()),
            None => Why::UnknownCard,
        },
    };
    Decision {
        d3d12: matches!(why, Why::SetOn | Why::Rdna3(_)),
        why,
        priority: CopyPriority::Normal,
    }
}

/// What the driver says about a display that waits for its first picture.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sight {
    /// The card of the last swap chain; zero before Windows gave the display one.
    pub renders: (u32, i32),
    /// Windows draws on the display now. It does not on one that is switched off, as on a locked
    /// PC with its screen off (issue #117).
    pub drawn: bool,
    /// The swap chain refused the copy queue. Windows then hands out another one at once.
    pub refused: bool,
    pub pictures: u64,
}

/// Watches a display on the copy queue until its first picture.
///
/// Windows draws every new swap chain once, also for a desktop on which nothing moves and for the
/// lock screen, so a display that is drawn and stays without a picture has failed. The time runs
/// only while Windows draws, or after a refusal that no new swap chain followed.
#[derive(Debug, Default)]
pub struct FirstPicture {
    card_seen: bool,
    since: Option<Instant>,
    done: bool,
}
impl FirstPicture {
    /// For a display just created; one on D3D11 needs no watch.
    pub fn new(decision: &Decision) -> Self {
        Self {
            done: !decision.d3d12,
            ..Self::default()
        }
    }
    /// Whether the driver's status still has to be read.
    pub fn waiting(&self) -> bool {
        !self.done
    }
    /// The display as it is `now`. `cards` lists the PC's cards, and is empty when they could not
    /// be listed.
    pub fn see(
        &mut self,
        why: &Why,
        sight: Sight,
        cards: impl FnOnce() -> Vec<Card>,
        now: Instant,
    ) -> Option<Trouble> {
        if self.done || sight.renders == (0, 0) {
            return None;
        }
        if !std::mem::replace(&mut self.card_seen, true) && matches!(why, Why::Rdna3(_)) {
            let cards = cards();
            let known = |card: &Card| card.luid == sight.renders && card.rdna3();
            if !cards.is_empty() && !cards.iter().any(known) {
                self.done = true;
                return Some(Trouble::OtherCard);
            }
        }
        if sight.pictures > 0 {
            self.done = true;
            return None;
        }
        if !sight.drawn && !sight.refused {
            self.since = None;
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if now.duration_since(since) < FIRST_PICTURE {
            return None;
        }
        self.done = true;
        Some(Trouble::NoPicture)
    }
}

/// What a stream's capture saw of a display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    CopyTimeout,
    DeviceLost,
}

/// The displays that failed on the copy queue since the host started, by their stable id, and
/// what ended the highest copy priority.
#[derive(Debug, Default)]
pub struct Ledger {
    displays: BTreeMap<u64, Record>,
    lowered: Option<Lowered>,
}

#[derive(Debug, Default)]
struct Record {
    /// The display as it was created last; an event about an earlier one says nothing about it.
    registration: u64,
    d3d12: bool,
    /// Since when the driver copies it at [`CopyPriority::Highest`].
    raised: Option<Instant>,
    lost: Option<Instant>,
    trouble: Option<Trouble>,
}

/// The log's name of a swap chain.
pub fn path(d3d12: bool) -> &'static str {
    if d3d12 { "D3D12 copy queue" } else { "D3D11" }
}

impl Ledger {
    pub const fn new() -> Self {
        Self {
            displays: BTreeMap::new(),
            lowered: None,
        }
    }
    /// The display `id` was created as `decision` says.
    pub fn created(&mut self, id: u64, registration: u64, decision: &Decision, now: Instant) {
        let record = self.displays.entry(id).or_default();
        record.registration = registration;
        record.d3d12 = decision.d3d12;
        record.raised = (decision.priority == CopyPriority::Highest).then_some(now);
    }
    /// What ended the highest copy priority. Once is enough: no display is asked to be copied like
    /// that again until the host restarts.
    pub fn lowered(&self) -> Option<Lowered> {
        self.lowered
    }
    /// A stream's encoder returned no pictures any more, or its card answers nothing. A display
    /// that is copied first keeps that until it is created again.
    pub fn encoder_stopped(&mut self, now: Instant) {
        let soon = |since| now.saturating_duration_since(since) < SOON;
        if self.displays.values().any(|it| it.raised.is_some_and(soon)) {
            self.lowered.get_or_insert(Lowered::EncoderStopped);
        }
    }
    /// Whether the display created as `registration` is on the copy queue.
    pub fn on_copy_queue(&self, registration: u64) -> bool {
        self.displays
            .values()
            .any(|record| record.registration == registration && record.d3d12)
    }
    /// Why the display `id` stays on D3D11.
    pub fn trouble(&self, id: u64) -> Option<Trouble> {
        self.displays.get(&id).and_then(|record| record.trouble)
    }
    /// Why the display `id`, still on the copy queue, has to be created again.
    pub fn leaves(&self, id: u64) -> Option<Trouble> {
        self.displays
            .get(&id)
            .filter(|record| record.d3d12)
            .and_then(|record| record.trouble)
    }
    /// The display `id` failed on the copy queue.
    pub fn failed(&mut self, id: u64, trouble: Trouble) {
        if let Some(record) = self.displays.get_mut(&id).filter(|record| record.d3d12) {
            record.trouble.get_or_insert(trouble);
        }
    }
    /// A capture's event about the display created as `registration`. One lost device is a reset
    /// that can have any cause; for the copy queue the second one counts.
    pub fn report(&mut self, registration: u64, event: Event, now: Instant) {
        let Some(record) = self
            .displays
            .values_mut()
            .find(|record| record.registration == registration)
        else {
            return;
        };
        if record.raised.is_some() && event == Event::DeviceLost {
            self.lowered.get_or_insert(Lowered::CardReset);
        }
        if !record.d3d12 {
            return;
        }
        let trouble = match event {
            Event::CopyTimeout => Trouble::CopyTimeout,
            Event::DeviceLost => match record.lost.replace(now) {
                Some(before) if now.duration_since(before) >= SAME_LOSS => Trouble::DeviceLost,
                _ => return,
            },
        };
        record.trouble.get_or_insert(trouble);
    }
}

#[cfg(test)]
mod tests;
