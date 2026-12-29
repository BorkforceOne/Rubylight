//! Frame Warp on this host (docs/frame-warp.md). The video thread runs the GPU passes over
//! each new capture after its frame went to the encoder and hands their readbacks to a
//! worker, which measures and fits them off the frame path and outside the host's lock
//! ([`butterpollo_session::session::FrameWarpState`]). What a game taught the host is kept for
//! its next session in `frame_warp.json` ([`super::frame_warp_prior`]). Nothing runs until a
//! client asks.
//!
//! Frame Warp 2 adds no GPU pass: its camera confidence, scene cuts and HUD steadiness come
//! from the thumbnails and HUD masks these passes already read back, measured on the CPU
//! (`butterpollo_media_policy::frame_warp::confidence`), so there is no
//! `compute_frame_warp_v2.rs` and no second pass over the capture. Whether the host's pointer
//! shows comes with each capture ([`GpuImage::pointer`], Desktop Duplication and cursor-separated
//! `idd-push` on `rubylight-vdisplay`).

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use butterpollo_config::config::Config;
use butterpollo_media_policy::frame_warp::{Mask, Measurer, Model, Thumbnail};
use butterpollo_win_graphics::capture::GpuImage;
use butterpollo_win_graphics::compute::frame_warp::{
    FrameWarpGpu, Hud, MaskReadout, Pass, ThumbnailReadout, hud_grid,
};

use anyhow::Result;
use butterpollo_session::session::Warnings;

use super::frame_warp_prior::Store;
use crate::state::{Launch, Session, Shared};

/// How often the HUD mask is read back while the camera turns.
const MASK_EVERY: Duration = Duration::from_millis(250);
/// Readbacks waiting for the worker; past it they are dropped (a thumbnail costs its sample).
const QUEUE: usize = 8;
/// The warning's code while the picture analysis had to join the colour conversion again.
const NOT_BESIDE: &str = "frame_warp_separate_analysis";

/// The video thread's part: the stream's size, the GPU passes and their readbacks.
#[derive(Default)]
pub(crate) struct VideoFrameWarp {
    analysis: Analysis<FrameWarpGpu>,
    /// Identity (`Device::key`) of the graphics device the passes last failed on; tried again only on another.
    failed_on: Option<usize>,
    worker: Option<Worker>,
    /// The worker could not start: no Frame Warp for the rest of this video thread.
    stopped: bool,
    /// The stream's picture and the capture's size in it, as last given to the host.
    picture: Option<((u32, u32), (u32, u32))>,
    mask_due: Option<Instant>,
    /// Logged once when `FrameWarpGpu::can_read` rejects a capture surface so silent non-engagement
    /// is visible in host logs.
    unreadable_logged: bool,
}

/// What [`Analysis`] needs of the GPU passes, so its decisions run without a graphics card.
trait Passes: Sized {
    type Image;
    /// On a queue of their own; `None` while earlier ones still run.
    fn apart(image: &Self::Image) -> Result<Option<Self>>;
    fn shared(image: &Self::Image) -> Result<Self>;
    fn poll(&mut self) -> Result<Readouts>;
    fn submit(&mut self, image: &Self::Image, pass: &Pass, at: u64) -> Result<Option<bool>>;
    /// On a queue of their own while the shared one can take over.
    fn runs_beside(&self) -> bool;
    fn leave(self) -> Result<()>;
}
type Readouts = (Vec<ThumbnailReadout>, Option<MaskReadout>);

impl Passes for FrameWarpGpu {
    type Image = GpuImage;
    fn apart(image: &GpuImage) -> Result<Option<Self>> {
        Self::for_image_beside(image)
    }
    fn shared(image: &GpuImage) -> Result<Self> {
        Self::for_image(image)
    }
    fn poll(&mut self) -> Result<Readouts> {
        Self::poll(self)
    }
    fn submit(&mut self, image: &GpuImage, pass: &Pass, at: u64) -> Result<Option<bool>> {
        Self::submit(self, image, pass, at)
    }
    fn runs_beside(&self) -> bool {
        Self::runs_beside(self)
    }
    fn leave(self) -> Result<()> {
        Self::leave(self)
    }
}

/// The GPU passes, and whether they run apart from colour conversion
/// (`frame_warp_separate_analysis`). Once that failed they share its queue for the rest of this
/// video thread, and the stream shows why.
struct Analysis<P> {
    passes: Option<P>,
    /// Why the passes may no longer run apart.
    failed: Option<String>,
    warned: bool,
}

