//! A foldable's screen changes (0x555E) through the real HTTP, RTSP, ENet and control workers:
//! offered only to a stream that named both screens and got a display that lists them, and
//! nothing new for anyone else. The fixture's display follows with the real worker, and a
//! number stands in for Windows.
use super::*;
use butterpollo_media_policy::reconfigure::{RECONFIGURE_MESSAGE_TYPE, Request as Reconfigure};
use butterpollo_media_policy::screen_change::{
    LAUNCH_PARAMETER, OTHER_PARAMETER, Outcome, Panel, Reason, Request, SCREEN_CHANGE_MESSAGE_TYPE,
    SERVERINFO_FIELD, Size,
};
use butterpollo_stream::stream::reconnect_harness::Foldable;

/// The harness launches at 640x480.
const COVER: Size = (640, 480);
const INNER: Size = (800, 480);
const OWN_DISPLAY: &str = "virtual_display_mode=per_client\n";
const ASKS: [(&str, &str); 2] = [(LAUNCH_PARAMETER, "1"), (OTHER_PARAMETER, "800x480")];

/// A foldable's side of a stream.
struct Device<'a> {
    client: &'a Client,
    launch: &'a Launch,
    sent: u32,
}

impl Device<'_> {
    fn send(&mut self, request: Request) {
        self.client.send_encrypted(
            &self.launch.key,
            self.sent,
            SCREEN_CHANGE_MESSAGE_TYPE,
            &request.encode(),
        );
        self.sent += 1;
    }

    /// As Nightjar does it: the picture takes the screen's size first, then the PC is asked.
    fn shows(&mut self, sequence: u32, panel: Panel) {
        let (width, height) = [COVER, INNER][panel as usize];
        let (width, height) = (width as u16, height as u16);
        let picture = Reconfigure {
            width,
            height,
            fps_millihz: 60_000,
        };
        self.client
            .send_control(RECONFIGURE_MESSAGE_TYPE, &picture.encode());
        self.send(Request::Select {
            sequence,
            panel,
            width,
            height,
        });
    }

    fn results(&self) -> Vec<Outcome> {
        let heard = self.client.screen_results.lock().unwrap();
        heard
            .iter()
            .map(|(_, payload)| Outcome::decode(payload).expect("a valid result"))
            .collect()
    }

    /// The result of `sequence`; every request gets one.
    async fn result(&self, sequence: u32) -> Outcome {
        let of = |result: &Outcome| result.sequence == sequence;
        until("the screen change result", WAIT, || {
            self.results().iter().any(of)
        })
        .await;
        let mut results = self.results();
        results.retain(of);
        assert_eq!(results.len(), 1, "{results:?}");
        results[0]
    }
}

async fn with_foldable(config: &str) -> Result<(Harness, Arc<Foldable>)> {
    let h = Harness::configured(10_000, 1, config).await?;
    let display = Foldable::new([COVER, INNER]);
    *h.fixture.foldable.lock().unwrap() = Some(display.clone());
    h.h.vdisplay_second_size.store(true, Ordering::Release);
    Ok((h, display))
}

/// Stock Moonlight and a Nightjar from before this: with a driver and a display that could do
/// it, DESCRIBE is the same byte for byte, a stray request gets no answer, and a new picture
/// size leaves the display alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_did_not_ask_sees_and_changes_nothing() -> Result<()> {
    let (h, display) = with_foldable(OWN_DISPLAY).await?;
    let launch = h.launch(0, false).await?;
    let able = h.rtsp(&launch, 10, "DESCRIBE", "").await?;
    h.h.vdisplay_second_size.store(false, Ordering::Release);
    let unable = h.rtsp(&launch, 11, "DESCRIBE", "").await?;
    h.h.vdisplay_second_size.store(true, Ordering::Release);
    let body = |text: &str| text.split_once("\r\n\r\n").unwrap().1.to_owned();
    assert_eq!(body(&able), body(&unable));
    assert!(!able.contains("0x555e"), "{able}");

    let (session, client) = h.play(&launch).await?;
    let mut device = Device {
        client: &client,
        launch: &launch,
        sent: 0,
    };
    device.shows(1, Panel::B);
    until("the picture's new size", WAIT, || {
        session.reconfigure.lock().unwrap().requested().width == INNER.0
    })
    .await;
    client.quiet_heartbeat().await;
    client.quiet_heartbeat().await;
    assert!(device.results().is_empty());
    let kinds = client.kinds.lock().unwrap().clone();
    assert!(!kinds.contains(&SCREEN_CHANGE_MESSAGE_TYPE), "{kinds:x?}");
    assert_eq!(display.sets.load(Ordering::Acquire), 0);
    assert!(!session.stopping());
    h.end(&session, client).await?;
    h.finish().await
}

