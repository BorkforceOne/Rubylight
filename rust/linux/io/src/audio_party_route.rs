//! The stream's sound also on the PC's speakers, for whoever sits beside it.
use crate::{
    audio_route::{self, Endpoint},
    pw::{self, Kind, Open, Samples},
};
use anyhow::{Context, Result};
pub use butterpollo_media_policy::audio::CouchMirrorRing;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

/// Recovery journal file name stored beside `audio-recovery.json`.
pub const JOURNAL_FILE: &str = "party-audio-recovery.json";

/// Path to `party-audio-recovery.json` inside the host configuration directory.
pub fn journal_path(directory: &Path) -> PathBuf {
    directory.join(JOURNAL_FILE)
}
pub fn physical_speaker_available(directory: &Path) -> Option<Endpoint> {
    audio_route::pre_stream_physical_endpoint(directory)
}
/// Availability of the PC's physical speaker endpoint for couch mirroring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MirrorEndpoint {
    /// Playback goes to a virtual sink, so the speakers are free for the mirror.
    Available(Endpoint),
    /// The PC's audio already plays on the speakers.
    AlreadyPlayingOnHost(Endpoint),
    Unavailable,
}
pub fn mirror_endpoint(directory: &Path) -> MirrorEndpoint {
    match physical_speaker_available(directory) {
        None => MirrorEndpoint::Unavailable,
        Some(e) if audio_route::redirects_to_virtual_sink(directory, &e.id) => {
            MirrorEndpoint::Available(e)
        }
        Some(e) => MirrorEndpoint::AlreadyPlayingOnHost(e),
    }
}
/// The mirror plays beside other sound and changes no device's volume, so nothing is left behind.
pub fn recover(directory: &Path) -> Result<()> {
    match std::fs::remove_file(journal_path(directory)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

type OnFault = Arc<dyn Fn(String) + Send + Sync>;
struct Player {
    ring: Arc<CouchMirrorRing>,
    fault: Mutex<Option<String>>,
    on_fault: Option<OnFault>,
}
impl Samples for Player {
    fn process(&self, samples: &mut [f32], _channels: usize, _: u64) {
        let frames = self.ring.pop_stereo_frames(samples);
        samples[frames * 2..].fill(0.);
    }
    fn ended(&self) {
        let reason = "the speakers went away".to_owned();
        *self.fault.lock().unwrap_or_else(PoisonError::into_inner) = Some(reason.clone());
        if let Some(on_fault) = &self.on_fault {
            on_fault(reason);
        }
    }
}
/// Plays what the stream's audio thread pushes while it lives.
pub struct CouchMirror {
    ring: Arc<CouchMirrorRing>,
    player: Arc<Player>,
    endpoint: Endpoint,
    _stream: pw::Stream,
}
impl CouchMirror {
    /// Start couch mirroring on the PC's pre-stream speakers.
    pub fn start(directory: &Path, on_fault: Option<OnFault>) -> Result<Self> {
        let endpoint =
            physical_speaker_available(directory).context("this PC has no speakers to play on")?;
        anyhow::ensure!(
            audio_route::redirects_to_virtual_sink(directory, &endpoint.id),
            "this PC's audio already plays on {}",
            endpoint.name
        );
        Self::on_endpoint(endpoint, on_fault)
    }
    pub(crate) fn on_endpoint(endpoint: Endpoint, on_fault: Option<OnFault>) -> Result<Self> {
        let ring = Arc::new(CouchMirrorRing::new());
        let player = Arc::new(Player {
            ring: ring.clone(),
            fault: Mutex::new(None),
            on_fault,
        });
        let stream = pw::connect()?.stream(
            Open {
                kind: Kind::Play,
                target: Some(&endpoint.id),
                name: "Rubylight couch audio",
                rate: 48_000,
                positions: &pw::positions(2),
                latency_frames: 240,
            },
            player.clone(),
        )?;
        Ok(Self {
            ring,
            player,
            endpoint,
            _stream: stream,
        })
    }
    /// Push processed audio samples into the mirror ring without blocking or allocating.
    pub fn push(&self, samples: &[f32], channels: usize) {
        self.ring.push_interleaved(samples, channels);
    }
    pub fn ring(&self) -> &Arc<CouchMirrorRing> {
        &self.ring
    }
    pub fn fault_reason(&self) -> Option<String> {
        self.player
            .fault
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    pub fn endpoint_id(&self) -> &str {
        &self.endpoint.id
    }
    pub fn endpoint_name(&self) -> &str {
        &self.endpoint.name
    }
}
