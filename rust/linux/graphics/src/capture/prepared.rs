//! Prepare the selected video device while the client and host agree on stream settings.
//! The launch owns one VA display until its encoder takes it or the launch ends. Neither
//! another launch nor a late worker can leave one in the next stream's place.
use crate::encoder;
use butterpollo_config::config::Config;
use rubylight_linux_encode::Vaapi;
use std::{
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};

struct Ready {
    generation: u64,
    vaapi: Option<Vaapi>,
    release_vulkan: Option<mpsc::Sender<()>>,
}
static READY: Mutex<Ready> = Mutex::new(Ready {
    generation: 0,
    vaapi: None,
    release_vulkan: None,
});

pub struct Preparing(mpsc::Receiver<()>);
impl Preparing {
    pub fn wait(&self, limit: Duration, stop: &dyn Fn() -> bool) -> bool {
        let began = Instant::now();
        while !stop() {
            let Some(left) = limit.checked_sub(began.elapsed()) else {
                return false;
            };
            if self.0.recv_timeout(left.min(Duration::from_millis(50)))
                != Err(mpsc::RecvTimeoutError::Timeout)
            {
                break;
            }
        }
        true
    }
}

pub fn prepare(
    _output: &str,
    config: &Config,
    _ten_bit: bool,
    done: impl FnOnce(Instant, Duration) + Send + 'static,
) -> Preparing {
    let (making, ready) = mpsc::channel();
    let generation = advance();
    if !encoder::software(config) && crate::device_loss::DeviceLost::selected(config).is_none() {
        let adapter = config.get("adapter_name", "").to_owned();
        let pnp_id = config.get("adapter_pnp_id", "").to_owned();
        let setting = config.get("encoder", "auto").to_owned();
        let result = std::thread::Builder::new()
            .name("encoder-prepare".into())
            .spawn(move || {
                let began = Instant::now();
                match encoder::prepare(&adapter, &pnp_id, &setting) {
                    Ok(encoder::Prepared::Vaapi(device)) => {
                        let mut state = READY.lock().unwrap_or_else(|e| e.into_inner());
                        if state.generation == generation {
                            state.vaapi = Some(device);
                        }
                    }
                    Ok(encoder::Prepared::Vulkan(device)) => {
                        // An abandoned handshake may have no video worker to
                        // release the device. Bound the warmup to the launch.
                        let (release, idle) = mpsc::channel();
                        let mut state = READY.lock().unwrap_or_else(|e| e.into_inner());
                        if state.generation != generation {
                            return;
                        }
                        state.release_vulkan = Some(release);
                        drop(state);
                        done(began, began.elapsed());
                        drop(making);
                        let _ = idle.recv_timeout(Duration::from_secs(30));
                        drop(device);
                        return;
                    }
                    Err(error) => {
                        tracing::debug!(error = %format!("{error:#}"), "GPU not prepared")
                    }
                }
                done(began, began.elapsed());
                drop(making);
            });
        if let Err(error) = result {
            tracing::debug!(%error, "GPU not prepared");
        }
    }
    Preparing(ready)
}

fn advance() -> u64 {
    let mut state = READY.lock().unwrap_or_else(|e| e.into_inner());
    state.generation = state.generation.wrapping_add(1);
    let old = (state.vaapi.take(), state.release_vulkan.take());
    let generation = state.generation;
    drop(state);
    drop(old);
    generation
}

pub fn release() {
    advance();
}

pub(crate) fn take(node: &str) -> Option<Vaapi> {
    let mut state = READY.lock().unwrap_or_else(|e| e.into_inner());
    state.vaapi.take_if(|device| device.node() == node)
}
