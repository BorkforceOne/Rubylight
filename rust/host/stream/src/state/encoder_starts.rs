//! The note on disk beside each start of a stream's encoder
//! ([`butterpollo_media_policy::encoder_start`]), and what this host leaves out because an
//! earlier one died there.

use butterpollo_media_policy::encoder_start::{Death, PROVEN, Starts, Tried};
use butterpollo_session::session::Warnings;
use butterpollo_win_io::crash::{Fault, fault};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

const FILE: &str = "encoder-starts.json";
/// The host's warnings about it. Their "Try again" is `Host::retry_encoder_starts`.
pub const FOCUS_LEFT_OUT: &str = "encoder_crash_focus";
pub const CODEC_LEFT_OUT: &str = "encoder_crash_codec";

/// Host version, graphics card and driver: what another try waits for.
pub(super) fn driver_key() -> String {
    let system = butterpollo_win_graphics::host_diag::cached();
    format!(
        "{} {} {}",
        env!("CARGO_PKG_VERSION"),
        system.gpu.as_deref().unwrap_or_default(),
        system.gpu_driver.as_deref().unwrap_or_default()
    )
}

/// The starts of this host, read from disk with the first question.
pub struct EncoderStarts {
    directory: PathBuf,
    starts: Mutex<Option<Starts>>,
    next: AtomicU64,
}

impl EncoderStarts {
    pub(super) fn new(directory: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            directory,
            starts: Mutex::new(None),
            next: AtomicU64::new(0),
        })
    }

    fn with<T>(&self, act: impl FnOnce(&mut Starts) -> T) -> T {
        let mut slot = self.starts.lock().unwrap_or_else(PoisonError::into_inner);
        let starts = slot.get_or_insert_with(|| self.open(&driver_key()));
        let before = starts.clone();
        let result = act(starts);
        if *starts != before {
            self.save(starts);
        }
        result
    }

    fn open(&self, key: &str) -> Starts {
        let found = std::fs::read(self.directory.join(FILE)).ok();
        let starts = Starts::open(found.as_deref(), key, std::process::id(), |pid, since| {
            let fault = fault(&self.directory, pid, since);
            let death = match &fault {
                Fault::NoReport | Fault::Unknown => Death::Unexplained,
                Fault::Module(name) => Death::in_module(name),
            };
            tracing::warn!(
                ?fault,
                ?death,
                "the last host died while an encoder started"
            );
            death
        });
        if found.is_some() {
            self.save(&starts);
        }
        starts
    }

    /// Not flushed: a process that dies leaves what it wrote, and a stream's start doesn't wait
    /// for the disk. A blue screen can take the note along.
    fn save(&self, starts: &Starts) {
        let path = self.directory.join(FILE);
        let result = if starts.is_empty() {
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            serde_json::to_vec(starts)
                .map_err(Into::into)
                .and_then(|note| std::fs::write(&path, note))
        };
        if let Err(error) = result {
            tracing::debug!(%error, "the note about the encoder's start could not be kept");
        }
    }

    /// Notes that an encoder is about to be made. Keep the result with it.
    pub fn begin(self: &Arc<Self>, codec: u8, focus: bool) -> Option<Start> {
        let tried = Tried::of(codec, focus)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let now = crate::session_control::now_ms();
        self.with(|starts| starts.begin(id, tried, now));
        Some(Start {
            starts: self.clone(),
            id,
            since: None,
            over: false,
        })
    }

    pub fn left_out(&self, codec: u8, focus: bool) -> bool {
        Tried::of(codec, focus).is_some_and(|tried| self.with(|starts| starts.left_out(tried)))
    }

    pub(super) fn codec_failed(&self) -> bool {
        self.with(|starts| starts.codec_failed())
    }

    pub(super) fn forget_failures(&self) -> bool {
        self.with(Starts::forget_failures)
    }

    /// The host stops in good order: a start still running is no fault of the driver's.
    pub fn host_stops(&self) {
        self.with(Starts::stop);
    }

    /// Says in the console what streams go without.
    pub(super) fn warn(&self, warnings: &Warnings) {
        if self.left_out(0, true) {
            warnings.set(
                FOCUS_LEFT_OUT,
                "The graphics driver crashed while a stream used Static area sharpening. It stays off until you update the graphics driver or Rubylight.",
            );
        } else {
            warnings.clear(FOCUS_LEFT_OUT);
        }
        let codecs = [(1, "HEVC"), (2, "AV1")]
            .into_iter()
            .filter(|(codec, _)| self.left_out(*codec, false))
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(", ");
        if codecs.is_empty() {
            warnings.clear(CODEC_LEFT_OUT);
        } else {
            warnings.set(
                CODEC_LEFT_OUT,
                format!(
                    "The graphics driver crashed while a stream started. Streams go without {codecs} until you update the graphics driver or Rubylight."
                ),
            );
        }
    }
}

