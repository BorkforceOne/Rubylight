//! Paired launch permission, single-use offer and the contract a page reads.
use super::*;
use rubylight_native_api::auto_rate_check::Offer;

const FIXTURE: &str =
    include_str!("../../../../../client/protocol/native-api/tests/fixtures/auto_rate_check.json");

#[tokio::test]
async fn auto_rate_check_matches_documented_fixture() {
    let s = Setup::with(LAUNCH);
    let path = format!("{PREFIX}/session/auto-rate-check");
    let body = r#"{"wanted_kbps":28284}"#;
    let reply = send(
        &s.f,
        true,
        &s.connection,
        "POST",
        &path,
        Some("application/json"),
        body,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let parsed: Offer = serde_json::from_slice(&reply.body).unwrap();
    assert!(parsed.token().is_some());
    let mut expected: Value = serde_json::from_str(FIXTURE).unwrap();
    expected["ticket"] = Value::String(parsed.ticket);
    expected["port"] =
        s.f.host
            .config
            .read()
            .unwrap()
            .ports()
            .unwrap()
            .video
            .into();
    assert_eq!(reply.json(), expected);
    send(
        &s.f,
        true,
        &s.connection,
        "POST",
        &path,
        Some("application/json"),
        body,
    )
    .await
    .assert_error(503, "temporarily_unavailable");
}

#[tokio::test]
async fn auto_rate_check_enforces_caller_permissions_and_budget() {
    let path = format!("{PREFIX}/session/auto-rate-check");
    let s = Setup::with(VIEW_BIT);
    send(
        &s.f,
        true,
        &s.connection,
        "POST",
        &path,
        Some("application/json"),
        r#"{"wanted_kbps":28284}"#,
    )
    .await
    .assert_error(403, "permission_required");
    let s = Setup::with(LAUNCH);
    for body in [
        r#"{"wanted_kbps":3999}"#,
        r#"{"wanted_kbps":200001}"#,
        r#"{"wanted_kbps":28000,"extra":1}"#,
    ] {
        send(
            &s.f,
            true,
            &s.connection,
            "POST",
            &path,
            Some("application/json"),
            body,
        )
        .await
        .assert_error(400, "invalid_request");
    }
}

#[tokio::test]
async fn disabling_adaptation_withdraws_the_feature_and_rejects_an_old_page() {
    let s = Setup::with(LAUNCH);
    let offered = || async {
        let reply = s.get("/capabilities").await;
        let capabilities: Capabilities = serde_json::from_slice(&reply.body).unwrap();
        capabilities
            .features
            .iter()
            .any(|name| name == "session.auto_rate_check")
    };
    assert!(offered().await);
    s.host()
        .config
        .write()
        .unwrap()
        .values
        .insert("bitrate_adaptation".into(), "off".into());
    assert!(!offered().await);
    send(
        &s.f,
        true,
        &s.connection,
        "POST",
        &format!("{PREFIX}/session/auto-rate-check"),
        Some("application/json"),
        r#"{"wanted_kbps":28284}"#,
    )
    .await
    .assert_error(503, "temporarily_unavailable");
}
