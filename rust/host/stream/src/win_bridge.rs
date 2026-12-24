//! Cross-crate platform wiring bridging graphics, display, and I/O leaf crates in `rust/host`.
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_media_policy::{WarningSink, rtsp::Negotiated};
#[cfg(windows)]
use butterpollo_media_policy::{display_swap_chain, encoder_gpu::AMD_VENDOR};
use butterpollo_session::{session::Warnings, state::recovery};
use butterpollo_win_display::{
    display::{self, RenderAdapter},
    display_recovery::{self, RecoveryHooks},
};
use butterpollo_win_graphics::{
    capture::{self, Capture, CaptureEnv, GpuImage},
    encoder::Encoder,
    timing::StreamingScope,
    user_helper::{HelperPipe, PipedUserChild, UserChild, UserLauncher},
};
use butterpollo_win_io::{
    audio_route,
    input::{self, RectHooks},
    ipc::Pipe,
    limiter,
    os::io::OwnedHandle,
    process::{self, Process, Target},
    wifi_scan,
};
use std::{collections::BTreeMap, ffi::OsString, path::Path, sync::Arc, time::Duration};

#[cfg(windows)]
mod vdd;

struct HostPipe(Pipe);
impl HelperPipe for HostPipe {
    fn connected(&self, expected_pid: u32) -> Result<bool> {
        self.0.connected(expected_pid)
    }
    fn send_bytes(&self, bytes: &[u8]) -> Result<()> {
        self.0.send_bytes(bytes)
    }
    fn receive_bytes(&self) -> Result<Option<Vec<u8>>> {
        self.0.receive_bytes()
    }
}

struct HostChild(Process);
impl UserChild for HostChild {
    fn pid(&self) -> u32 {
        self.0.pid
    }
    fn exit_code(&self) -> Result<Option<u32>> {
        self.0.exit_code()
    }
    fn wait(&self, timeout: Duration) -> Result<u32> {
        self.0.wait(timeout)
    }
    fn terminate(&self) -> Result<()> {
        self.0.terminate()
    }
    fn duplicate_into(&self, raw_handle: usize) -> Result<u64> {
        self.0.duplicate_into_raw(raw_handle)
    }
    fn duplicate_resource(&self, raw_handle: usize) -> Result<OwnedHandle> {
        self.0.duplicate_resource(raw_handle)
    }
}

pub struct HostUserLauncher;
impl UserLauncher for HostUserLauncher {
    fn pipe_server(&self, prefix: &str) -> Result<(Box<dyn HelperPipe>, String)> {
        let (pipe, name) = Pipe::server(prefix)?;
        Ok((Box::new(HostPipe(pipe)), name))
    }
    fn pipe_client(&self, name: &str, parent: u32, prefix: &str) -> Result<Box<dyn HelperPipe>> {
        Ok(Box::new(HostPipe(Pipe::client(name, parent, prefix)?)))
    }
    fn spawn_user(&self, program: &Path, args: &[OsString]) -> Result<Box<dyn UserChild>> {
        Ok(Box::new(HostChild(Process::spawn(
            program,
            args,
            None,
            Target::User { elevated: false },
            &BTreeMap::new(),
            true,
        )?)))
    }
    fn spawn_user_piped(&self, program: &Path, args: &[OsString]) -> Result<PipedUserChild> {
        let child = Process::spawn_piped(program, args, Target::User { elevated: false })?;
        Ok(PipedUserChild {
            process: Box::new(HostChild(child.process)),
            stdin: child.stdin,
            stdout: child.stdout,
            stderr: child.stderr,
        })
    }
    fn user_sid(&self) -> Option<String> {
        process::user_sid()
    }
}

pub(crate) fn user_launcher() -> Arc<dyn UserLauncher> {
    Arc::new(HostUserLauncher)
}

pub(crate) fn capture_env() -> CaptureEnv {
    CaptureEnv {
        #[cfg(windows)]
        vdd: Some(vdd::bridge()),
        user_launcher: Some(user_launcher()),
    }
}

/// RTSS's frame limit and the graphics driver's: one that fails doesn't keep the other.
fn recover_frame_limits(directory: &Path) -> Result<()> {
    let rtss = limiter::recover(directory);
    #[cfg(windows)]
    let rtss = match butterpollo_win_graphics::nvidia_settings::recover_frame_limit(directory) {
        Ok(()) => rtss,
        Err(driver) => match rtss {
            Ok(()) => Err(driver),
            Err(rtss) => Err(rtss.context(format!("{driver:#}"))),
        },
    };
    rtss
}

