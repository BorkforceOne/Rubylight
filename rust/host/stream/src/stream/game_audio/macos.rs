//! Game-only sound from the verified launch. ScreenCaptureKit discovery and stream
//! startup can take seconds, so the sender receives silence during a handoff.
use crate::state::{Session, Shared};
use anyhow::{Context, Result, ensure};
use butterpollo_config::config::Config;
use butterpollo_win_io::{audio::Loopback, process::AudioProcess};
use std::{
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(super) struct GameAudio {
    host: Shared,
    generation: Option<String>,
    pending: Option<JoinHandle<Result<Loopback>>>,
    retry: Instant,
}

fn matches_launch(generation: Option<&str>, app_id: u32, current: Option<(u32, &str)>) -> bool {
    generation.is_some_and(|generation| current == Some((app_id, generation)))
}

impl GameAudio {
    pub fn start(host: Shared, s: Arc<Session>, config: Config) -> Result<Self> {
        ensure!(
            super::config::audio_capture_mode_setting(&config) == "game",
            "Display app audio is unavailable on macOS"
        );
        let generation = host
            .current_app
            .lock()
            .unwrap()
            .as_ref()
            .filter(|app| app.id == s.launch.app_id)
            .map(|app| app.generation.clone());
        Ok(Self {
            host,
            generation,
            pending: None,
            retry: Instant::now(),
        })
    }

    fn open(&self, s: &Session) -> Result<JoinHandle<Result<Loopback>>> {
        let host = self.host.clone();
        let generation = self.generation.clone();
        let id = s.launch.app_id;
        let rate = if s.config.audio_codec == rubylight_protocol::audio_ext::CODEC_PCM {
            s.config
                .audio_pcm_format()
                .map_or(48_000, |fmt| fmt.rate_hz)
        } else {
            48_000
        };
        let channels = usize::from(s.config.audio_channels);
        Ok(thread::Builder::new()
            .name("game audio target".into())
            .spawn(move || {
                let processes = crate::process::session_processes()?;
                let root = {
                    let app = host.current_app.lock().unwrap();
                    let app = app.as_ref().context("no launched game")?;
                    ensure!(
                        matches_launch(generation.as_deref(), id, Some((app.id, &app.generation))),
                        "game changed during audio setup"
                    );
                    app.audio_root(&processes)?
                };
                Loopback::for_application(AudioProcess::open(root)?, channels, rate)
            })?)
    }

    pub fn update(
        &mut self,
        s: &Session,
        capture: &mut Option<Loopback>,
        retire: &mut dyn FnMut(Loopback),
    ) {
        let Some(app) = self.host.try_current_app() else {
            return;
        };
        let same = matches_launch(
            self.generation.as_deref(),
            s.launch.app_id,
            app.as_ref().map(|app| (app.id, app.generation.as_str())),
        );
        drop(app);
        if !same {
            if let Some(old) = capture.take() {
                retire(old);
            }
            if self.generation.take().is_some() || self.retry <= Instant::now() {
                s.launch.warnings.set(
                    "audio_game_only",
                    "No matching game is running. Other programs stay out of the stream.",
                );
                self.retry = Instant::now() + Duration::from_secs(5);
            }
            return;
        }
        if capture.is_some() || self.retry > Instant::now() {
            return;
        }
        let result = if self.pending.as_ref().is_some_and(JoinHandle::is_finished) {
            self.pending
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("game audio setup stopped")))
        } else if self.pending.is_some() {
            return;
        } else {
            match self.open(s) {
                Ok(worker) => {
                    self.pending = Some(worker);
                    return;
                }
                Err(error) => Err(error),
            }
        };
        match result {
            Ok(ready) if ready.current() => {
                *capture = Some(ready);
                s.launch.warnings.clear("audio_game_only");
                s.launch.warnings.clear("audio_capture");
            }
            other => {
                self.retry = Instant::now() + Duration::from_secs(1);
                if let Err(error) = other {
                    s.launch.warnings.set("audio_game_only",format!("Waiting for application audio ({error:#}). Other programs stay out of the stream."));
                }
            }
        }
    }
}

pub(in crate::stream) fn moves_game_sound(_: &Config, _: bool) -> bool {
    false
}
pub(in crate::stream) fn routable(_: u32) -> bool {
    false
}

#[test]
fn game_audio_cannot_follow_another_launch_of_the_same_app() {
    assert!(matches_launch(Some("first"), 4, Some((4, "first"))));
    assert!(!matches_launch(Some("first"), 4, Some((4, "later"))));
    assert!(!matches_launch(Some("first"), 4, Some((7, "first"))));
    assert!(!matches_launch(None, 4, None));
}
