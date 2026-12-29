//! A launch that names its monitor (`rlLaunchMonitor`), over the real `/launch`, RTSP and control
//! channel: which monitor its stream is prepared on, and what happens when that one is not there.
use super::*;
use butterpollo_input_policy::input::KEYBOARD_PERMISSION;
use butterpollo_media_policy::launch_monitor::Shown;
use rubylight_native_api::launch_monitor::LAUNCH_OPTION;
use rubylight_protocol::launch_warning::{LAUNCH_MONITOR_NOT_ALLOWED, LAUNCH_MONITOR_UNAVAILABLE};

/// A PC that streams its monitors, with a second one to choose, and a virtual display of the
/// host's own.
async fn two_monitors(clients: usize) -> Result<Harness> {
    two_monitors_with(clients, "").await
}

async fn two_monitors_with(clients: usize, settings: &str) -> Result<Harness> {
    let settings = format!("virtual_display_mode=disabled\n{settings}");
    let h = Harness::configured(10_000, clients, &settings).await?;
    let shown = |id: &str, name: &str| Shown {
        id: id.into(),
        name: name.into(),
        ..Default::default()
    };
    *h.fixture.launch_monitors.lock().unwrap() = vec![
        Shown {
            primary: true,
            ..shown("mon-a", r"\\.\DISPLAY1")
        },
        shown("mon-b", r"\\.\DISPLAY2"),
        Shown {
            own: true,
            ..shown("ours", r"\\.\DISPLAY3")
        },
    ];
    Ok(h)
}

fn set(h: &Harness, key: &str, value: &str) {
    h.h.config
        .write()
        .unwrap()
        .values
        .insert(key.into(), value.into());
}

/// The monitor the last launch was prepared on; `None` is the host's own choice.
fn prepared_on(h: &Harness) -> Option<String> {
    let outputs = h.fixture.launch_outputs.lock().unwrap();
    outputs.last().expect("a launch was prepared").clone()
}