pub fn recovery_hooks() -> RecoveryHooks {
    RecoveryHooks {
        limiter: recover_frame_limits,
        audio: audio_route::recover,
        microphone: audio_route::recover_microphone,
    }
}

pub fn install_hooks() {
    recovery::set_journal(recovery::Journal {
        audio: display_recovery::audio,
        microphone: display_recovery::microphone,
        external: display_recovery::external,
    });
    #[cfg(target_os = "linux")]
    input::set_cursor_source(capture::cursor_at);
    input::set_rect_hooks(RectHooks {
        window_rect: capture::window_target_rect,
        display_name_for_id: |id| {
            display::monitors()
                .ok()
                .and_then(|all| all.into_iter().find(|m| m.matches(id)))
                .map(|m| m.display_name)
        },
    });
}

/// The GPU a virtual display renders on: the one the Graphics card setting
/// names, else the one Automatic pins, resolved as `idd-push` capture
/// resolves the GPU it opens on (`capture::render_gpu`).
fn render_adapter(name: &str, pnp_id: &str) -> Result<Option<RenderAdapter>> {
    let gpus = capture::gpus()?;
    Ok(
        capture::render_gpu(&gpus, name, pnp_id)?.map(|gpu| RenderAdapter {
            name: gpu.name.clone(),
            luid: gpu.luid,
        }),
    )
}

pub(crate) fn configured_render_adapter(config: &Config) -> Option<RenderAdapter> {
    display::configured_render_adapter_with(config, render_adapter)
}

/// Whether a GPU is built into the processor; also when Windows does not say, for then the swap chain
/// stays the one every card can do.
#[cfg(windows)]
fn built_in(gpus: &[capture::Gpu], gpu: &capture::Gpu) -> bool {
    capture::integrated(gpus, gpu).unwrap_or_else(|error| {
        tracing::warn!(gpu = %gpu.name, error = %format!("{error:#}"), "Windows does not say whether this GPU is built into the processor; taking it for one that is");
        true
    })
}

#[cfg(windows)]
fn cards(gpus: &[capture::Gpu]) -> Vec<display_swap_chain::Card> {
    let card = |gpu: &capture::Gpu| display_swap_chain::Card {
        name: gpu.name.clone(),
        vendor: gpu.vendor,
        integrated: gpu.vendor == AMD_VENDOR && built_in(gpus, gpu),
        luid: gpu.luid,
    };
    gpus.iter().map(card).collect()
}

/// What the swap chain of a virtual display follows from (`virtual_display_d3d12`).
#[cfg(windows)]
pub(crate) fn swap_chain_options(config: &Config) -> display::SwapChainOptions {
    display::SwapChainOptions {
        choice: display_swap_chain::Choice::of(config),
        raise_copies: display_swap_chain::CopyPriority::wanted(config),
        cards: display::CardList::new(|| match capture::gpus() {
            Ok(gpus) => cards(&gpus),
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "the graphics cards could not be listed for the virtual display's swap chain");
                Vec::new()
            }
        }),
    }
}

/// What Automatic does with a virtual display on this PC, for the settings page: `driver` is
/// whether the display driver offers the D3D12 copy queue.
#[cfg(windows)]
pub fn automatic_swap_chain(config: &Config, gpus: &[capture::Gpu], driver: bool) -> String {
    let [name, pnp_id] = ["adapter_name", "adapter_pnp_id"].map(|key| config.get(key, ""));
    let pinned = capture::asked_render_gpu(gpus, name, pnp_id).ok().flatten();
    let cards = cards(gpus);
    let card = display_swap_chain::rendering(&cards, pinned.map(|gpu| gpu.luid));
    display::automatic_swap_chain(driver, card).sentence()
}

/// The console warning a chosen GPU that is gone after a driver restart sets.
const RENDER_GPU_WARNING: &str = "display_render_gpu";

