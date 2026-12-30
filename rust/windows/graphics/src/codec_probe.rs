//! Optional Vulkan codec detection is isolated from the streaming host.
//!
//! An injected overlay can fault on a device that a short capability probe has
//! already destroyed. A failed or stalled probe must not take down AV1/HEVC.
use crate::{
    capture,
    encoder::Encoder,
    user_helper::{HelperPipeExt, UserChild, UserLauncher},
};
use anyhow::{Result, bail, ensure};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{
    graphics_check::{Case, Measured, Outcome, shortened},
    rtsp::Negotiated,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

#[cfg(target_os = "linux")]
mod linux;

const PIPE_PREFIX: &str = r"\\.\pipe\Butterpollo.CodecProbe.";
const TIMEOUT: Duration = Duration::from_secs(15);
/// A packed probe takes about 0.4 s per mode; a hardware encoder call over 2 s
/// has hung. PyroWave's Vulkan probe takes about 2 s when healthy and is not
/// judged.
#[cfg_attr(target_os = "macos", allow(dead_code))]
const HANG: Duration = Duration::from_secs(2);
const FLAGS: u32 = 0x0780_0000;
#[cfg_attr(target_os = "macos", allow(dead_code))]
const STATUS_DLL_INIT_FAILED: u32 = 0xC000_0142;

/// The probe could not run in the signed-in user's session yet: nobody is
/// signed in, or Windows could not initialize the child on the session's
/// desktop (STATUS_DLL_INIT_FAILED while it is still signing the user in).
/// Probing again later can succeed.
#[derive(Debug)]
pub struct SessionNotReady(String);
impl std::fmt::Display for SessionNotReady {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SessionNotReady {}

/// The probe did not answer within its time limit, as when other work keeps
/// the CPU busy. Probing again once the host is idle can succeed.
#[derive(Debug)]
pub struct TimedOut;
impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("optional codec probe timed out")
    }
}
impl std::error::Error for TimedOut {}

/// The caller stopped the probe, as when a stream wants the encoder. The
/// worker is dropped, which ends its job and the child with it.
#[derive(Debug)]
pub struct Interrupted;
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("optional codec probe stopped for a stream")
    }
}
impl std::error::Error for Interrupted {}

/// The worker ended before it replied, with the exit code in the message: a
/// fault in a graphics driver or an injected overlay (0xc0000005) or an error
/// exit. On one RTX 5070 it came and went between host starts (issue #94),
/// so a few more tries can find the codec.
#[derive(Debug)]
pub struct Crashed(String);
impl std::fmt::Display for Crashed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Crashed {}

/// The worker answered and no PyroWave mode worked, with what each said: the runtime is missing
/// or of another version, or the card or its driver cannot do it. Asking again changes nothing
/// until the driver does.
#[derive(Debug)]
pub struct NoUsableMode(String);
impl std::fmt::Display for NoUsableMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no usable codec mode: {}", self.0)
    }
}
impl std::error::Error for NoUsableMode {}
impl NoUsableMode {
    pub fn new(said: impl Into<String>) -> Self {
        Self(said.into())
    }
}

