//! Speaker mirroring is unavailable. Keep a bounded PCM queue for the host's mixer.
use crate::audio_route::Endpoint;
use anyhow::{Result, bail};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
pub const JOURNAL_FILE: &str = "party-audio-recovery.json";
#[derive(Default)]
pub struct CouchMirrorRing(Mutex<VecDeque<[f32; 2]>>);
impl CouchMirrorRing {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push_interleaved(&self, pcm: &[f32], channels: usize) {
        if channels == 0 {
            return;
        }
        let mut queue = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for frame in pcm.chunks_exact(channels) {
            // Keep about 85 milliseconds at 48 kHz, as on the other hosts.
            if queue.len() == 4096 {
                queue.pop_front();
            }
            let mut stereo = [frame[0], frame.get(1).copied().unwrap_or(frame[0])];
            for (i, sample) in stereo.iter_mut().enumerate() {
                if channels >= 3 {
                    *sample += frame[2] * 0.707_106_77;
                }
                if channels >= 6 {
                    *sample += frame[4 + i] * 0.5;
                }
                if channels >= 8 {
                    *sample += frame[6 + i] * 0.5;
                }
                *sample = if sample.is_finite() {
                    sample.clamp(-1., 1.)
                } else {
                    0.
                };
            }
            queue.push_back(stereo);
        }
    }
    pub fn pop_stereo_frames(&self, out: &mut [f32]) -> usize {
        let mut queue = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let count = queue.len().min(out.len() / 2);
        for (dest, frame) in out
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(queue.drain(..count))
        {
            *dest = frame;
        }
        count
    }
}
pub fn journal_path(directory: &Path) -> PathBuf {
    directory.join(JOURNAL_FILE)
}
pub fn physical_speaker_available(_directory: &Path) -> Option<Endpoint> {
    None
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MirrorEndpoint {
    Available(Endpoint),
    AlreadyPlayingOnHost(Endpoint),
    Unavailable,
}
pub fn mirror_endpoint(_directory: &Path) -> MirrorEndpoint {
    MirrorEndpoint::Unavailable
}
pub fn recover(directory: &Path) -> Result<()> {
    // There is no native speaker route to restore. Retire the host's
    // recovery note when its session ends, including after a restart.
    match std::fs::remove_file(journal_path(directory)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}
type OnFault = Arc<dyn Fn(String) + Send + Sync>;
pub struct CouchMirror(std::convert::Infallible);
// Its owner ends it by dropping it, as on the other systems.
impl Drop for CouchMirror {
    fn drop(&mut self) {
        match self.0 {}
    }
}
impl CouchMirror {
    pub fn start(_directory: &Path, _on_fault: Option<OnFault>) -> Result<Self> {
        bail!("Speaker mirroring isn't available on macOS yet")
    }
    pub fn push(&self, _samples: &[f32], _channels: usize) {
        match self.0 {}
    }
    pub fn ring(&self) -> &Arc<CouchMirrorRing> {
        match self.0 {}
    }
    pub fn fault_reason(&self) -> Option<String> {
        match self.0 {}
    }
    pub fn endpoint_id(&self) -> &str {
        match self.0 {}
    }
    pub fn endpoint_name(&self) -> &str {
        match self.0 {}
    }
}

#[cfg(test)]
mod tests {
    use super::CouchMirrorRing;

    #[test]
    fn downmix_keeps_whole_frames_in_order() {
        let ring = CouchMirrorRing::new();
        ring.push_interleaved(&[0.25], 1);
        ring.push_interleaved(&[0.75, -0.25, 0., 1., 1., -0.5, 0.5], 6);
        let mut out = [0.; 3];
        assert_eq!(ring.pop_stereo_frames(&mut out), 1);
        assert_eq!(out, [0.25, 0.25, 0.]);
        assert_eq!(ring.pop_stereo_frames(&mut out), 1);
        assert_eq!(out, [1., -0.5, 0.]);
        assert_eq!(ring.pop_stereo_frames(&mut out), 0);
    }
}