/// Resolves the virtual display's GPU again, from the same setting, after a
/// driver restart or a GPU reset; a chosen GPU that is gone is a warning on
/// the stream's console (`warnings`) until it returns.
pub(crate) fn render_resolver(
    config: &Config,
    warnings: Option<Arc<Warnings>>,
) -> display::RenderResolver {
    let [name, pnp_id] =
        ["adapter_name", "adapter_pnp_id"].map(|key| config.get(key, "").to_string());
    display::RenderResolver::new(move || {
        let resolved = render_adapter(&name, &pnp_id);
        if let Some(warnings) = &warnings {
            match &resolved {
                Ok(_) => warnings.clear(RENDER_GPU_WARNING),
                Err(error) => warnings.set(RENDER_GPU_WARNING, &format!("{error:#}")),
            }
        }
        resolved
    })
}

pub(crate) fn enter_streaming_scope() -> StreamingScope {
    StreamingScope::enter_with(|| {
        wifi_scan::enter_streaming_mode().map(|guard| Box::new(guard) as Box<dyn Send>)
    })
}

/// Keep the process away from the Linux video driver after a fatal submission.
/// A newly disconnected device still follows ordinary hotplug recovery.
pub(crate) const GPU_STOPPED: &str = "The video driver stopped responding. Hardware encoding is paused. Check the system log and restart Rubylight when the driver is healthy.";

pub(crate) fn hardware_stopped() -> bool {
    #[cfg(target_os = "linux")]
    return butterpollo_win_graphics::device_loss::DeviceLost::fatal_latched();
    #[cfg(windows)]
    false
}

/// What a stream that shows the virtual display `registration` saw of it beside its capture. The
/// next display is then copied at normal priority, if this one was at the highest on NVIDIA.
pub(crate) fn report_display(
    registration: u64,
    event: butterpollo_media_policy::display_swap_chain::Event,
) {
    #[cfg(windows)]
    display::report_swap_chain(registration, event);
    #[cfg(not(windows))]
    let _ = (registration, event);
}

pub(crate) fn encoder_stopped(config: &Config) -> bool {
    hardware_stopped() && config.get("encoder", "auto") != "software"
}

pub(crate) fn probe_packed(
    config: &Config,
    stream: &Negotiated,
    stop: &dyn Fn() -> bool,
) -> Result<()> {
    anyhow::ensure!(!encoder_stopped(config), GPU_STOPPED);
    butterpollo_win_graphics::codec_probe::packed_with(config, stream, stop, &HostUserLauncher)
}

/// Tries one stream of the graphics card check (`state::graphics_check`).
pub fn check_graphics(
    config: &Config,
    case: butterpollo_media_policy::graphics_check::Case,
    stop: &dyn Fn() -> bool,
) -> Result<butterpollo_media_policy::graphics_check::Outcome> {
    anyhow::ensure!(!encoder_stopped(config), GPU_STOPPED);
    butterpollo_win_graphics::codec_probe::check_with(config, case, stop, &HostUserLauncher)
}

pub(crate) fn probe_pyrowave(config: &Config, stop: &dyn Fn() -> bool) -> Result<u32> {
    anyhow::ensure!(!hardware_stopped(), GPU_STOPPED);
    butterpollo_win_graphics::codec_probe::pyrowave_with(config, stop, &HostUserLauncher)
}

pub fn open_capture(
    target: &str,
    kind: &str,
    hdr: bool,
    config: &Config,
    warnings: Arc<Warnings>,
) -> Result<Capture> {
    Capture::open_for_stream_with_env(target, kind, hdr, config, warnings, &capture_env())
}

pub(crate) fn switch_capture(
    capture: &mut Capture,
    target: &str,
    kind: &str,
    hdr: bool,
    config: &Config,
    warnings: Arc<Warnings>,
) -> Option<Result<Capture>> {
    #[cfg(windows)]
    let switched = {
        let bridge = Some(&vdd::HostVddBridge as &dyn capture::idd_push::VddBridge);
        capture.switch_on_device_with_vdd(target, kind, hdr, config, warnings, bridge)
    };
    #[cfg(not(windows))]
    let switched = capture.switch_on_device(target, kind, hdr, config, warnings);
    switched
}

pub(crate) fn new_encoder_gpu(
    stream: &Negotiated,
    image: &GpuImage,
    config: &Config,
    warnings: &Arc<Warnings>,
    allow_compute: bool,
) -> Result<Encoder> {
    let sink: Arc<dyn WarningSink> = warnings.clone();
    Encoder::new_gpu_reported_with_compute(stream, image, config, &sink, allow_compute)
}
