//! What follows from a host that died while a stream's encoder started. A fault inside the
//! graphics driver ends the whole host, and the next stream would run into it again: one PC
//! lost its host 18 times in an evening (Rubylight #340). So each start is noted on disk before
//! the driver is asked and taken back once pictures have flowed for [`PROVEN`]. A note that is
//! still there when the host starts is a death, and what was tried then is left out until the
//! driver, the graphics card or Rubylight changes, or the person asks for another try.
//!
//! A crash inside the graphics driver counts at once. An end nobody can explain (the power
//! went, the host was ended) counts only when the same start ends that way [`UNEXPLAINED`]
//! times in a row, and a crash in another module says nothing about the encoder.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How long pictures must flow before a start counts as good. The crashes of #340 came within
/// 0.7 s of it.
pub const PROVEN: Duration = Duration::from_secs(10);
/// Unexplained ends in a row before they count like a crash.
const UNEXPLAINED: u32 = 2;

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
    /// Whether streams go on without it. Nothing replaces H.264.
    fn can_be_left_out(self) -> bool {
        self != Self::Codec(0)
    }
}

/// How the host that left a note ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Death {
    /// It crashed in the graphics driver.
    Driver,
    /// It crashed in other code.
    Elsewhere,
    /// Nothing says how.
    Unexplained,
}

impl Death {
    /// From the file name of the module whose code failed.
    pub fn in_module(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        // NVIDIA's encoder, Direct3D and CUDA drivers; AMD's encoder and drivers; Intel's; and
        // Windows' Direct3D, which runs their code. Not NVIDIA's NGX: RTX HDR and RTX Video
        // run before the encoder.
        let driver = [
            "nv", "amf", "amd", "ati", "igd", "igc", "igx", "mfx", "libmfx", "libvpl", "d3d",
            "dxgi",
        ]
        .iter()
        .any(|start| name.starts_with(start));
        // Windows' own libraries fail for whoever called them.
        let shared = ["ntdll", "kernel", "ucrt", "vcruntime", "msvc"]
            .iter()
            .any(|start| name.starts_with(start));
        if driver && !name.starts_with("nvngx") {
            Self::Driver
        } else if shared {
            Self::Unexplained
        } else {
            Self::Elsewhere
        }
    }
}

/// A start that has not proven itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Running {
    id: u64,
    tried: Tried,
    /// Unix time in milliseconds.
    began_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Failed {
    tried: Tried,
    crashed: bool,
    /// Unexplained ends in a row.
    unexplained: u32,
}

impl Failed {
    fn left_out(&self) -> bool {
        self.tried.can_be_left_out() && (self.crashed || self.unexplained >= UNEXPLAINED)
    }
}

/// The note on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Starts {
    /// Host version, graphics card and driver version. Another key starts afresh.
    key: String,
    /// The host that wrote it.
    pid: u32,
    running: Vec<Running>,
    failed: Vec<Failed>,
}

