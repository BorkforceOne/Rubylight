//! What follows from a host that died while a stream's encoder started. A fault inside the
//! graphics driver ends the whole host, and the next stream would run into it again: one PC
//! lost its host 18 times in an evening (Rubylight #340). So each start is noted on disk before
//! the driver is asked and taken back once pictures have flowed for [`PROVEN`]. A note that is
//! still there when the host starts is a death. What was tried then is left out on that graphics
//! card until its driver or Rubylight changes, or the person asks for another try.
//!
//! Only a crash dump that shows the driver's encoder at fault ([`encoder_at_fault`]) leaves
//! anything out. An end without one (the power went, the host was ended) and a crash in any
//! other code take nothing from anyone, however often they come: going without HEVC, and so
//! perhaps without HDR, is worse than one more restart.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How long pictures must flow before a start counts as good. The crashes of #340 came within
/// 2.8 s of it.
pub const PROVEN: Duration = Duration::from_secs(10);

/// What a start tried, and what is left out after it failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tried {
    /// Encoder focus, with any codec: the crash of #340 hit HEVC and AV1 alike.
    Focus,
    /// A codec without focus: 0 H.264, 1 HEVC, 2 AV1.
    Codec(u8),
}

impl Tried {
    /// `None` for PyroWave, which runs no video encoder of the driver's.
    pub fn of(codec: u8, focus: bool) -> Option<Self> {
        match codec {
            0..=2 if focus => Some(Self::Focus),
            0..=2 => Some(Self::Codec(codec)),
            _ => None,
        }
    }
}

/// The graphics card an encoder is made on, and its driver's version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gpu {
    pub card: String,
    pub driver: String,
}

/// Whether a crash was the driver's encoder's: `modules` is the module at fault and then those
/// that had called it, nearest first, up to the host's own program
/// (`butterpollo_win_io::crash::Fault`). The encoder calls the rest of the driver and Windows,
/// so a fault there counts when the encoder was the caller. Direct3D called by the host itself,
/// the driver's settings libraries and overlays never do.
pub fn encoder_at_fault(modules: &[String]) -> bool {
    modules.iter().any(|name| {
        let name = name.to_ascii_lowercase();
        // NVIDIA's encoder and its video engine, AMD's AMF, Intel's Quick Sync.
        [
            "nvencodeapi",
            "libnvidia-encode.so",
            "libnvidia-encode-",
            "radeonsi_drv_video.so",
            "ihd_drv_video.so",
            "i965_drv_video.so",
            "nvcuvid",
            "amfrt",
            "amfenc",
            "libmfx",
            "mfx",
            "libvpl",
        ]
        .iter()
        .any(|encoder| name.starts_with(encoder))
    })
}

/// A start that has not proven itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Running {
    id: u64,
    tried: Tried,
    gpu: Gpu,
    /// Unix time in milliseconds.
    began_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Failed {
    tried: Tried,
    gpu: Gpu,
}

/// The note on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Starts {
    /// Host version. Another one starts afresh.
    host: String,
    /// The process that wrote it.
    pid: u32,
    running: Vec<Running>,
    failed: Vec<Failed>,
}