impl<P> Default for Analysis<P> {
    fn default() -> Self {
        Self {
            passes: None,
            failed: None,
            warned: false,
        }
    }
}

impl<P: Passes> Analysis<P> {
    /// Makes the passes if there are none. `false` while earlier ones still run apart.
    fn make(&mut self, warnings: &Warnings, config: &Config, image: &P::Image) -> Result<bool> {
        if self.passes.is_some() {
            return Ok(true);
        }
        if !config.frame_warp_separate_analysis() || self.failed.is_some() {
            self.passes = Some(P::shared(image)?);
            return Ok(true);
        }
        match P::apart(image) {
            Ok(passes) => self.passes = passes,
            Err(error) => {
                // A card that makes neither has another problem, which the caller reports.
                self.passes = Some(P::shared(image)?);
                self.give_up(&error);
                self.warn(warnings, true);
            }
        }
        Ok(self.passes.is_some())
    }

    /// The finished readbacks. An error is one the shared queue cannot help with.
    fn poll(&mut self, warnings: &Warnings) -> Result<Readouts> {
        let polled = self.passes.as_mut().map(P::poll);
        self.or_share(warnings, polled.unwrap_or_else(|| Ok(Readouts::default())))
    }

    /// Whether a mask copy started; errors as [`Self::poll`]'s.
    fn submit(
        &mut self,
        warnings: &Warnings,
        image: &P::Image,
        pass: &Pass,
        at: u64,
    ) -> Result<bool> {
        let submitted = self
            .passes
            .as_mut()
            .map_or(Ok(None), |passes| passes.submit(image, pass, at));
        Ok(self.or_share(warnings, submitted)?.unwrap_or(false))
    }

    /// After an error of passes that ran apart, the next capture makes them on the shared queue.
    fn or_share<T: Default>(&mut self, warnings: &Warnings, result: Result<T>) -> Result<T> {
        match result {
            Err(error) if self.passes.as_ref().is_some_and(P::runs_beside) => {
                self.give_up(&error);
                self.leave();
                self.warn(warnings, true);
                Ok(T::default())
            }
            result => result,
        }
    }

    /// Drops the passes. A queue of their own that had failed unnoticed is not tried again.
    fn leave(&mut self) {
        if let Some(Err(error)) = self.passes.take().map(P::leave) {
            self.give_up(&error);
        }
    }

    fn give_up(&mut self, error: &anyhow::Error) {
        self.failed.get_or_insert_with(|| {
            format!("Frame Warp could not analyse the picture apart from colour conversion ({error:#}), so both share the graphics card's time again for the rest of this stream. The stream and Frame Warp go on. If this comes back, set {NOT_BESIDE} = false in the configuration file or update the graphics driver.")
        });
    }

    /// Shows why the passes share the queue, while they are used and were asked not to.
    fn warn(&mut self, warnings: &Warnings, used: bool) {
        match &self.failed {
            Some(_) if used && self.warned => {}
            Some(message) if used => {
                warnings.set(NOT_BESIDE, message);
                self.warned = true;
            }
            _ => {
                warnings.clear(NOT_BESIDE);
                self.warned = false;
            }
        }
    }
}