/// Serverinfo says that the driver can, DESCRIBE that this stream may.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_is_offered_where_the_whole_path_is_there() -> Result<()> {
    let (h, _display) = with_foldable(OWN_DISPLAY).await?;
    let config = h.h.config.read().unwrap().clone();
    let listed = || {
        butterpollo_stream::extensions::offered(&h.h, &config)
            .serverinfo_fields()
            .iter()
            .any(|(field, value)| *field == SERVERINFO_FIELD && value == "1")
    };
    assert!(listed());
    let launch = h.launch_with(0, false, None, &ASKS).await?;
    let describe = h.rtsp(&launch, 10, "DESCRIBE", "").await?;
    assert!(
        describe.contains(
            "a=x-rl-control:0x5539,0x553b,0x553d,0x553e,0x5543,0x5544,0x5545,0x5546,0x5549,0x554a,0x555e\r\n"
        ),
        "{describe}"
    );
    // The same launch on a display that lists one size: an older driver, or no display of
    // its own.
    *h.fixture.foldable.lock().unwrap() = None;
    h.h.vdisplay_second_size.store(false, Ordering::Release);
    let describe = h.rtsp(&launch, 11, "DESCRIBE", "").await?;
    assert!(!describe.contains("0x555e"), "{describe}");
    assert!(!listed());
    // The stream goes on without it, and its requests are not answered.
    let (session, client) = h.play(&launch).await?;
    let mut device = Device {
        client: &client,
        launch: &launch,
        sent: 0,
    };
    device.shows(1, Panel::B);
    client.quiet_heartbeat().await;
    assert!(device.results().is_empty() && !session.stopping());
    h.end(&session, client).await?;
    h.finish().await
}

/// A broken pair and a fixed resolution launch and stream as ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_launch_that_cannot_take_part_is_an_ordinary_one() -> Result<()> {
    let fixed = "dd_resolution_option=manual\ndd_manual_resolution=1280x720\n";
    let broken = [(LAUNCH_PARAMETER, "1"), (OTHER_PARAMETER, "800 by 480")];
    for (config, asks) in [
        (OWN_DISPLAY.to_owned() + fixed, ASKS),
        (OWN_DISPLAY.into(), broken),
    ] {
        let (h, display) = with_foldable(&config).await?;
        let launch = h.launch_with(0, false, None, &asks).await?;
        let describe = h.rtsp(&launch, 10, "DESCRIBE", "").await?;
        assert!(!describe.contains("0x555e"), "{asks:?}: {describe}");
        let (session, client) = h.play(&launch).await?;
        assert_eq!(display.sets.load(Ordering::Acquire), 0);
        h.end(&session, client).await?;
        h.finish().await?;
    }
    Ok(())
}

/// Open, close, open while Windows refuses, and leave: one size change each, one result each.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_display_follows_the_screens_and_stays_when_windows_refuses() -> Result<()> {
    let (h, display) = with_foldable(OWN_DISPLAY).await?;
    let launch = h.launch_with(0, false, None, &ASKS).await?;
    let (session, client) = h.play(&launch).await?;
    let mut device = Device {
        client: &client,
        launch: &launch,
        sent: 0,
    };
    device.shows(1, Panel::B);
    let opened = device.result(1).await;
    assert_eq!(opened.reason, Reason::Applied);
    assert_eq!(opened.display, Some((Panel::B, 800, 480)));
    assert_eq!(*display.size.lock().unwrap(), INNER);

    // The same request again gets the same answer and moves nothing.
    device.shows(2, Panel::B);
    assert_eq!(device.result(2).await.reason, Reason::Applied);
    assert_eq!(display.sets.load(Ordering::Acquire), 1);

    device.shows(3, Panel::A);
    let closed = device.result(3).await;
    assert_eq!(closed.display, Some((Panel::A, 640, 480)));
    assert_eq!(*display.size.lock().unwrap(), COVER);
    assert_eq!(display.sets.load(Ordering::Acquire), 2);

    display.refuses.store(true, Ordering::Release);
    device.shows(4, Panel::B);
    let refused = device.result(4).await;
    assert_eq!(refused.reason, Reason::WindowsRefused);
    assert_eq!(refused.display, Some((Panel::A, 640, 480)));
    assert_eq!(display.sets.load(Ordering::Acquire), 2);
    assert!(!session.stopping());

    device.send(Request::Cancel { sequence: 5 });
    assert_eq!(device.result(5).await.reason, Reason::Cancelled);
    h.end(&session, client).await?;
    h.finish().await
}
