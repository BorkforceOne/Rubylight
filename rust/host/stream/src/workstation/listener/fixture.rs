//! Loopback window source for both native and browser Work drivers.
//! Test implementations provide pictures only. The production listeners
//! still own capture, negotiation, delivery, revocation and cleanup.
use super::*;
use butterpollo_session::workstation::{
    game::{audio, sound},
    presentation::{
        Surface,
        feed::{
            InputTarget, Output, StreamFormat, TargetObservation, TargetPin, input, video::Topology,
        },
    },
    provider::ProviderError,
};
struct BoxedWindow(Box<dyn WindowSource<Image = (), Encoded = AccessUnit> + Send>);
impl WindowSource for BoxedWindow {
    type Image = ();
    type Encoded = AccessUnit;
    fn stream_format(&self) -> Result<StreamFormat, ProviderError> {
        self.0.stream_format()
    }
    fn workspace_displays(&mut self) -> Result<Topology, ProviderError> {
        self.0.workspace_displays()
    }
    fn recheck(&mut self) -> Result<(), ProviderError> {
        self.0.recheck()
    }
    fn observe_target(&mut self, target: InputTarget) -> Result<TargetObservation, ProviderError> {
        self.0.observe_target(target)
    }
    fn pin_target(&mut self, target: InputTarget) -> Result<Option<TargetPin>, ProviderError> {
        self.0.pin_target(target)
    }
    fn application_id(&self) -> Option<u64> {
        self.0.application_id()
    }
    fn game_audio(
        &mut self,
        format: audio::Format,
    ) -> Result<Option<audio::Packet>, ProviderError> {
        self.0.game_audio(format)
    }
    fn game_sound_news(&mut self) -> Option<sound::News> {
        self.0.game_sound_news()
    }
    fn open_input(&mut self) -> Result<Option<Box<dyn input::Endpoint>>, ProviderError> {
        self.0.open_input()
    }
    fn capture_lead(&self) -> Duration {
        self.0.capture_lead()
    }
    fn refresh_capture(&mut self) -> Result<(), ProviderError> {
        self.0.refresh_capture()
    }
    fn acquire(&mut self) -> Result<Option<(Instant, ())>, ProviderError> {
        self.0.acquire()
    }
    fn encode(
        &mut self,
        image: (),
        request_key: bool,
        bitrate_kbps: u32,
    ) -> Result<Output<AccessUnit>, ProviderError> {
        self.0.encode(image, request_key, bitrate_kbps)
    }
    fn poll(&mut self) -> Result<Output<AccessUnit>, ProviderError> {
        self.0.poll()
    }
}

fn open<D: ChildDesktop>(
    live: &mut Live<D>,
    services: &Arc<dyn Services>,
    publisher: &Attachment,
    app: Application,
    choices: Option<butterpollo_media_policy::workstation::UserChoices>,
) -> Result<Feed<BoxedWindow>, Cause> {
    let source = window(services, app)?;
    show(source, live, services, publisher, app, choices)
}

/// The test's window. A test can take its time here, as the worker does.
fn window(services: &Arc<dyn Services>, app: Application) -> Result<BoxedWindow, Cause> {
    running(app)?;
    let source = services.test_window(app.id);
    source
        .map(BoxedWindow)
        .ok_or_else(|| "this test has no such window".to_owned())
}

fn show<D: ChildDesktop>(
    source: BoxedWindow,
    live: &mut Live<D>,
    services: &Arc<dyn Services>,
    publisher: &Attachment,
    app: Application,
    choices: Option<butterpollo_media_policy::workstation::UserChoices>,
) -> Result<Feed<BoxedWindow>, Cause> {
    let format = source
        .stream_format()
        .map_err(|error| format!("{error:?}"))?;
    let surface = Surface::open(live, publisher, publisher.presentation)
        .map_err(|error| format!("{error:?}"))?;
    let feed = Feed::paced(surface, source, format);
    approve(feed, services, publisher, app, choices)
}

pub(in crate::workstation) fn start<D: ChildDesktop + Send + 'static>(
    engine: &Engine<D>,
    live: &mut Live<D>,
    owner: &Attachment,
    choices: Option<butterpollo_media_policy::workstation::UserChoices>,
) -> Result<(), rubylight_native_api::error::ErrorCode> {
    // Signalling-only stubs expose no capture target.
    if engine.resources.services.browser_video_app().is_none() {
        return Ok(());
    }
    start_browser_with(engine, live, owner, choices, open)
}

pub(in crate::workstation) fn connect<D: ChildDesktop + Send + 'static>(
    engine: &Engine<D>,
    h: &Shared,
    member: Attachment,
    socket: ServerTransport,
) {
    if member.role == Role::Viewer {
        return join_publisher(engine, member, socket);
    }
    let publisher = member.clone();
    let source = |live: &Mutex<Live<D>>, app| {
        let services = &engine.resources.services;
        let source = window(services, app)?;
        let choices = engine.choices();
        let mut live = live.lock().map_err(|_| "the host is gone".to_owned())?;
        show(source, &mut live, services, &publisher, app, choices)
    };
    let restart = |engine: &Engine<D>, live: &mut Live<D>, owner: &Attachment| {
        start(engine, live, owner, engine.choices())
    };
    let _ = serve(engine, h, member, socket, source, restart);
}