impl Starts {
    /// The note a host of version `host` and process `pid` goes on with, from what an earlier one
    /// left. `encoder_failed` says whether process `pid` crashed in the encoder at `since_ms` or
    /// later. A note that cannot be read says nothing: only a power cut tears it, and the driver
    /// is asked again.
    pub fn open(
        found: Option<&[u8]>,
        host: &str,
        pid: u32,
        encoder_failed: impl FnOnce(u32, u64) -> bool,
    ) -> Self {
        let mut starts = found
            .and_then(|bytes| serde_json::from_slice::<Self>(bytes).ok())
            .filter(|starts| starts.host == host)
            .unwrap_or_default();
        let running = std::mem::take(&mut starts.running);
        if let Some(since) = running.iter().map(|start| start.began_ms).min()
            && encoder_failed(starts.pid, since)
            && let Some(Running { tried, gpu, .. }) = to_blame(running)
        {
            starts.failed.push(Failed { tried, gpu });
        }
        starts.host = host.into();
        starts.pid = pid;
        starts
    }
    /// Start `id` is about to ask the driver of `gpu`.
    pub fn begin(&mut self, id: u64, tried: Tried, gpu: &Gpu, now_ms: u64) {
        self.running.push(Running {
            id,
            tried,
            gpu: gpu.clone(),
            began_ms: now_ms,
        });
    }
    /// Start `id` is over: its pictures flowed long enough, or its encoder is gone.
    pub fn end(&mut self, id: u64) {
        self.running.retain(|running| running.id != id);
    }
    /// The host stops in good order.
    pub fn stop(&mut self) {
        self.running.clear();
    }
    /// An encoder is made on `gpu`: what failed with another driver of that card is forgotten.
    pub fn uses(&mut self, gpu: &Gpu) {
        self.failed
            .retain(|failed| failed.gpu.card != gpu.card || failed.gpu == *gpu);
    }
    /// Whether streams on `gpu` go on without `tried`. Nothing replaces H.264.
    pub fn left_out(&self, gpu: &Gpu, tried: Tried) -> bool {
        tried != Tried::Codec(0) && self.failed_on(gpu).any(|failed| failed == tried)
    }
    /// Whether the driver failed at an encoder without focus, H.264's included, which stays in
    /// use. It is then asked for nothing that no stream needs.
    pub fn codec_failed(&self, gpu: &Gpu) -> bool {
        self.failed_on(gpu).any(|failed| failed != Tried::Focus)
    }
    fn failed_on(&self, gpu: &Gpu) -> impl Iterator<Item = Tried> {
        self.failed
            .iter()
            .filter(move |failed| failed.gpu == *gpu)
            .map(|failed| failed.tried)
    }
    /// The person asks for another try of focus, or of the codecs. Whether there was one to try.
    pub fn forget_failures(&mut self, focus: bool) -> bool {
        let before = self.failed.len();
        self.failed
            .retain(|failed| (failed.tried == Tried::Focus) != focus);
        self.failed.len() < before
    }
    /// Whether there is nothing to keep on disk.
    pub fn is_empty(&self) -> bool {
        self.running.is_empty() && self.failed.is_empty()
    }
}