/// One start of an encoder. Dropped, it is over without a verdict: the stream ended.
pub struct Start {
    starts: Arc<EncoderStarts>,
    id: u64,
    since: Option<Instant>,
    over: bool,
}

impl Start {
    /// The encoder took a picture at `now`.
    pub fn encoded(&mut self, now: Instant) {
        if !self.over && now.duration_since(*self.since.get_or_insert(now)) >= PROVEN {
            self.end(true);
        }
    }
    fn end(&mut self, proven: bool) {
        if !std::mem::replace(&mut self.over, true) {
            self.starts.with(|starts| starts.end(self.id, proven));
        }
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        self.end(false);
    }
}

/// A profile folder that goes with its test.
#[cfg(test)]
pub(crate) struct TestFolder(pub(crate) PathBuf);
#[cfg(test)]
impl TestFolder {
    pub(crate) fn new() -> Self {
        let folder =
            std::env::temp_dir().join(format!("rubylight-starts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}
#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn host(directory: &std::path::Path) -> Arc<EncoderStarts> {
        EncoderStarts::new(directory.to_owned())
    }
    /// A host that dies while an encoder starts: nothing of it runs any more.
    fn dies(directory: &std::path::Path, codec: u8, focus: bool) {
        std::mem::forget(host(directory).begin(codec, focus));
    }

    #[test]
    fn a_start_that_never_ended_twice_is_left_out_with_a_warning_until_asked_again() {
        let folder = TestFolder::new();
        let warnings = Warnings::default();
        dies(&folder.0, 1, true);
        assert!(!host(&folder.0).left_out(1, true));
        dies(&folder.0, 2, true);
        let next = host(&folder.0);
        assert!(next.left_out(1, true) && next.left_out(2, true));
        assert!(!next.left_out(1, false) && !next.codec_failed());
        next.warn(&warnings);
        let shown = warnings.snapshot();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].code, FOCUS_LEFT_OUT);
        assert!(next.forget_failures());
        next.warn(&warnings);
        assert!(warnings.snapshot().is_empty());
        assert!(!folder.0.join(FILE).exists());
        assert!(!host(&folder.0).left_out(1, true));
    }

    #[test]
    fn a_codec_left_out_is_named() {
        let folder = TestFolder::new();
        for codec in [1, 1, 2, 2] {
            dies(&folder.0, codec, false);
        }
        let warnings = Warnings::default();
        let next = host(&folder.0);
        assert!(next.codec_failed());
        next.warn(&warnings);
        let shown = warnings.snapshot();
        assert_eq!(shown[0].code, CODEC_LEFT_OUT);
        assert!(shown[0].message.contains("without HEVC, AV1 until"));
    }

    #[test]
    fn pictures_for_long_enough_or_an_end_in_good_order_leave_no_note() {
        let folder = TestFolder::new();
        let note = folder.0.join(FILE);
        let host = host(&folder.0);
        let mut start = host.begin(1, false).unwrap();
        assert!(note.exists(), "noted before the driver is asked");
        let first = Instant::now();
        start.encoded(first);
        start.encoded(first + PROVEN - Duration::from_millis(1));
        assert!(note.exists());
        start.encoded(first + PROVEN);
        assert!(!note.exists());
        // The stream ends early, and the host stops during a start.
        drop(host.begin(1, false));
        assert!(!note.exists());
        let running = host.begin(1, false);
        host.host_stops();
        assert!(!note.exists());
        drop(running);
        assert!(host.begin(3, false).is_none());
    }
}