impl SessionNotReady {
    /// For a fake probe in tests.
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}
impl Crashed {
    /// For a fake probe in tests.
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn early_exit(code: u32) -> anyhow::Error {
    let message = format!("optional codec probe exited before replying (0x{code:08x})");
    if code == STATUS_DLL_INIT_FAILED {
        SessionNotReady(message).into()
    } else {
        Crashed(message).into()
    }
}
/// A pipe that breaks before the reply means the worker ended. Its exit code
/// says how; the pipe's own error ("The pipe has been ended") said neither,
/// which left issue #94 without the code of the fault.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn ended(worker: &dyn UserChild, error: anyhow::Error) -> anyhow::Error {
    match worker.wait(Duration::from_secs(1)) {
        Ok(code) => early_exit(code),
        Err(_) => error,
    }
}
/// `requested` is when the worker got a packed request, None for PyroWave
/// or before the request. A worker still running [`HANG`] after it when a
/// stream stops it may hold an encoder call that hung, and the stream opens
/// the encoder at once: that is warned about.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn hang_watch(packed: Option<&Negotiated>) -> Option<Instant> {
    packed.map(|_| Instant::now())
}
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn check_worker(
    exit_code: Option<u32>,
    now: Instant,
    deadline: Instant,
    stopped: bool,
    requested: Option<Instant>,
) -> Result<()> {
    if stopped {
        if let Some(elapsed) = requested
            .map(|at| now.saturating_duration_since(at))
            .filter(|elapsed| *elapsed >= HANG)
        {
            tracing::warn!(
                elapsed_ms = elapsed.as_millis() as u64,
                "optional codec probe still ran when a stream stopped it; the encoder may have hung"
            );
        }
        return Err(Interrupted.into());
    }
    if let Some(code) = exit_code {
        return Err(early_exit(code));
    }
    if now >= deadline {
        return Err(TimedOut.into());
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    output: String,
    /// The encoding GPU the settings name, as the stream will use it.
    adapter_name: String,
    adapter_pnp_id: String,
    #[serde(default)]
    capture: String,
    #[serde(default)]
    packed: Option<Negotiated>,
    #[serde(default)]
    encoder_options: BTreeMap<String, String>,
    /// A try of the graphics card check instead of a probe.
    #[serde(default)]
    check: Option<Case>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum Reply {
    Done {
        flags: u32,
        errors: Vec<String>,
    },
    Error {
        message: String,
    },
    Checked {
        measured: Box<Measured>,
    },
    /// The driver stopped during a check. A hardware submission failure
    /// on Linux must also stop GPU work in the process that asked.
    Lost {
        message: String,
        #[cfg(target_os = "linux")]
        #[serde(default)]
        fatal: bool,
    },
}

/// Probe PyroWave in a child process. `stop` is checked while it runs:
/// true ends the child with [`Interrupted`].
pub fn pyrowave_with(
    config: &Config,
    stop: &dyn Fn() -> bool,
    launcher: &dyn UserLauncher,
) -> Result<u32> {
    run(config, None, stop, launcher)
}

/// Probe one packed 4:4:4 mode in a child process, stopped as `pyrowave_with` is.
pub fn packed_with(
    config: &Config,
    stream: &Negotiated,
    stop: &dyn Fn() -> bool,
    launcher: &dyn UserLauncher,
) -> Result<()> {
    stream.validate()?;
    ensure!(
        rubylight_protocol::packed444::supported(stream.chroma_packing),
        "invalid packed probe request"
    );
    let flag = u32::from(rubylight_protocol::packed444::mode_bit(
        stream.codec,
        stream.ten_bit(),
    ));
    ensure!(
        run(config, Some(stream), stop, launcher)? == flag,
        "packed hardware encoder produced no complete probe sequence"
    );
    Ok(())
}

/// Tries one stream of the graphics card check in a child process, so that a driver that fails
/// takes only the child along. The error is [`Interrupted`] or [`SessionNotReady`] when nothing
/// was tried.
pub fn check_with(
    config: &Config,
    case: Case,
    stop: &dyn Fn() -> bool,
    launcher: &dyn UserLauncher,
) -> Result<Outcome> {
    let request = Request {
        encoder_options: encoder_options(config),
        check: Some(case),
        ..Request::on_gpu_of(config)
    };
    checked(ask(&request, stop, launcher))
}

/// What a check's answer says about the driver.
fn checked(reply: Result<Reply>) -> Result<Outcome> {
    match reply {
        Ok(Reply::Checked { measured }) => Ok(Outcome::Measured(measured)),
        Ok(Reply::Error { message }) => Ok(Outcome::Refused(message)),
        Ok(Reply::Lost { message, .. }) => Ok(Outcome::Broke(message)),
        Ok(Reply::Done { .. }) => bail!("the graphics card check got a probe's answer"),
        Err(error) if error.is::<Interrupted>() || error.is::<SessionNotReady>() => Err(error),
        Err(error) if error.is::<TimedOut>() => Ok(Outcome::Unfinished),
        // It crashed or failed as it closed the encoder.
        Err(error) => Ok(Outcome::Broke(format!("{error:#}"))),
    }
}

impl Request {
    #[cfg(target_os = "linux")]
    fn selection(&self) -> Config {
        let mut config = Config::default();
        config.values.clone_from(&self.encoder_options);
        config
            .values
            .insert("adapter_name".into(), self.adapter_name.clone());
        config
            .values
            .insert("adapter_pnp_id".into(), self.adapter_pnp_id.clone());
        config
    }
    /// A request for the GPU a stream with `config` encodes on.
    fn on_gpu_of(config: &Config) -> Self {
        Self {
            output: config.get("output_name", "").into(),
            adapter_name: config.get("adapter_name", "").into(),
            adapter_pnp_id: config.get("adapter_pnp_id", "").into(),
            capture: config.get("capture", "auto").into(),
            packed: None,
            encoder_options: BTreeMap::new(),
            check: None,
        }
    }
}

fn run(
    config: &Config,
    packed: Option<&Negotiated>,
    stop: &dyn Fn() -> bool,
    launcher: &dyn UserLauncher,
) -> Result<u32> {
    let mut request = Request::on_gpu_of(config);
    if let Some(stream) = packed {
        request.packed = Some(stream.clone());
        request.encoder_options = encoder_options(config);
    }
    match ask(&request, stop, launcher)? {
        Reply::Done { flags, errors } => {
            let allowed = if packed.is_some() {
                u32::from(rubylight_protocol::packed444::ALL_MODES)
            } else {
                FLAGS
            };
            ensure!(flags & !allowed == 0, "invalid optional codec flags");
            if packed.is_some() {
                ensure!(
                    flags != 0,
                    "packed encoder unavailable: {}",
                    errors.join("; ")
                );
                return Ok(flags);
            }
            if flags == 0 {
                return Err(NoUsableMode::new(errors.join("; ")).into());
            }
            for error in errors {
                tracing::debug!(%error, "optional codec mode unavailable");
            }
            Ok(flags)
        }
        Reply::Error { message } | Reply::Lost { message, .. } => {
            bail!("optional codec probe: {message}")
        }
        Reply::Checked { .. } => bail!("the optional codec probe got a check's answer"),
    }
}

/// The other probes ask about modes macOS does not have here yet; no helper process is needed
/// to say so.
#[cfg(target_os = "macos")]
fn ask(request: &Request, stop: &dyn Fn() -> bool, _: &dyn UserLauncher) -> Result<Reply> {
    if stop() {
        return Err(Interrupted.into());
    }
    Ok(if request.check.is_some() {
        Reply::Error {
            message: "This video mode isn't available on macOS yet".into(),
        }
    } else {
        Reply::Done {
            flags: 0,
            errors: vec!["This video mode isn't available on macOS yet".into()],
        }
    })
}

/// Starts a child, hands it `request` and returns its answer.
#[cfg(not(target_os = "macos"))]
fn ask(request: &Request, stop: &dyn Fn() -> bool, launcher: &dyn UserLauncher) -> Result<Reply> {
    #[cfg(target_os = "linux")]
    if let Some(loss) = crate::device_loss::DeviceLost::selected(&request.selection()) {
        return Err(loss.into());
    }
    #[cfg(target_os = "linux")]
    let slept = crate::device_loss::DeviceLost::interrupted_by_sleep();
    #[cfg(target_os = "linux")]
    let stop = &|| stop() || slept();
    // A stream that started while the caller waited gets the encoder alone.
    if stop() {
        return Err(Interrupted.into());
    }
    #[cfg(target_os = "linux")]
    let lease = if request.packed.is_some() || request.check.is_some() {
        crate::encoder::child_check(&request.selection()).map_err(linux::admission)?
    } else {
        None
    };
    // The pipe admits only the signed-in user, so it fails before sign-in.
    let (pipe, name) = launcher
        .pipe_server(PIPE_PREFIX)
        .map_err(|error| SessionNotReady(format!("{error:#}")))?;
    let program = std::env::current_exe()?;
    let worker = launcher
        .spawn_user(
            &program,
            &[
                "--codec-probe-worker".into(),
                name.into(),
                "--codec-probe-parent".into(),
                std::process::id().to_string().into(),
            ],
        )
        .map_err(|error| SessionNotReady(format!("start optional codec probe: {error:#}")))?;
    #[cfg(windows)]
    let opening = (request.packed.is_some() || request.check.is_some())
        .then(|| crate::amf::OPENING.enter())
        .transpose()?;
    let mut dispatched = false;
    let result = exchange(
        request,
        stop,
        &*worker,
        &*pipe,
        &mut dispatched,
        #[cfg(target_os = "linux")]
        lease.as_ref(),
    );
    #[cfg(windows)]
    if let Some(mut pending) = opening
        && dispatched
        && result.is_err()
    {
        let _ = worker.terminate();
        *pending = Some(Box::new(move || worker.wait(HANG).map(|_| ())));
    }
    #[cfg(target_os = "linux")]
    if let Some(lease) = lease {
        return result.map_err(|error| {
            linux::finish(lease, worker, dispatched, &error);
            if dispatched {
                error
            } else {
                linux::before_dispatch(error)
            }
        });
    }
    result
}

#[cfg(not(target_os = "macos"))]
fn exchange(
    request: &Request,
    stop: &dyn Fn() -> bool,
    worker: &dyn UserChild,
    pipe: &dyn crate::user_helper::HelperPipe,
    dispatched: &mut bool,
    #[cfg(target_os = "linux")] lease: Option<&crate::encoder::ChildCheck>,
) -> Result<Reply> {
    let pid = worker.pid();
    let deadline = Instant::now() + TIMEOUT;
    let check = |requested: Option<Instant>| -> Result<()> {
        check_worker(
            worker.exit_code()?,
            Instant::now(),
            deadline,
            stop(),
            requested,
        )?;
        std::thread::sleep(Duration::from_millis(5));
        Ok(())
    };
    while !pipe.connected(pid)? {
        check(None)?;
    }
    #[cfg(target_os = "linux")]
    let latch = crate::device_loss::DeviceLost::watch_probe();
    if stop() {
        return Err(Interrupted.into());
    }
    pipe.send_json(request)
        .map_err(|error| ended(worker, error))?;
    *dispatched = true;
    let requested = hang_watch(request.packed.as_ref());
    let reply = loop {
        match pipe.receive_json::<Reply>() {
            Ok(Some(reply)) => break reply,
            Ok(None) => check(requested)?,
            Err(error) => return Err(ended(worker, error)),
        }
    };
    // Record a fatal reply before acknowledging it, even if the worker
    // then crashes or the pipe closes during shutdown.
    #[cfg(target_os = "linux")]
    if matches!(reply, Reply::Lost { fatal: true, .. }) {
        // Preserve a real AMD failure even when sleep has retired the old
        // native latch and the pipe closes before the acknowledgement.
        if let Some(lease) = lease {
            lease.pause();
        }
        let node = capture::stream_node(&request.selection()).ok();
        latch(node.as_deref().and_then(std::path::Path::to_str));
    }
    pipe.send_json(&())?;
    let exit = worker.wait(Duration::from_secs(1));
    #[cfg(target_os = "linux")]
    let exit = exit.map_err(|_| TimedOut)?;
    #[cfg(windows)]
    let exit = exit?;
    ensure!(exit == 0, "optional codec probe failed during shutdown");
    #[cfg(target_os = "linux")]
    if let Some(loss) = crate::device_loss::DeviceLost::selected(&request.selection()) {
        return Err(loss.into());
    }
    Ok(reply)
}

/// The settings the packed probe's encoder reads: the encoder choice and
/// the native AMF and NVENC tuning. Legacy FFmpeg QSV keys stay retired.
fn encoder_options(config: &Config) -> BTreeMap<String, String> {
    config
        .values
        .iter()
        .filter(|(key, _)| {
            key.starts_with("amd_")
                || key.starts_with("nvenc_")
                || matches!(key.as_str(), "encoder" | "stream_preset")
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Probe what `request` asks for. The PyroWave encoders stay open in `open`
/// for [`worker`] to end the process with.
fn probe(request: &Request, open: &mut Vec<Encoder>) -> Result<Reply> {
    let _com = capture::ComGuard::new()?;
    let image = capture::Image {
        width: 640,
        height: 480,
        stride: 2560,
        bytes: vec![128; 640 * 480 * 4],
        captured: Instant::now(),
        pixel: capture::Pixel::Bgra8,
    };
    let mut flags = 0;
    let mut errors = Vec::new();
    let mut gpu = Config::default();
    for (key, value) in [
        ("adapter_name", &request.adapter_name),
        ("adapter_pnp_id", &request.adapter_pnp_id),
        ("capture", &request.capture),
    ] {
        if !value.is_empty() {
            gpu.values.insert(key.into(), value.clone());
        }
    }
    if let Some(case) = request.check {
        gpu.values.extend(request.encoder_options.clone());
        return Ok(
            crate::graphics_check::measure(case, &request.output, &gpu).map_or_else(
                |error| {
                    let message = shortened(&format!("{error:#}"), 600);
                    match crate::device_loss::DeviceLost::from_error(&error) {
                        Some(_) => Reply::Lost {
                            message,
                            #[cfg(target_os = "linux")]
                            fatal: crate::device_loss::DeviceLost::selected(&gpu).is_some(),
                        },
                        None => Reply::Error { message },
                    }
                },
                |measured| Reply::Checked {
                    measured: Box::new(measured),
                },
            ),
        );
    }
    if let Some(mode) = &request.packed {
        mode.validate()?;
        ensure!(
            rubylight_protocol::packed444::supported(mode.chroma_packing),
            "invalid packed probe request"
        );
        gpu.values.extend(request.encoder_options.clone());
        let mut encoder = Probe {
            encoder: Encoder::new_options(mode, &request.output, &gpu)?,
            image: &image,
            bitrate_kbps: mode.bitrate_kbps,
        };
        packed_sequence(&mut encoder, PACKED_FRAME_WAIT)?;
        return Ok(Reply::Done {
            flags: u32::from(rubylight_protocol::packed444::mode_bit(
                mode.codec,
                mode.ten_bit(),
            )),
            errors,
        });
    }
    for (hdr, yuv444, bit) in [
        (false, false, 0x0080_0000),
        (false, true, 0x0100_0000),
        (true, false, 0x0200_0000),
        (true, true, 0x0400_0000),
    ] {
        #[cfg(target_os = "linux")]
        if let Some(loss) = crate::device_loss::DeviceLost::selected(&request.selection()) {
            return Err(loss.into());
        }
        let mode = Negotiated {
            width: 640,
            height: 480,
            fps: 30,
            bitrate_kbps: 2000,
            codec: 3,
            hdr,
            yuv444,
            ..Default::default()
        };
        let result = Encoder::new_options(&mode, &request.output, &gpu).and_then(|mut encoder| {
            let encoded = first_frame(&mut encoder, &image, mode.bitrate_kbps);
            open.push(encoder);
            encoded
        });
        match result {
            Ok(true) => flags |= bit,
            Ok(false) => errors.push(format!("HDR={hdr} 4:4:4={yuv444}: no encoded frame")),
            Err(error) => errors.push(
                format!("HDR={hdr} 4:4:4={yuv444}: {error:#}")
                    .chars()
                    .take(600)
                    .collect(),
            ),
        }
    }
    Ok(Reply::Done { flags, errors })
}
/// Whether `encoder` returns a frame within eight tries.
fn first_frame(encoder: &mut Encoder, image: &capture::Image, bitrate_kbps: u32) -> Result<bool> {
    for frame in 0..8 {
        if !encoder.encode(image, frame == 0, bitrate_kbps)?.is_empty() {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(false)
}

/// How long the driver has to return each packed probe frame once it is
/// submitted.
const PACKED_FRAME_WAIT: Duration = Duration::from_secs(3);
/// The packed probe's view of an encoder: submit a frame, then collect what
/// it returns.
trait Sequence {
    /// Submits one frame and returns how many encoded frames came back with it.
    fn submit(&mut self, idr: bool) -> Result<usize>;
    fn pending(&self) -> bool;
    fn collect(&mut self) -> Result<usize>;
}
struct Probe<'a> {
    encoder: Encoder,
    image: &'a capture::Image,
    bitrate_kbps: u32,
}
impl Sequence for Probe<'_> {
    fn submit(&mut self, idr: bool) -> Result<usize> {
        let encoded = self.encoder.encode(self.image, idr, self.bitrate_kbps)?;
        Ok(frames(encoded.iter().map(|encoded| encoded.unit)))
    }
    fn pending(&self) -> bool {
        self.encoder.pending()
    }
    fn collect(&mut self) -> Result<usize> {
        let encoded = self.encoder.poll()?;
        Ok(frames(encoded.iter().map(|encoded| encoded.unit)))
    }
}
/// The frames that `units` finish. With slice delivery a P-frame comes back
/// as its slices, ending with `Last`: one frame, not one per slice. `auto`
/// slices a picture of [`AUTO_SLICE_PIXELS`] or more, and a packed stream's
/// coded picture is twice the height (2560x1600 codes 2560x3200), so counting
/// slices failed packed HEVC above 2560x1208 with "failed to return frame 2"
/// (issue #76).
///
/// [`AUTO_SLICE_PIXELS`]: butterpollo_media_policy::encoder_policy::AUTO_SLICE_PIXELS
fn frames(units: impl Iterator<Item = crate::encoder::Unit>) -> usize {
    units
        .filter(|unit| !matches!(unit, crate::encoder::Unit::Slice { .. }))
        .count()
}
/// Three frames, each returned before the next is submitted. Each frame's
/// wait starts once it is submitted: the first upload and conversion after a
/// driver start can take seconds (4.7 s on an RX 7900 XT), and counting that
/// against the driver failed a codec the stream encodes fine.
fn packed_sequence(encoder: &mut impl Sequence, wait: Duration) -> Result<()> {
    let mut count = 0;
    for frame in 0..3 {
        let submitting = Instant::now();
        count += encoder.submit(frame == 0)?;
        let submitted = Instant::now();
        while encoder.pending() && submitted.elapsed() < wait {
            count += encoder.collect()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        ensure!(
            count == frame + 1,
            "packed encoder failed to return frame {} within {} ms of submitting it (submitting took {} ms)",
            frame + 1,
            wait.as_millis(),
            submitted.duration_since(submitting).as_millis()
        );
    }
    Ok(())
}

pub fn worker_with(name: &str, parent: u32, launcher: &dyn UserLauncher) -> Result<()> {
    let pipe = launcher.pipe_client(name, parent, PIPE_PREFIX)?;
    let deadline = Instant::now() + TIMEOUT;
    let request = loop {
        if let Some(request) = pipe.receive_json::<Request>()? {
            break request;
        }
        ensure!(
            Instant::now() < deadline,
            "optional codec request timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut open = Vec::new();
    let reply = probe(&request, &mut open).unwrap_or_else(|error| Reply::Error {
        message: format!("{error:#}").chars().take(600).collect(),
    });
    #[cfg(target_os = "linux")]
    let reply = match crate::device_loss::DeviceLost::selected(&request.selection()) {
        Some(loss) => Reply::Lost {
            message: loss.to_string(),
            fatal: true,
        },
        None => reply,
    };
    pipe.send_json(&reply)?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while pipe.receive_json::<()>()?.is_none() {
        ensure!(
            Instant::now() < deadline,
            "optional codec reply was not acknowledged"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    if !open.is_empty() {
        end_without_teardown(open);
    }
    Ok(())
}
/// Ends the worker with its PyroWave encoders still open, once the host has
/// the reply. On one RTX 5070 the worker exited before replying on half of
/// its host starts, as long into the probe as a probe that passed, so most
/// likely as the encoders closed (issue #94). A Vulkan driver or an injected
/// overlay can fault on a device that is being destroyed; closing none of
/// them leaves nothing to fault on. Windows frees what the process held, and
/// TerminateProcess runs no DLL detach code either.
fn end_without_teardown(open: Vec<Encoder>) -> ! {
    std::mem::forget(open);
    // SAFETY: Ends this process, whose reply is sent and acknowledged; the
    // pseudo-handle needs no closing.
    #[cfg(windows)]
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::process_info::exit_worker();
    #[cfg(windows)]
    std::process::exit(0)
}

#[cfg(test)]
mod tests;