/// Which of the starts under way the encoder crashed in. With several, focus is the likelier one
/// and the one streams miss least; between codecs nobody can tell.
fn to_blame(mut running: Vec<Running>) -> Option<Running> {
    if let Some(focus) = running.iter().position(|start| start.tried == Tried::Focus) {
        return Some(running.swap_remove(focus));
    }
    let last = running.pop()?;
    running
        .iter()
        .all(|start| (start.tried, &start.gpu) == (last.tried, &last.gpu))
        .then_some(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "8.1.0";
    const HEVC: Tried = Tried::Codec(1);
    const AV1: Tried = Tried::Codec(2);

    fn gpu(card: &str, driver: &str) -> Gpu {
        Gpu {
            card: card.into(),
            driver: driver.into(),
        }
    }
    fn nvidia() -> Gpu {
        gpu("RTX", "1.2")
    }
    fn first() -> Starts {
        Starts::open(None, HOST, 7, |_, _| unreachable!())
    }
    /// The next host after one that began `tried` together and died; whether `in_encoder`.
    fn dies(before: &Starts, tried: &[Tried], in_encoder: bool) -> Starts {
        let mut starts = before.clone();
        for (id, tried) in tried.iter().enumerate() {
            starts.begin(id as u64, *tried, &nvidia(), 5_000 + id as u64);
        }
        let left = serde_json::to_vec(&starts).unwrap();
        Starts::open(Some(&left), HOST, 8, |pid, since| {
            assert_eq!((pid, since), (before.pid, 5_000));
            in_encoder
        })
    }
    fn reopened(starts: &Starts, host: &str) -> Starts {
        let kept = serde_json::to_vec(starts).unwrap();
        Starts::open(Some(&kept), host, 9, |_, _| unreachable!())
    }

    #[test]
    fn one_crash_in_the_encoder_leaves_out_what_was_tried_and_nothing_else() {
        let starts = dies(&first(), &[Tried::Focus], true);
        assert!(starts.left_out(&nvidia(), Tried::Focus) && !starts.codec_failed(&nvidia()));
        assert!(!starts.left_out(&nvidia(), HEVC) && !starts.left_out(&nvidia(), AV1));
        // It stays so at every later start of this Rubylight.
        assert!(reopened(&starts, HOST).left_out(&nvidia(), Tried::Focus));
        assert!(reopened(&starts, "8.1.1").is_empty());
    }

    #[test]
    fn a_note_belongs_to_the_card_and_driver_that_crashed() {
        let mut starts = dies(&first(), &[HEVC], true);
        // Another card encodes for a while.
        let amd = gpu("Radeon", "9");
        starts.uses(&amd);
        assert!(!starts.left_out(&amd, HEVC) && !starts.codec_failed(&amd));
        starts.uses(&nvidia());
        assert!(starts.left_out(&nvidia(), HEVC) && starts.codec_failed(&nvidia()));
        // Its driver is updated.
        let updated = gpu("RTX", "1.3");
        assert!(!starts.left_out(&updated, HEVC));
        starts.uses(&updated);
        assert!(starts.is_empty());
    }

    #[test]
    fn ends_without_a_crash_in_the_encoder_take_nothing_away_however_often_they_come() {
        let mut starts = first();
        for _ in 0..5 {
            starts = dies(&starts, &[HEVC], false);
            assert!(starts.is_empty());
        }
    }

    #[test]
    fn only_the_encoder_or_what_it_called_is_at_fault() {
        let at_fault = |modules: &[&str]| {
            encoder_at_fault(&modules.iter().map(|&name| name.into()).collect::<Vec<_>>())
        };
        for modules in [
            &["nvEncodeAPI64.dll"][..],
            &["nvwgf2umx.dll", "nvEncodeAPI64.dll"],
            &["ntdll.dll", "KERNELBASE.dll", "amfrt64.dll"],
            &["libmfxhw64.dll"],
        ] {
            assert!(at_fault(modules), "{modules:?}");
        }
        for modules in [
            &[][..],
            &["butterpollo.exe"],
            &["d3d11.dll"],
            &["d3d11.dll", "nvwgf2umx.dll"],
            &["nvapi64.dll"],
            &["amdadlx64.dll"],
            &["nvspcap64.dll"],
            &["nvngx_truehdr.dll"],
            &["ntdll.dll"],
        ] {
            assert!(!at_fault(modules), "{modules:?}");
        }
    }

    #[test]
    fn of_two_streams_that_start_focus_is_blamed_and_no_codec_by_guess() {
        let left_out = |tried: &[Tried]| {
            let starts = dies(&first(), tried, true);
            [Tried::Focus, HEVC, AV1].map(|tried| starts.left_out(&nvidia(), tried))
        };
        assert_eq!(left_out(&[Tried::Focus, AV1]), [true, false, false]);
        assert_eq!(left_out(&[AV1, Tried::Focus]), [true, false, false]);
        assert_eq!(left_out(&[HEVC, HEVC]), [false, true, false]);
        assert_eq!(left_out(&[HEVC, AV1]), [false; 3]);
    }

    #[test]
    fn a_start_that_went_well_or_was_stopped_leaves_no_note() {
        let mut starts = first();
        starts.begin(1, HEVC, &nvidia(), 0);
        starts.begin(2, Tried::Focus, &nvidia(), 0);
        starts.end(1);
        starts.end(1);
        assert!(!starts.is_empty());
        starts.end(2);
        assert!(starts.is_empty());
        starts.begin(3, HEVC, &nvidia(), 0);
        starts.stop();
        assert!(starts.is_empty());
    }

    #[test]
    fn h264_is_never_left_out() {
        let starts = dies(&first(), &[Tried::Codec(0)], true);
        assert!(!starts.left_out(&nvidia(), Tried::Codec(0)));
        assert!(starts.codec_failed(&nvidia()));
    }

    #[test]
    fn another_try_of_the_one_leaves_the_other_out() {
        let mut starts = dies(&dies(&first(), &[Tried::Focus], true), &[HEVC], true);
        assert!(starts.forget_failures(true) && !starts.forget_failures(true));
        assert!(!starts.left_out(&nvidia(), Tried::Focus));
        assert!(starts.left_out(&nvidia(), HEVC));
        assert!(starts.forget_failures(false) && starts.is_empty());
    }

    #[test]
    fn a_note_that_cannot_be_read_blocks_nothing() {
        for torn in [&b""[..], b"\0\0\0", b"{\"host\":"] {
            assert!(Starts::open(Some(torn), HOST, 8, |_, _| unreachable!()).is_empty());
        }
    }

    #[test]
    fn pyrowave_runs_no_encoder_of_the_driver() {
        assert_eq!(Tried::of(3, false), None);
        assert_eq!(Tried::of(2, true), Some(Tried::Focus));
        assert_eq!(Tried::of(2, false), Some(AV1));
    }
}
