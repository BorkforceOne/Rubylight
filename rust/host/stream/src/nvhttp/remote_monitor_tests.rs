//! Exercise the monitor switch through authenticated NVHTTP without touching an encoder.
use super::{remote_owner, router};
use crate::state::test_support::Fixture;
use axum::{
    Extension,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use butterpollo_session::{remote::Owner, session::Role};
use std::sync::atomic::Ordering;
use tower::ServiceExt;
use xmltree::{Element, XMLNode};

async fn get(f: &Fixture, path: &str) -> Element {
    let response = router(f.host.clone(), true)
        .layer(Extension(f.connection(true)))
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    Element::parse(bytes.as_ref()).unwrap()
}

#[tokio::test]
async fn remote_monitor_switch_keeps_only_the_existing_owner_until_disconnect() {
    let f = Fixture::new();
    let client = f.client(u32::MAX);
    let monitor = f.session(client.clone(), Role::RemoteMonitor);
    f.host
        .config
        .write()
        .unwrap()
        .values
        .insert("enable_remote_monitor".into(), "false".into());
    // Resolve ownership from the live session on every request. Stop before hardware setup.
    f.host.codecs.store(0, Ordering::Release);
    let listed = get(&f, "/applist").await;
    let titles: Vec<_> = listed
        .children
        .iter()
        .filter_map(XMLNode::as_element)
        .map(|entry| {
            entry
                .get_child("AppTitle")
                .unwrap()
                .get_text()
                .unwrap()
                .into_owned()
        })
        .collect();
    assert_eq!(titles, ["Resume", "Disconnect Monitor"]);
    let query = "remote_monitor=1&rikey=00000000000000000000000000000000&rikeyid=1";
    let resume = format!("/resume?{query}");
    let result = get(&f, &resume).await;
    assert!(
        result.attributes["status_message"].contains("No video encoder is ready"),
        "{result:?}"
    );
    let launch = format!("/launch?appid=1&{query}");
    let cold = get(&f, &launch).await;
    assert!(
        cold.attributes["status_message"].contains("Remote Monitor is off"),
        "{cold:?}"
    );
    let stopped = get(&f, "/launch?appid=2147483502").await;
    assert_eq!(
        stopped.attributes["status_message"],
        "Remote monitor disconnected"
    );
    assert!(monitor.stopping());
    assert!(remote_owner(&f.host, &client.uuid) == Owner::None);
    for path in [resume, launch] {
        let refusal = get(&f, &path).await;
        assert!(
            refusal.attributes["status_message"].contains("Remote Monitor is off"),
            "{refusal:?}"
        );
    }
}
