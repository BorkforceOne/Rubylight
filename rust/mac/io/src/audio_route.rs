//! Routes stay detached until macOS sound capture and routing are available.
use anyhow::{Result, bail};
use butterpollo_config::config::Config;
use butterpollo_session::session::AudioPreparation;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
pub mod workstation {
    //! Work cannot acquire a private playback device on macOS.
    #[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
    pub enum PinRefusal {
        Com,
        Watch,
        Inventory,
        Notification,
        UnstableInventory,
        RenderCandidate,
        CaptureCandidate,
        DefaultOutput,
        DefaultMicrophone,
        SharedContainer,
        SharedEndpoint,
        DefaultContainer,
        Unknown,
    }
    pub struct RouteChecks {
        pub playback: Result<(), PinRefusal>,
    }
    impl RouteChecks {
        pub fn observe() -> Self {
            Self {
                playback: Err(PinRefusal::Unknown),
            }
        }
    }
}
pub mod notify {
    //! With no native notifications, preserve the shared upkeep loop’s polling interval.
    use anyhow::{Result, bail};
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    pub const POLL: Duration = Duration::from_secs(1);
    pub const MIN_GAP: Duration = Duration::from_millis(100);
    pub type Wake = Arc<dyn Fn() + Send + Sync>;
    pub struct EndpointWatch(std::convert::Infallible);
    impl EndpointWatch {
        pub fn new(_wake: Wake) -> Result<Self> {
            bail!("Sound device monitoring isn't available on macOS yet")
        }
    }
    pub fn park_until_round(last_round: Instant) {
        std::thread::park_timeout(POLL.saturating_sub(last_round.elapsed()));
        std::thread::sleep(MIN_GAP.saturating_sub(last_round.elapsed()));
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub description: String,
    pub adapter: String,
    pub default: bool,
    pub virtual_sink: bool,
}
pub fn endpoints() -> Result<Vec<Endpoint>> {
    bail!("Sound device enumeration isn't available on macOS yet")
}
pub fn steam_microphone(_endpoints: &[Endpoint]) -> Option<&'static Endpoint> {
    None
}
pub fn pre_stream_physical_endpoint(_directory: &Path) -> Option<Endpoint> {
    None
}
pub fn redirects_to_virtual_sink(_directory: &Path, _physical_endpoint_id: &str) -> bool {
    false
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreDisplayDefaults {
    pub playback: [Option<String>; 3],
    pub capture: [Option<String>; 3],
}
pub fn snapshot_before_display(_directory: &Path) -> Option<PreDisplayDefaults> {
    None
}

// This backend never changes the default devices, so it has no pending restores.
pub fn recover(_directory: &Path) -> Result<()> {
    Ok(())
}
pub fn recover_microphone(_directory: &Path) -> Result<()> {
    Ok(())
}
pub fn warm_steam_speakers(_config: &Config, _directory: &Path) {}
pub struct PendingRestoreWatch;
impl PendingRestoreWatch {
    pub fn start(_directory: PathBuf) -> Self {
        Self
    }
}
pub struct Route {
    pub sink: String,
}
impl AudioPreparation<Route> for Arc<Route> {
    fn route(&self) -> Arc<Route> {
        self.clone()
    }
}
const SOUND: &str = "Sound routing isn't available on macOS yet";
impl Route {
    #[cfg(feature = "test-route")]
    pub fn detached(_directory: &Path) -> Self {
        Self {
            sink: String::new(),
        }
    }
    pub fn matches_request(&self, _config: &Config, _host_audio: bool) -> bool {
        false
    }
    pub fn private(&self) -> bool {
        false
    }
    pub fn is_sole_active(&self) -> bool {
        false
    }
    pub fn warning(&self, _host_audio: bool) -> Option<&'static str> {
        Some(SOUND)
    }
    pub fn acquire(
        _config: &Config,
        _directory: &Path,
        _host_audio: bool,
        _channels: usize,
    ) -> Result<Self> {
        bail!(SOUND)
    }
    pub fn acquire_with_snapshot(
        _config: &Config,
        _directory: &Path,
        _host_audio: bool,
        _channels: usize,
        _pre_display: Option<&PreDisplayDefaults>,
    ) -> Result<Self> {
        bail!(SOUND)
    }
    pub fn maintain_default(&self) -> Result<()> {
        bail!(SOUND)
    }
    pub fn capture_sink(&self, _config: &Config) -> Result<String> {
        bail!(SOUND)
    }
    pub fn set_channels(&self, _channels: usize) -> Result<usize> {
        bail!(SOUND)
    }
    pub fn open_capture(
        &self,
        channels: usize,
        rate: u32,
        name: &str,
        trace: bool,
    ) -> Result<crate::audio::Loopback> {
        crate::audio::Loopback::new_sink_rate_traced(channels, rate, name, trace)
    }
}
const MICROPHONE: &str = "Microphone routing isn't available on macOS yet";
pub struct MicrophoneRoute(std::convert::Infallible);
impl MicrophoneRoute {
    pub fn acquire(_directory: &Path) -> Result<Self> {
        bail!(MICROPHONE)
    }
}
pub struct SavedDefaults(std::convert::Infallible);
impl SavedDefaults {
    pub fn restore(&self) -> Result<()> {
        match self.0 {}
    }
}
pub fn install_steam_microphone(_config: &Config) -> Result<Option<SavedDefaults>> {
    bail!(MICROPHONE)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicrophoneFormats {
    pub before: String,
    pub after: String,
    pub recording: String,
}
impl MicrophoneFormats {
    pub fn changed(&self) -> bool {
        self.before != self.after
    }
}
pub fn match_steam_microphone_format(_playback: &str) -> Result<MicrophoneFormats> {
    bail!(MICROPHONE)
}
pub struct SteamMicrophoneGain(std::convert::Infallible);
impl SteamMicrophoneGain {
    pub fn open() -> Result<Self> {
        bail!(MICROPHONE)
    }
    pub fn limit(&self) -> Result<Option<f32>> {
        match self.0 {}
    }
}
