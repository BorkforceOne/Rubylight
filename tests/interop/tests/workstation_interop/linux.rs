//! Nightjar against the disposable Linux host launched by tests/linux/work.sh.
use super::*;
use nightjar_core::http::{ClientIdentity, PairResult};
use std::{fs, path::Path};

#[tokio::test]
#[ignore = "requires tests/linux/work.sh and its private login"]
async fn desktop() -> Result<()> {
    let work = Path::new("/work/probe");
    let run: Value = serde_json::from_slice(&fs::read(work.join("run-manifest.json"))?)?;
    assert_eq!(run["isolated"], true);
    assert_eq!(run["host_exe"], "/test-host");
    assert_eq!(run["ports"]["http"], 48523);
    let pin = std::env::var("RL_WORK_PIN")?;
    let client = HostClient::new("127.0.0.1", 48523, Arc::new(ClientIdentity::generate()?))?;
    let info = client.server_info_http(true)?;
    assert!(matches!(
        client.pair(&info, &pin)?,
        PairResult::Paired { .. }
    ));
    let mut permission = String::new();
    std::io::stdin().read_line(&mut permission)?;
    assert_eq!(permission, "granted\n");

    let SessionReply::Ticket { ticket, .. } =
        Work::request(&client, 1, SessionAction::Start {}, None)
    else {
        anyhow::bail!("Work refused to start");
    };
    assert_eq!(ticket.scope, "desktop");
    let mut id = 1;
    let mut apps = |operation| {
        id += 1;
        client.workstation_apps(&api::AppsRequest {
            generation: ticket.generation,
            attachment: ticket.attachment_token.clone(),
            request_id: id,
            operation,
        })
    };
    apps(api::AppsOperation::Launch { app_id: 1 })?;
    until("xterm is mapped", Duration::from_secs(5), || {
        apps(api::AppsOperation::List {}).unwrap().apps[0]
            .presentation
            .is_some()
    })
    .await;

    let live = Connection::dial(&ticket, &config(&client, &ticket))?;
    let mut desktop = Windows::<1>::shown_on(live).await;
    let route = desktop.bind_input(0).await;
    // Type "touch x" in xterm. Only the private desktop has this working directory.
    for key in [23, 18, 24, 6, 11, 44, 27, 40] {
        for down in [true, false] {
            let live = &mut desktop.live;
            let event = live.windows.queue_key(key, down).unwrap();
            live.channels
                .dispatch(&mut live.windows, &route, event)
                .unwrap();
        }
    }
    let marker = work.join("config/Work Documents/x");
    until("the command arrived", Duration::from_secs(5), || {
        desktop.event();
        marker.is_file()
    })
    .await;

    // Nobody uses the disposable desktop, so after ten seconds a lock is its own. It ends no
    // visit, and a device that left can come back while the PC is locked.
    let mut goes_on = async |seconds| {
        let end = std::time::Instant::now() + Duration::from_secs(seconds);
        until("time passes", Duration::from_secs(seconds + 5), || {
            desktop.event();
            std::time::Instant::now() > end
        })
        .await
    };
    goes_on(10).await;
    let lock = "call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Session SetLockedHint b true";
    let lock = std::process::Command::new("busctl")
        .args(lock.split(' '))
        .status()?;
    assert!(lock.success());
    goes_on(1).await;
    assert_eq!(client.workstation_status()?.phase, WorkPhase::Active);
    Work::request(&client, id + 1, SessionAction::Disconnect {}, Some(&ticket));
    let SessionReply::Ticket { ticket, .. } =
        Work::request(&client, id + 2, SessionAction::Resume {}, None)
    else {
        anyhow::bail!("the lock keeps the device out of Work");
    };
    let live = Connection::dial(&ticket, &config(&client, &ticket))?;
    let _desktop = Windows::<1>::shown_on(live).await;
    Work::request(
        &client,
        id + 3,
        SessionAction::End { confirm_end: true },
        Some(&ticket),
    );
    until("closed", Duration::from_secs(10), || {
        let status = client.workstation_status().unwrap();
        status.phase == WorkPhase::Ended && !status.ending
    })
    .await;
    let journal = fs::read(work.join("config/workstation-recovery-v2.json"))?;
    assert_eq!(
        serde_json::from_slice::<Value>(&journal)?["pending"],
        json!([])
    );
    Ok(())
}