impl VideoFrameWarp {
    /// After a capture's frame went out: notes the stream's size, hands finished readbacks to
    /// the worker and, for a new capture, submits the passes over it. While no client asked,
    /// only the size is compared.
    pub(crate) fn frame(
        &mut self,
        h: &Shared,
        s: &Arc<Session>,
        config: &Config,
        image: &GpuImage,
        fresh: bool,
        picture: (u32, u32),
    ) {
        let capture = (image.width, image.height);
        if self.picture != Some((picture, capture)) {
            self.picture = Some((picture, capture));
            // A capture of another shape is letterboxed into the stream, as the converter does.
            let (x, y, w, h) =
                butterpollo_media_policy::display_policy::letterbox(capture, picture);
            s.frame_warp.set_picture(
                (edge(picture.0), edge(picture.1)),
                (edge(x), edge(y), edge(w), edge(h)),
            );
        }
        let measures = s.frame_warp.measures() && !self.stopped;
        let warnings = &s.launch.warnings;
        self.analysis
            .warn(warnings, measures && config.frame_warp_separate_analysis());
        if !measures {
            // Turned off: the passes' buffers go; the worker stays to save at the end.
            self.analysis.leave();
            return;
        }
        if self.worker.is_none() {
            match Worker::spawn(h, s) {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    tracing::warn!(
                        client = %s.launch.client.name,
                        %error,
                        "frame warp could not start its worker"
                    );
                    self.stopped = true;
                    return;
                }
            }
        }
        match self.analysis.poll(warnings) {
            Ok((thumbnails, mask)) => {
                if let Some(worker) = &self.worker {
                    for thumbnail in thumbnails {
                        worker.send(Work::Thumbnail(Thumbnail {
                            width: thumbnail.width,
                            height: thumbnail.height,
                            luma: thumbnail.luma,
                            at_us: thumbnail.at,
                        }));
                    }
                    if let Some(mask) = mask {
                        worker.send(Work::Hud(Mask {
                            generation: 0,
                            width: edge(mask.width),
                            height: edge(mask.height),
                            words: mask.words,
                        }));
                    }
                }
            }
            Err(error) => {
                self.fail(s, image, &error);
                return;
            }
        }
        if !fresh {
            return;
        }
        // A pointer appearing or moving on screen is a menu or a pause, not the camera turning;
        // position lets Frame Warp distinguish a pinned/parked cursor during camera orbit from an
        // actively moving menu cursor.
        s.frame_warp
            .on_cursor_pos(image.pointer().map(|p| p.position), image.captured);
        // Cursor-only updates over a static desktop reuse the unchanged desktop texture: update
        // cursor gating above without re-running GPU thumbnail or HUD passes over identical pixels.
        if !image.desktop_updated {
            return;
        }
        if self
            .analysis
            .passes
            .as_ref()
            .is_some_and(|passes| !passes.accepts(image))
        {
            self.analysis.leave();
        }
        if self.analysis.passes.is_none() {
            if self.failed_on == Some(image.gpu.key()) {
                return;
            }
            match self.analysis.make(warnings, config, image) {
                Ok(true) => self.failed_on = None,
                Ok(false) => return,
                Err(error) => {
                    self.fail(s, image, &error);
                    return;
                }
            }
        }
        let Some(passes) = self.analysis.passes.as_ref() else {
            return;
        };
        let params = s.frame_warp.params();
        let now = Instant::now();
        let grid = params.hud_every_us.and_then(|every_us| {
            Some((
                hud_grid(params.mask_width, (image.width, image.height))?,
                every_us,
            ))
        });
        let pass = Pass {
            thumbnail: (
                u32::try_from(params.thumbnail.0).unwrap_or(u32::MAX),
                u32::try_from(params.thumbnail.1).unwrap_or(u32::MAX),
            ),
            hud: grid.map(|(grid, every_us)| Hud {
                grid,
                read: self.mask_due.is_none_or(|due| now >= due),
                every_us,
            }),
        };
        if !passes.can_read(image) {
            if !self.unreadable_logged {
                self.unreadable_logged = true;
                tracing::warn!(
                    client = %s.launch.client.name,
                    width = image.width,
                    height = image.height,
                    "frame warp skipped capture surface: texture is not shareable with the compute queue"
                );
            }
            return;
        }
        self.unreadable_logged = false;
        let at = s.frame_warp.us(image.captured);
        match self.analysis.submit(warnings, image, &pass, at) {
            Ok(true) => self.mask_due = Some(now + MASK_EVERY),
            Ok(false) => {}
            Err(error) => self.fail(s, image, &error),
        }
    }

    /// Releases GPU passes on capture generation reset so no dead
    /// `ID3D11Device` or capture texture survives `release_generation`,
    /// while preserving the off-thread learning worker. `failed_on` goes too: it is the address
    /// of a device this release lets go, and the next one can be made at the same address.
    pub(crate) fn reset(&mut self) {
        self.analysis.leave();
        self.failed_on = None;
        self.mask_due = None;
    }

    /// The passes stop on this graphics device, loudly; the stream goes on without them.
    fn fail(&mut self, s: &Session, image: &GpuImage, error: &anyhow::Error) {
        tracing::warn!(
            client = %s.launch.client.name,
            error = %format!("{error:#}"),
            "frame warp stopped measuring the picture on this graphics device"
        );
        self.analysis.passes = None;
        self.failed_on = Some(image.gpu.key());
    }
}

