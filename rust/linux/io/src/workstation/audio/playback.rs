//! Follow approved process trees on the discovery thread. The 5 ms pull
//! never opens a native stream, looks up a process or waits for the graph.
use super::{Connection, FRAMES, PlaybackSource, RATE, pw};
use crate::process;
use anyhow::{Result, ensure};
use butterpollo_media_policy::workstation::playback::{
    BLOCK_EXPIRY, PLAYBACK_FENCE_BOUND, PLAYBACK_VERIFY_INTERVAL,
};
use butterpollo_session::workstation::provider::audio::MAX_PLAYBACK_BLOCKS;
use butterpollo_session::workstation::supervisor::rpc::media_wire::{Stereo, mix_into};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    epoch: u64,
    route: u64,
    closed: bool,
    verified: Option<Instant>,
    sources: Vec<PlaybackSource>,
    tracks: Vec<(u64, VecDeque<Stereo>)>,
}
impl State {
    fn select(&mut self, route: u64, sources: &[PlaybackSource]) {
        self.epoch += 1;
        self.route = route;
        self.verified = None;
        self.sources.clear();
        self.sources.extend_from_slice(sources);
        self.tracks.clear();
    }
}

struct Feed {
    state: Arc<Mutex<State>>,
    epoch: u64,
    serial: u64,
}
impl pw::Samples for Feed {
    fn process(&self, samples: &mut [f32], _: usize, first_ns: u64) {
        let Ok(samples) = <&[f32; FRAMES * 2]>::try_from(&*samples) else {
            return;
        };
        let observed = Instant::now();
        let now_ns = (crate::os_helpers::qpc_ms() * 1e6).ceil() as u64;
        let Some(age) = now_ns.checked_sub(first_ns).map(Duration::from_nanos) else {
            return;
        };
        if first_ns == 0 || age >= BLOCK_EXPIRY {
            return;
        }
        let Ok(mut state) = self.state.try_lock() else {
            return;
        };
        if state.epoch != self.epoch {
            return;
        }
        let Some((_, queue)) = state.tracks.iter_mut().find(|(id, _)| *id == self.serial) else {
            return;
        };
        if queue.len() == MAX_PLAYBACK_BLOCKS {
            queue.pop_front();
        }
        queue.push_back(Stereo {
            at: observed - age,
            samples: *samples,
        });
    }
    fn ended(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.epoch == self.epoch {
            state.tracks.retain(|(id, _)| *id != self.serial);
        }
    }
}

pub(super) struct Playback {
    state: Arc<Mutex<State>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Playback {
    pub fn open(connection: Arc<Connection>, pulse: u32) -> Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let request = state.clone();
        let worker = thread::Builder::new()
            .name("Work playback".to_owned())
            .spawn(move || {
                follow(connection, pulse, request);
            })?;
        Ok(Self {
            state,
            worker: Some(worker),
        })
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.worker.as_ref().unwrap().is_finished(),
            "Work audio discovery stopped"
        );
        Ok(())
    }
    pub fn stop(&self, route: u64) -> Result<()> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if route == 0 || state.route == route {
            state.select(0, &[]);
            self.worker.as_ref().unwrap().thread().unpark();
        }
        Ok(())
    }
    pub fn read(
        &self,
        route: u64,
        sources: &[PlaybackSource],
        mixed: &mut [Option<Stereo>],
    ) -> Result<()> {
        ensure!(
            route != 0 && (1..=MAX_PLAYBACK_BLOCKS).contains(&mixed.len()),
            "invalid Work audio request"
        );
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.route != route || state.sources != sources {
            state.select(route, sources);
            self.worker.as_ref().unwrap().thread().unpark();
            return Ok(());
        }
        if state
            .verified
            .is_none_or(|t| t.elapsed() >= PLAYBACK_FENCE_BOUND)
        {
            return Ok(());
        }
        for (_, queue) in &mut state.tracks {
            mix_into(mixed, queue.drain(..));
        }
        Ok(())
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed = true;
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

fn follow(connection: Arc<Connection>, pulse: u32, state: Arc<Mutex<State>>) {
    let worker = thread::current();
    let _events = pw::watch(Arc::new(move || worker.unpark()));
    let mut streams: Vec<(u64, pw::Stream)> = Vec::new();
    let mut active = 0;
    let snapshot = || state.lock().unwrap_or_else(PoisonError::into_inner);
    while !connection.broken() {
        let (epoch, sources) = {
            let request = snapshot();
            if request.closed {
                break;
            }
            (request.epoch, request.sources.clone())
        };
        if active != epoch {
            active = epoch;
            streams.clear();
        }
        if sources.is_empty() {
            thread::park();
            continue;
        }
        let verified = Instant::now();
        let identities: Vec<_> = sources.iter().map(PlaybackSource::identity).collect();
        let nodes: Vec<_> = connection
            .nodes()
            .into_iter()
            .filter(|node| {
                node.plays()
                    && node.running
                    && node.serial != 0
                    && (node.pulse_server == 0 || node.pulse_server == pulse)
                    && node
                        .pid
                        .is_some_and(|pid| process::belongs_to(pid, &identities))
            })
            .map(|node| node.serial)
            .collect();
        if nodes.len() > 32 {
            break;
        }
        streams.retain(|(serial, stream)| nodes.contains(serial) && stream.check().is_ok());
        {
            let mut request = snapshot();
            if request.epoch != epoch {
                continue;
            }
            request
                .tracks
                .retain(|(id, _)| streams.iter().any(|(serial, _)| serial == id));
            request.verified = Some(verified);
        }
        for serial in nodes {
            if streams.iter().any(|(id, _)| *id == serial) {
                continue;
            }
            {
                let request = snapshot();
                if request.closed || request.epoch != epoch {
                    break;
                }
            }
            let open = pw::Open {
                kind: pw::Kind::AppCapture,
                target: Some(&serial.to_string()),
                name: "Work playback",
                rate: RATE,
                positions: &[3, 4],
                latency_frames: FRAMES as u32,
            };
            let feed = Arc::new(Feed {
                state: state.clone(),
                epoch,
                serial,
            });
            let Some(left) = PLAYBACK_VERIFY_INTERVAL.checked_sub(verified.elapsed()) else {
                break;
            };
            if let Ok(stream) = connection.stream_with_timeout(open, feed, left) {
                let mut request = snapshot();
                if request.closed || request.epoch != epoch {
                    break;
                }
                request
                    .tracks
                    .push((serial, VecDeque::with_capacity(MAX_PLAYBACK_BLOCKS)));
                streams.push((serial, stream));
            }
        }
        thread::park_timeout(PLAYBACK_VERIFY_INTERVAL.saturating_sub(verified.elapsed()));
    }
}
