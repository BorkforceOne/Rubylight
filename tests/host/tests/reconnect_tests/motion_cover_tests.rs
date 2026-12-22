//! Motion cover (0x5559) through the real HTTP, RTSP, ENet and session workers: a launch that
//! does not ask never sees the id and its request goes unanswered; one that asks gets the
//! picture's moves with every frame, without Frame Warp, until it says stop. The fixture sends
//! no captures, so the test plays the video thread's worker with two thumbnails.
use super::*;
use butterpollo_media_policy::frame_warp::{Measurer, Thumbnail};
use rubylight_protocol::motion_cover::{
    LAUNCH_PARAMETER, MOTION_COVER_MESSAGE_TYPE, Moves, Request, Step,
};

/// The moves `client` heard, by message.
fn moves(client: &Client) -> Vec<Moves> {
    client
        .motion_cover
        .lock()
        .unwrap()
        .iter()
        .map(|(_, payload)| Moves::decode(payload).expect("valid moves"))
        .collect()
}

/// Two captures of the same picture, at the stream's start and an hour later: whatever is sent
/// between them shows it standing still.
fn measure(session: &Session) {
    let mut measurer = Measurer::default();
    for at_us in [0, 3_600_000_000] {
        let (width, height) = session.frame_warp.params().thumbnail;
        let luma = (0..width * height).map(|i| (i * 37 % 251) as u8).collect();
        let thumbnail = Thumbnail {
            width,
            height,
            luma,
            at_us,
        };
        session.frame_warp.on_thumbnail(&mut measurer, thumbnail, 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moves_reach_only_a_client_that_launched_asking() -> Result<()> {
    let h = Harness::new(10_000, 1).await?;
    let on = Request { enabled: true }.encode();

    // A stock launch, and an older Nightjar's.
    let launch = h.launch(0, false).await?;
    let describe = h.rtsp(&launch, 10, "DESCRIBE", "").await?;
    assert!(!describe.contains("0x5559"), "{describe}");
    let (session, client) = h.play(&launch).await?;
    client.send_control(MOTION_COVER_MESSAGE_TYPE, &on);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!session.frame_warp.measures());
    assert!(moves(&client).is_empty());
    h.end(&session, client).await?;

    let launch = h
        .launch_with(0, false, None, &[(LAUNCH_PARAMETER, "1")])
        .await?;
    let describe = h.rtsp(&launch, 10, "DESCRIBE", "").await?;
    assert!(describe.contains(",0x5559\r\n"), "{describe}");
    let (session, client) = h.play(&launch).await?;
    assert!(!session.frame_warp.measures(), "nothing before it is asked");
    client.send_control(MOTION_COVER_MESSAGE_TYPE, &on);
    until("motion cover on", WAIT, || {
        session.frame_warp.cover_enabled()
    })
    .await;
    assert!(!session.frame_warp.enabled(), "Frame Warp stays off");
    measure(&session);
    until("the picture's moves", WAIT, || moves(&client).len() >= 3).await;
    let heard = moves(&client);
    let last = heard.last().unwrap();
    assert!(
        !last.steps.is_empty() && last.steps.iter().all(|step| *step == Step::Still),
        "{last:?}"
    );
    assert!(client.frame_warp.lock().unwrap().is_empty());

    client.send_control(
        MOTION_COVER_MESSAGE_TYPE,
        &Request { enabled: false }.encode(),
    );
    until("motion cover off", WAIT, || !session.frame_warp.measures()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let count = moves(&client).len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(moves(&client).len(), count);
    h.end(&session, client).await?;
    h.finish().await
}