fn edge(value: u32) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

enum Work {
    Thumbnail(Thumbnail),
    Hud(Mask),
}

/// Measures and fits off the frame path, one thread per stream that uses Frame Warp.
struct Worker {
    sender: Option<SyncSender<Work>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    fn spawn(h: &Shared, s: &Arc<Session>) -> std::io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(QUEUE);
        let store = Store::new(&h.directory, game_key(h, &s.launch));
        let s = s.clone();
        let thread = std::thread::Builder::new()
            .name("frame-warp".into())
            .spawn(move || work(&s, &store, &receiver))?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
        })
    }

    fn send(&self, work: Work) {
        if let Some(sender) = &self.sender {
            let _ = sender.try_send(work);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing the channel ends the worker, which saves what it learned.
        self.sender = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(s: &Session, store: &Store, receiver: &Receiver<Work>) {
    if s.frame_warp.claim_prior()
        && let Some(prior) = store.load()
    {
        s.frame_warp.with(|host| host.set_prior_v2(prior));
        tracing::info!(
            client = %s.launch.client.name,
            "frame warp starts from what it learned for this game before"
        );
    }
    // The previous thumbnail and the HUD's pixels: measured against here, outside the host's
    // lock, which the control thread takes for the input and the tags.
    let mut measurer = Measurer::default();
    let mut locked = false;
    let mut saved = false;
    let mut generation = None;
    while let Ok(item) = receiver.recv() {
        let now_us = s.frame_warp.now_us();
        let learned = match item {
            Work::Thumbnail(thumbnail) => {
                s.frame_warp.on_thumbnail(&mut measurer, thumbnail, now_us)
            }
            Work::Hud(mask) => s.frame_warp.on_hud(&mut measurer, mask, now_us),
        };
        if let Some(sent) = learned.model
            && generation.replace(sent.generation) != Some(sent.generation)
        {
            tracing::debug!(
                client = %s.launch.client.name,
                generation = sent.generation,
                mouse_gain = ?sent.mouse_gain,
                stick_gain = ?sent.stick_gain,
                lag_ms = sent.lag_us as f32 / 1000.0,
                fit = sent.confidence,
                field_of_view = field_of_view(&sent),
                "frame warp model sent"
            );
        }
        let (model, prior) = (learned.model.filter(Model::locked), learned.prior);
        // A player who aims only by the gyro locks the stream too.
        let now_locked = model.is_some() || learned.gyro_locked;
        if now_locked == locked {
            continue;
        }
        locked = now_locked;
        if model.is_none() && locked {
            tracing::info!(
                client = %s.launch.client.name,
                "frame warp locked by the gyro alone"
            );
        } else {
            log_model(s, model);
        }
        if locked
            && !saved
            && let Some(prior) = prior
        {
            store.save(prior, true);
            saved = true;
        }
    }
    if let Some(prior) = s.frame_warp.with(|host| host.prior_v2()) {
        store.save(prior, locked);
    }
}

fn log_model(s: &Session, model: Option<Model>) {
    match model {
        Some(model) => tracing::info!(
            client = %s.launch.client.name,
            mouse = model.mouse_locked,
            stick = model.stick_locked,
            mouse_gain = ?model.mouse_gain,
            stick_gain = ?model.stick_gain,
            lag_ms = model.lag_us as f32 / 1000.0,
            fit = model.confidence,
            field_of_view = field_of_view(&model),
            "frame warp model locked"
        ),
        None => tracing::info!(client = %s.launch.client.name, "frame warp model unlocked"),
    }
}

/// The horizontal field of view of the model's lens in degrees, for the log; 0 for a picture
/// that moves alike everywhere.
fn field_of_view(model: &Model) -> f32 {
    model.lens().map_or(0.0, |focal| {
        2.0 * (f32::from(model.picture_width) * 0.5 / focal)
            .atan()
            .to_degrees()
    })
}

/// The game a launch streams, as `frame_warp.json` names it: its uuid, else its name.
fn game_key(h: &Shared, launch: &Launch) -> Option<String> {
    let app = crate::stream::launch_app(h, launch)?;
    match app
        .extra
        .get("uuid")
        .and_then(serde_json::Value::as_str)
        .filter(|uuid| !uuid.is_empty())
    {
        Some(uuid) => Some(format!("uuid:{uuid}")),
        None => (!app.name.is_empty()).then(|| format!("name:{}", app.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    const PASS: Pass = Pass {
        thumbnail: (32, 32),
        hud: None,
    };

    /// A graphics card that does what a test says, and what it was asked for.
    #[derive(Default)]
    struct Card {
        no_second_queue: Cell<bool>,
        no_shared_passes: Cell<bool>,
        earlier_unfinished: Cell<bool>,
        /// The passes' own queue broke.
        broken: Cell<bool>,
        /// The card is lost or the conversions' queue broke too.
        lost: Cell<bool>,
        made: RefCell<Vec<&'static str>>,
        left: Cell<usize>,
    }
    struct Fake {
        card: Rc<Card>,
        apart: bool,
    }
    impl Fake {
        fn ask(&self) -> Result<()> {
            let broken = self.card.lost.get() || self.apart && self.card.broken.get();
            anyhow::ensure!(!broken, "the queue broke");
            Ok(())
        }
    }
    impl Passes for Fake {
        type Image = Rc<Card>;
        fn apart(card: &Rc<Card>) -> Result<Option<Self>> {
            anyhow::ensure!(!card.no_second_queue.get(), "no second queue");
            if card.earlier_unfinished.get() {
                return Ok(None);
            }
            card.made.borrow_mut().push("apart");
            Ok(Some(Self {
                card: card.clone(),
                apart: true,
            }))
        }
        fn shared(card: &Rc<Card>) -> Result<Self> {
            anyhow::ensure!(!card.no_shared_passes.get(), "no passes at all");
            card.made.borrow_mut().push("shared");
            Ok(Self {
                card: card.clone(),
                apart: false,
            })
        }
        fn poll(&mut self) -> Result<Readouts> {
            self.ask()?;
            Ok(Readouts::default())
        }
        fn submit(&mut self, _: &Rc<Card>, _: &Pass, _: u64) -> Result<Option<bool>> {
            self.ask()?;
            Ok(Some(true))
        }
        fn runs_beside(&self) -> bool {
            self.apart && !self.card.lost.get()
        }
        fn leave(self) -> Result<()> {
            self.card.left.set(self.card.left.get() + 1);
            if self.runs_beside() {
                self.ask()?;
            }
            Ok(())
        }
    }

    /// One stream's analysis on a [`Card`].
    struct Rig {
        card: Rc<Card>,
        analysis: Analysis<Fake>,
        warnings: Warnings,
        config: Config,
    }
    impl Rig {
        fn new(config: &str) -> Self {
            Self {
                card: Rc::default(),
                analysis: Analysis::default(),
                warnings: Warnings::default(),
                config: Config::parse(config).unwrap(),
            }
        }
        fn asked() -> Self {
            Self::new("frame_warp_separate_analysis = true\n")
        }
        fn make(&mut self) -> Result<bool> {
            self.analysis.make(&self.warnings, &self.config, &self.card)
        }
        fn poll(&mut self) -> Result<()> {
            self.analysis.poll(&self.warnings).map(drop)
        }
        fn submit(&mut self) -> Result<bool> {
            self.analysis.submit(&self.warnings, &self.card, &PASS, 1)
        }
        fn made(&self) -> Vec<&'static str> {
            self.card.made.borrow().clone()
        }
        /// The one warning a stream may show here.
        fn warned(&self) -> Option<String> {
            let shown = self.warnings.snapshot();
            assert!(shown.len() <= 1);
            assert!(shown.iter().all(|warning| warning.code == NOT_BESIDE));
            shown.first().map(|warning| warning.message.clone())
        }
    }

    #[test]
    fn analysis_defaults_to_a_separate_queue_unless_disabled() {
        {
            let mut rig = Rig::new("frame_warp_separate_analysis = false\n");
            assert!(rig.make().unwrap() && rig.submit().unwrap());
            rig.poll().unwrap();
            assert_eq!(rig.made(), ["shared"]);
            assert_eq!(rig.warned(), None);
        }
        for mut rig in [Rig::new(""), Rig::asked()] {
            assert!(rig.make().unwrap() && rig.make().unwrap() && rig.submit().unwrap());
            assert_eq!(rig.made(), ["apart"]);
            assert_eq!(rig.warned(), None);
        }
    }

    #[test]
    fn a_card_without_a_second_queue_shares_with_a_warning() {
        let mut rig = Rig::new("");
        rig.card.no_second_queue.set(true);
        assert!(rig.make().unwrap() && rig.submit().unwrap());
        assert_eq!(rig.made(), ["shared"]);
        let warning = rig.warned().unwrap();
        assert!(warning.contains("no second queue"));
        assert!(warning.contains("frame_warp_separate_analysis = false"));
        // One that makes neither has another problem.
        let mut rig = Rig::asked();
        rig.card.no_second_queue.set(true);
        rig.card.no_shared_passes.set(true);
        assert!(rig.make().is_err());
        assert_eq!(rig.warned(), None);
    }

    #[test]
    fn a_queue_that_fails_in_a_stream_is_left_for_the_shared_one_for_good() {
        for poll in [true, false] {
            let mut rig = Rig::asked();
            rig.make().unwrap();
            rig.card.broken.set(true);
            if poll {
                rig.poll().unwrap();
            } else {
                assert!(!rig.submit().unwrap());
            }
            assert!(rig.analysis.passes.is_none());
            assert_eq!(rig.card.left.get(), 1);
            assert!(rig.warned().unwrap().contains("the queue broke"));
            // It works again, but is not trusted again, after a reopened capture neither.
            rig.card.broken.set(false);
            for _ in 0..2 {
                assert!(rig.make().unwrap() && rig.submit().unwrap());
                rig.analysis.leave();
            }
            assert_eq!(rig.made(), ["apart", "shared", "shared"]);
            // Whatever fails next is no longer the second queue's.
            rig.make().unwrap();
            rig.card.lost.set(true);
            assert!(rig.poll().is_err() && rig.submit().is_err());
        }
    }

    #[test]
    fn a_failure_found_only_when_the_passes_are_dropped_counts() {
        let mut rig = Rig::asked();
        rig.make().unwrap();
        rig.card.broken.set(true);
        rig.analysis.leave();
        rig.card.broken.set(false);
        rig.analysis.warn(&rig.warnings, true);
        assert!(rig.warned().unwrap().contains("the queue broke"));
        rig.make().unwrap();
        assert_eq!(rig.made(), ["apart", "shared"]);
    }

    #[test]
    fn passes_still_running_after_a_reset_are_waited_for_without_a_warning() {
        let mut rig = Rig::asked();
        rig.make().unwrap();
        rig.analysis.leave();
        rig.card.earlier_unfinished.set(true);
        assert!(!rig.make().unwrap());
        assert!(!rig.submit().unwrap());
        rig.card.earlier_unfinished.set(false);
        assert!(rig.make().unwrap());
        assert_eq!(rig.made(), ["apart", "apart"]);
        assert_eq!(rig.warned(), None);
    }

    #[test]
    fn a_lost_card_or_a_broken_conversion_queue_is_not_blamed_on_the_analysis() {
        let mut rig = Rig::asked();
        rig.make().unwrap();
        rig.card.lost.set(true);
        assert!(rig.poll().is_err() && rig.submit().is_err());
        rig.analysis.leave();
        rig.card.lost.set(false);
        rig.make().unwrap();
        assert_eq!(rig.made(), ["apart", "apart"]);
        assert_eq!(rig.warned(), None);
    }

    #[test]
    fn the_warning_goes_while_the_analysis_is_not_used_or_not_asked_for() {
        let mut rig = Rig::asked();
        rig.card.no_second_queue.set(true);
        rig.make().unwrap();
        for _ in 0..2 {
            assert!(rig.warned().is_some());
            rig.analysis.warn(&rig.warnings, false);
            assert_eq!(rig.warned(), None);
            rig.analysis.warn(&rig.warnings, true);
        }
    }

    #[test]
    fn reset_clears_gpu_state_and_mask_timer_while_keeping_session_flags() {
        let mut warp = VideoFrameWarp {
            failed_on: Some(0x1234),
            mask_due: Some(Instant::now()),
            picture: Some(((1920, 1080), (1920, 1080))),
            stopped: true,
            ..VideoFrameWarp::default()
        };
        warp.reset();
        assert!(warp.analysis.passes.is_none());
        // After a GPU reset the new device may sit at the lost one's address.
        assert_eq!(warp.failed_on, None);
        assert!(warp.mask_due.is_none());
        assert!(warp.stopped);
        assert_eq!(warp.picture, Some(((1920, 1080), (1920, 1080))));
    }
}