impl Starts {
    /// The note a host with `key` and `pid` goes on with, from what an earlier one left.
    /// `death` says how process `pid` ended, if at `since_ms` or later. A note that cannot be
    /// read says nothing: only a power cut tears it, and the driver is asked again.
    pub fn open(
        found: Option<&[u8]>,
        key: &str,
        pid: u32,
        death: impl FnOnce(u32, u64) -> Death,
    ) -> Self {
        let mut starts = found
            .and_then(|bytes| serde_json::from_slice::<Self>(bytes).ok())
            .filter(|starts| starts.key == key)
            .unwrap_or_default();
        // With two streams starting at once, the later one asked the driver last.
        if let Some(last) = std::mem::take(&mut starts.running).pop() {
            let death = death(starts.pid, last.began_ms);
            if death != Death::Elsewhere {
                let failed = starts.failed_mut(last.tried);
                match death {
                    Death::Driver => failed.crashed = true,
                    _ => failed.unexplained += 1,
                }
            }
        }
        starts.key = key.into();
        starts.pid = pid;
        starts
    }
    fn failed_mut(&mut self, tried: Tried) -> &mut Failed {
        let at = self
            .failed
            .iter()
            .position(|failed| failed.tried == tried)
            .unwrap_or_else(|| {
                self.failed.push(Failed {
                    tried,
                    crashed: false,
                    unexplained: 0,
                });
                self.failed.len() - 1
            });
        &mut self.failed[at]
    }
    /// Start `id` is about to ask the driver.
    pub fn begin(&mut self, id: u64, tried: Tried, now_ms: u64) {
        self.running.push(Running {
            id,
            tried,
            began_ms: now_ms,
        });
    }
    /// Start `id` is over. `proven` when its pictures flowed long enough.
    pub fn end(&mut self, id: u64, proven: bool) {
        let Some(at) = self.running.iter().position(|running| running.id == id) else {
            return;
        };
        let tried = self.running.remove(at).tried;
        if proven {
            // A crash stays: whoever ran past it once can still meet it.
            self.failed
                .retain(|failed| failed.tried != tried || failed.crashed);
        }
    }
    /// The host stops in good order.
    pub fn stop(&mut self) {
        self.running.clear();
    }
    /// Whether streams go on without `tried`.
    pub fn left_out(&self, tried: Tried) -> bool {
        self.failed
            .iter()
            .any(|failed| failed.tried == tried && failed.left_out())
    }
    /// Whether the driver failed at an encoder without focus, H.264's included, which stays in
    /// use. It is then asked for nothing that no stream needs.
    pub fn codec_failed(&self) -> bool {
        self.failed.iter().any(|failed| {
            failed.tried != Tried::Focus && (failed.crashed || failed.unexplained >= UNEXPLAINED)
        })
    }
    /// The person asks for another try. Whether there was anything to try.
    pub fn forget_failures(&mut self) -> bool {
        !std::mem::take(&mut self.failed).is_empty()
    }
    /// Whether there is nothing to keep on disk.
    pub fn is_empty(&self) -> bool {
        self.running.is_empty() && self.failed.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "8.1.0 GPU 1.2";
    const HEVC: Tried = Tried::Codec(1);

    /// The note a host leaves that starts `tried` and dies, after `before`.
    fn dies(before: &Starts, tried: Tried) -> Vec<u8> {
        let mut starts = before.clone();
        starts.begin(1, tried, 5_000);
        serde_json::to_vec(&starts).unwrap()
    }
    fn next(left: &[u8], death: Death) -> Starts {
        Starts::open(Some(left), KEY, 8, |_, _| death)
    }
    fn first() -> Starts {
        Starts::open(None, KEY, 7, |_, _| unreachable!())
    }

    #[test]
    fn one_crash_in_the_driver_leaves_out_what_was_tried_and_nothing_else() {
        let left = dies(&first(), Tried::Focus);
        let starts = Starts::open(Some(&left), KEY, 8, |pid, since| {
            assert_eq!((pid, since), (7, 5_000));
            Death::Driver
        });
        assert!(starts.left_out(Tried::Focus) && !starts.codec_failed());
        assert!(!starts.left_out(HEVC) && !starts.left_out(Tried::Codec(2)));
        // It stays so at every later start with this driver and host.
        let kept = serde_json::to_vec(&starts).unwrap();
        let later = Starts::open(Some(&kept), KEY, 9, |_, _| unreachable!());
        assert!(later.left_out(Tried::Focus));
        // The driver is updated, or Rubylight.
        for other in ["8.1.0 GPU 1.3", "8.1.1 GPU 1.2"] {
            assert!(Starts::open(Some(&kept), other, 9, |_, _| unreachable!()).is_empty());
        }
    }

    #[test]
    fn an_unexplained_end_counts_only_twice_in_a_row() {
        let once = next(&dies(&first(), HEVC), Death::Unexplained);
        assert!(!once.left_out(HEVC) && !once.codec_failed());
        let twice = next(&dies(&once, HEVC), Death::Unexplained);
        assert!(twice.left_out(HEVC) && twice.codec_failed());
        // A good start between them.
        let mut good = once;
        good.begin(2, HEVC, 0);
        good.end(2, true);
        assert!(good.is_empty());
        assert!(!next(&dies(&good, HEVC), Death::Unexplained).left_out(HEVC));
    }

    #[test]
    fn a_crash_in_other_code_says_nothing_about_the_encoder() {
        assert!(next(&dies(&first(), HEVC), Death::Elsewhere).is_empty());
        for (module, death) in [
            ("nvEncodeAPI64.dll", Death::Driver),
            ("nvwgf2umx.dll", Death::Driver),
            ("amfrt64.dll", Death::Driver),
            ("D3D12Core.dll", Death::Driver),
            ("butterpollo.exe", Death::Elsewhere),
            ("ntdll.dll", Death::Unexplained),
            ("nvngx_truehdr.dll", Death::Elsewhere),
        ] {
            assert_eq!(Death::in_module(module), death, "{module}");
        }
    }

    #[test]
    fn a_start_that_went_well_or_was_stopped_leaves_no_note() {
        let mut starts = first();
        starts.begin(1, HEVC, 0);
        starts.begin(2, Tried::Focus, 0);
        assert!(!starts.is_empty());
        starts.end(1, true);
        starts.end(1, true);
        starts.end(2, false);
        assert!(starts.is_empty());
        starts.begin(3, HEVC, 0);
        starts.stop();
        assert!(starts.is_empty());
    }

    #[test]
    fn h264_is_never_left_out_and_another_try_can_be_asked_for() {
        let mut starts = next(&dies(&first(), Tried::Codec(0)), Death::Driver);
        assert!(!starts.left_out(Tried::Codec(0)));
        assert!(starts.codec_failed());
        assert!(starts.forget_failures() && !starts.forget_failures());
        assert!(!starts.codec_failed() && starts.is_empty());
    }

    #[test]
    fn a_note_that_cannot_be_read_blocks_nothing() {
        for torn in [&b""[..], b"\0\0\0", b"{\"key\":"] {
            assert!(Starts::open(Some(torn), KEY, 8, |_, _| unreachable!()).is_empty());
        }
    }

    #[test]
    fn pyrowave_runs_no_encoder_of_the_driver() {
        assert_eq!(Tried::of(3, false), None);
        assert_eq!(Tried::of(2, true), Some(Tried::Focus));
        assert_eq!(Tried::of(2, false), Some(Tried::Codec(2)));
    }
}