/// Launches with `extra` and drops the pending launch: the answer, and the monitor it was prepared
/// on.
async fn launched(
    h: &Harness,
    client: usize,
    extra: &[(&'static str, &str)],
) -> Result<(String, Option<String>)> {
    let answer = h.launch_response_with(client, false, None, extra).await?;
    assert!(answer.contains("status_code=\"200\""), "{answer}");
    let pending = std::mem::take(&mut h.h.sessions.lock().unwrap().pending);
    assert_eq!(pending.len(), 1);
    drop(pending);
    h.fixture.on_monitors.lock().unwrap().clear();
    h.h.app_display.lock().unwrap().clear();
    Ok((answer, prepared_on(h)))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_is_prepared_on_the_monitor_its_launch_names() -> Result<()> {
    let h = two_monitors(1).await?;
    let before = h.fixture.launch_outputs.lock().unwrap().len();
    let answer = h
        .launch_response_with(0, false, None, &[(LAUNCH_OPTION, "mon-b")])
        .await?;
    assert!(!answer.contains("clientWarning"), "{answer}");
    assert_eq!(prepared_on(&h).as_deref(), Some("mon-b"));
    let launch = pending_of(&h, 0).expect("launch pending");
    let (session, client) = h.play(&launch).await?;
    // It was prepared once, before the first picture, and nothing moved it there later.
    assert_eq!(h.fixture.launch_outputs.lock().unwrap().len(), before + 1);
    assert!(h.fixture.monitor_switches.lock().unwrap().is_empty());
    h.end(&session, client).await?;

    // The choice was that launch's alone.
    let (answer, output) = launched(&h, 0, &[]).await?;
    assert_eq!(output, None);
    assert!(!answer.contains("clientWarning"), "{answer}");
    h.finish().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_monitor_that_is_not_there_leaves_the_choice_to_the_host_and_says_so() -> Result<()> {
    let h = two_monitors(1).await?;
    // Unplugged, never there, one of the host's own displays, and nothing a list would name.
    for gone in ["mon-c", r"\\.\DISPLAY9", "ours", "../../etc"] {
        let (answer, output) = launched(&h, 0, &[(LAUNCH_OPTION, gone)]).await?;
        assert_eq!(output, None, "{gone}");
        assert_eq!(
            xml(&answer, "clientWarning"),
            LAUNCH_MONITOR_UNAVAILABLE,
            "{gone}"
        );
        assert!(!xml(&answer, "clientWarningMessage").is_empty());
    }
    // No choice at all.
    for none in ["", "   ", "mon\u{7}b"] {
        let (answer, output) = launched(&h, 0, &[(LAUNCH_OPTION, none)]).await?;
        assert_eq!(output, None, "{none:?}");
        assert!(!answer.contains("clientWarning"), "{none:?}: {answer}");
    }
    // The stream plays all the same.
    let launch = h
        .launch_with(0, false, None, &[(LAUNCH_OPTION, "mon-c")])
        .await?;
    let (session, client) = h.play(&launch).await?;
    h.end(&session, client).await?;
    h.finish().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_monitor_is_found_by_its_name_too_and_when_it_is_the_only_one() -> Result<()> {
    let h = two_monitors(1).await?;
    let (_, output) = launched(&h, 0, &[(LAUNCH_OPTION, r"\\.\display2")]).await?;
    assert_eq!(output.as_deref(), Some("mon-b"));
    h.fixture.launch_monitors.lock().unwrap().truncate(1);
    let (answer, output) = launched(&h, 0, &[(LAUNCH_OPTION, "mon-a")]).await?;
    assert_eq!(output.as_deref(), Some("mon-a"));
    assert!(!answer.contains("clientWarning"), "{answer}");
    h.finish().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_without_keyboard_permission_does_not_choose_the_monitor() -> Result<()> {
    let h = two_monitors(1).await?;
    h.h.paired.write().unwrap().clients[0].perm = !KEYBOARD_PERMISSION;
    let (answer, output) = launched(&h, 0, &[(LAUNCH_OPTION, "mon-b")]).await?;
    assert_eq!(output, None);
    assert_eq!(xml(&answer, "clientWarning"), LAUNCH_MONITOR_NOT_ALLOWED);
    assert!(xml(&answer, "clientWarningMessage").contains("Keyboard"));
    // Asked for nothing, it is told nothing.
    let (answer, _) = launched(&h, 0, &[]).await?;
    assert!(!answer.contains("clientWarning"), "{answer}");
    h.h.paired.write().unwrap().clients[0].perm = u32::MAX;
    h.finish().await
}

/// A choice never turns a virtual display into a monitor, and never reaches a stream that leaves
/// the PC's desktop to the person at it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_of_something_else_than_a_monitor_ignores_the_choice() -> Result<()> {
    let h = two_monitors(1).await?;
    for (key, value, back) in [
        ("virtual_display_mode", "per_client", "disabled"),
        ("virtual_display_mode", "shared", "disabled"),
        ("output_name", "window:game.exe", ""),
    ] {
        set(&h, key, value);
        let (answer, output) = launched(&h, 0, &[(LAUNCH_OPTION, "mon-b")]).await?;
        assert_eq!(output, None, "{key}={value}");
        assert!(!answer.contains("clientWarning"), "{key}={value}: {answer}");
        set(&h, key, back);
    }
    // The device asks for a display of its own for this launch, or for the PC's.
    let choice = (LAUNCH_OPTION, "mon-b");
    let (_, output) = launched(&h, 0, &[choice, ("virtualDisplay", "1")]).await?;
    assert_eq!(output, None);
    set(&h, "virtual_display_mode", "per_client");
    let (_, output) = launched(&h, 0, &[choice, ("hostDisplay", "physical")]).await?;
    assert_eq!(output.as_deref(), Some("mon-b"));
    set(&h, "virtual_display_mode", "disabled");
    h.finish().await
}

/// The PC's owner comes back to the game on another monitor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_may_name_another_monitor() -> Result<()> {
    let h = two_monitors(1).await?;
    h.h.current_app.lock().unwrap().as_mut().unwrap().owner = "0".into();
    for wanted in ["mon-b", "mon-a"] {
        let launch = h
            .launch_with(0, true, None, &[(LAUNCH_OPTION, wanted)])
            .await?;
        assert_eq!(prepared_on(&h).as_deref(), Some(wanted));
        let (session, client) = h.play(&launch).await?;
        h.end(&session, client).await?;
    }
    h.finish().await
}

/// Presses Ctrl + Alt + Shift + F`number`, which streams that monitor.
fn press_switch(client: &Client, launch: &Launch, seq: &mut u32, number: u16) {
    use super::monitor_switch_tests::key_packet;
    use butterpollo_input_policy::monitor_switch::{
        MODIFIER_ALT, MODIFIER_CTRL, MODIFIER_SHIFT, VK_F1,
    };
    let held = MODIFIER_CTRL | MODIFIER_ALT | MODIFIER_SHIFT;
    for (modifiers, down) in [(held, true), (0, false)] {
        let key = key_packet(VK_F1 + number - 1, modifiers, down);
        client.send_encrypted(&launch.key, *seq, 0x0206, &key);
        *seq += 1;
    }
}

async fn both_show(what: &str, player: &Session, guest: &Session, monitor: &str) {
    until(what, WAIT, || {
        [player, guest]
            .iter()
            .all(|session| *session.output.read().unwrap() == monitor)
    })
    .await;
}

/// `guest` shows `monitor` with every picture of the next while.
async fn stays_on(guest: &Session, client: &Client, monitor: &str) {
    let frames = client.frames.load(Ordering::Acquire);
    until("the guest's stream goes on", WAIT, || {
        assert_eq!(*guest.output.read().unwrap(), monitor);
        client.frames.load(Ordering::Acquire) > frames + 20
    })
    .await;
}

/// Ends the stream of `session` while others go on.
async fn leave(h: &Harness, session: &Session, client: Client) -> Result<()> {
    h.rtsp(&session.launch, 3, "TEARDOWN", "").await?;
    until("the stream is over", WAIT, || {
        let sessions = h.h.sessions.lock().unwrap();
        !sessions.active.contains_key(&session.launch.id) && sessions.teardown.is_empty()
    })
    .await;
    drop(client);
    Ok(())
}

/// The player picks the second monitor, switches to the first one and leaves. Whoever watches stays
/// on the first one, and so does a guest who joins meanwhile. Nobody sees the second one again before
/// the player streams it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn guests_stay_on_the_monitor_the_player_switched_to_when_it_leaves() -> Result<()> {
    const FIRST: &str = r"\\.\DISPLAY1";
    const SECOND: &str = r"\\.\DISPLAY2";
    let settings = "guest_join=allow\noutput_name=mon-a\ndd_configuration_option=verify_only\n";
    let h = two_monitors_with(3, settings).await?;
    *h.fixture.monitor_displays.lock().unwrap() = vec![FIRST.into(), SECOND.into()];
    h.h.current_app.lock().unwrap().as_mut().unwrap().owner = "0".into();
    let pick = [(LAUNCH_OPTION, "mon-b")];
    let launch = h.launch_with(0, false, None, &pick).await?;
    let (player, played) = h.play(&launch).await?;
    let joined = h.launch_with(1, true, None, &[]).await?;
    let (guest, watched) = h.play(&joined).await?;
    both_show("the player's monitor", &player, &guest, SECOND).await;
    press_switch(&played, &launch, &mut 0, 1);
    both_show("the switch to the first one", &player, &guest, FIRST).await;

    leave(&h, &player, played).await?;
    stays_on(&guest, &watched, FIRST).await;
    let joined = h.launch_with(2, true, None, &[]).await?;
    assert_eq!(prepared_on(&h).as_deref(), Some(FIRST));
    let (late, watched_too) = h.play(&joined).await?;
    both_show("a guest who joins meanwhile", &late, &guest, FIRST).await;

    // The player's launch names the second one again: its guests see it with the player's stream.
    let launch = h.launch_with(0, true, None, &pick).await?;
    assert_eq!(prepared_on(&h).as_deref(), Some("mon-b"));
    stays_on(&guest, &watched, FIRST).await;
    let (player, played) = h.play(&launch).await?;
    both_show("where the player is now", &player, &guest, SECOND).await;
    both_show("for the other guest too", &player, &late, SECOND).await;
    leave(&h, &player, played).await?;
    leave(&h, &late, watched_too).await?;
    h.end(&guest, watched).await?;
    h.finish().await
}

/// Two devices, a PC set to its first monitor, and a player who picked the second one. The guest
/// sees what the player sees: from its first picture, after every live switch, and when the player
/// comes back on another monitor. It never sees the one the PC is set to, unless the player does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_guest_sees_the_monitor_the_player_picked_not_the_one_the_pc_is_set_to() -> Result<()> {
    const FIRST: &str = r"\\.\DISPLAY1";
    const SECOND: &str = r"\\.\DISPLAY2";
    for setup in ["disabled", "verify_only"] {
        let settings =
            format!("guest_join=allow\noutput_name=mon-a\ndd_configuration_option={setup}\n");
        let h = two_monitors_with(2, &settings).await?;
        *h.fixture.monitor_displays.lock().unwrap() = vec![FIRST.into(), SECOND.into()];
        h.h.current_app.lock().unwrap().as_mut().unwrap().owner = "0".into();

        let launch = h
            .launch_with(0, false, None, &[(LAUNCH_OPTION, "mon-b")])
            .await?;
        assert_eq!(prepared_on(&h).as_deref(), Some("mon-b"), "{setup}");
        let (player, played) = h.play(&launch).await?;

        let joined = h.launch_with(1, true, None, &[]).await?;
        assert!(joined.guest().is_some(), "{setup}: the second device joins");
        assert_eq!(prepared_on(&h).as_deref(), Some(SECOND), "{setup}");
        let (guest, watched) = h.play(&joined).await?;
        both_show("the player's monitor", &player, &guest, SECOND).await;

        let mut seq = 0;
        press_switch(&played, &launch, &mut seq, 1);
        both_show("the switch to the first one", &player, &guest, FIRST).await;
        press_switch(&played, &launch, &mut seq, 2);
        both_show("the switch back", &player, &guest, SECOND).await;
        // The guest's keys steer nobody's picture.
        press_switch(&watched, &joined, &mut 0, 1);
        let frames = watched.frames.load(Ordering::Acquire);
        until("the guest's stream goes on", WAIT, || {
            watched.frames.load(Ordering::Acquire) > frames + 5
        })
        .await;
        both_show("the player's monitor still", &player, &guest, SECOND).await;

        // The player leaves, and comes back with the PC's own choice.
        leave(&h, &player, played).await?;
        assert_eq!(*guest.output.read().unwrap(), SECOND, "{setup}");
        let launch = h.launch_with(0, true, None, &[]).await?;
        assert_eq!(prepared_on(&h).as_deref(), Some("mon-a"), "{setup}");
        let (player, played) = h.play(&launch).await?;
        both_show("where the player is now", &player, &guest, FIRST).await;
        leave(&h, &player, played).await?;
        h.end(&guest, watched).await?;
        h.finish().await?;
    }
    Ok(())
}
