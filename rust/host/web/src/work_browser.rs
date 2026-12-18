//! Browser Work on the separate public listener. No admin middleware,
//! streaming credentials, invite cookies or bearer tokens are consulted.
use super::{
    error,
    webrtc_routes::{GUEST_POLICY, app_file},
};
use axum::{
    Extension, Json, Router,
    extract::{
        DefaultBodyLimit, Request, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use butterpollo_stream::{
    state::Shared,
    tls::Connection,
    workstation::runtime::{BrowserCommand, access_path},
};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

const PROTOCOL: &str = "rubylight.work.v1";
pub(super) fn routes() -> Router<Shared> {
    Router::new()
        .route("/work", get(page))
        .route("/work/", get(page))
        .route("/work/auth", post(auth))
        .route("/work/signal", get(signal))
        .route("/work/{*path}", get(page))
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn(boundary))
}
fn denied() -> Response {
    error(StatusCode::FORBIDDEN, "Workstation authorization required.")
}
async fn boundary(mut request: Request, next: Next) -> Response {
    // Browsers send the Console's host cookies to every port. Work uses
    // only its own single-use grants, even on a same-host navigation.
    request.headers_mut().remove(header::COOKIE);
    let Some(c) = request.extensions().get::<Connection>() else {
        return denied();
    };
    let headers = request.headers();
    if !c.tls
        || c.second_screen
        || request.uri().query().is_some()
        || headers.contains_key(header::AUTHORIZATION)
    {
        return denied();
    }
    if matches!(request.uri().path(), "/work/auth" | "/work/signal") {
        let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
            return denied();
        };
        if !headers
            .get(header::ORIGIN)
            .is_some_and(|origin| origin.as_bytes() == format!("https://{host}").as_bytes())
        {
            return denied();
        }
    }
    next.run(request).await
}
async fn page(State(h): State<Shared>, method: Method, uri: Uri) -> Response {
    let root = h.assets.join("work");
    let path = uri
        .path()
        .strip_prefix("/work")
        .unwrap_or_default()
        .to_owned();
    tokio::task::spawn_blocking(move || {
        if !root.join("index.html").is_file() {
            return StatusCode::NOT_FOUND.into_response();
        }
        app_file(&root, &method, &path, GUEST_POLICY)
    })
    .await
    .unwrap_or_else(|_| denied())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exchange {
    code: String,
    device_name: String,
    requested_role: Role,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    Controller,
    Viewer,
}
async fn run(h: &Shared, command: BrowserCommand) -> Option<Value> {
    let h = h.clone();
    tokio::task::spawn_blocking(move || h.work_runtime.get()?.browser(&h, command).ok())
        .await
        .ok()?
}
async fn auth(
    State(h): State<Shared>,
    Extension(c): Extension<Connection>,
    request: Request,
) -> Response {
    if h.work_runtime.get().is_none() {
        return denied();
    }
    let Ok(Json(body)) =
        <Json<Exchange> as axum::extract::FromRequest<()>>::from_request(request, &()).await
    else {
        return denied();
    };
    let cmd = BrowserCommand::Exchange {
        code: body.code,
        name: body.device_name,
        path: access_path(c.peer),
        control: matches!(body.requested_role, Role::Controller),
    };
    match run(&h, cmd).await {
        Some(data) => Json(data).into_response(),
        None => denied(),
    }
}
async fn signal(
    State(h): State<Shared>,
    Extension(c): Extension<Connection>,
    request: Request,
) -> Response {
    use axum::extract::FromRequestParts;
    if h.work_runtime.get().is_none()
        || request
            .headers()
            .get(header::SEC_WEBSOCKET_PROTOCOL)
            .is_none_or(|v| v != PROTOCOL)
    {
        return denied();
    }
    let (mut parts, _) = request.into_parts();
    let Ok(ws) = WebSocketUpgrade::from_request_parts(&mut parts, &()).await else {
        return denied();
    };
    ws.protocols([PROTOCOL])
        .max_message_size(65536)
        .max_frame_size(65536)
        .on_upgrade(move |socket| session(h, c, socket))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authenticate {
    version: u32,
    #[serde(rename = "type")]
    kind: String,
    grant_token: String,
    generation: u64,
    role: Role,
}
async fn send(ws: &mut WebSocket, mut body: Value) -> bool {
    if body.is_null() {
        return true;
    }
    let Some(fields) = body.as_object_mut() else {
        return false;
    };
    fields.insert("version".into(), 2.into());
    matches!(
        tokio::time::timeout(
            Duration::from_secs(3),
            ws.send(Message::Text(body.to_string().into()))
        )
        .await,
        Ok(Ok(()))
    )
}
async fn session(h: Shared, c: Connection, mut ws: WebSocket) {
    let Some(runtime) = h.work_runtime.get() else {
        return;
    };
    let mut changes = runtime.subscribe();
    let Ok(Some(Ok(Message::Text(msg)))) =
        tokio::time::timeout(Duration::from_secs(8), ws.recv()).await
    else {
        return;
    };
    let Ok(a) = serde_json::from_str::<Authenticate>(&msg) else {
        return;
    };
    if a.version != 2 || a.kind != "work-authenticate" {
        return;
    }
    let Some(auth) = run(
        &h,
        BrowserCommand::Authenticate {
            token: a.grant_token,
            generation: a.generation,
            path: access_path(c.peer),
            control: matches!(a.role, Role::Controller),
        },
    )
    .await
    else {
        return;
    };
    let Some(visit) = auth["visit"].as_u64() else {
        return;
    };
    if send(&mut ws, auth).await {
        loop {
            let (command, notify) = tokio::select! {
                changed=changes.changed()=>{if changed.is_err(){break}(BrowserCommand::Check(visit),true)}
                _=tokio::time::sleep(Duration::from_secs(1))=>(BrowserCommand::Check(visit),false),
                msg=ws.recv()=>{
                    let Some(Ok(msg))=msg else{break};
                    match msg{
                        Message::Text(text)=>{
                            let Ok(message)=serde_json::from_str::<Value>(&text) else{break};
                            if message["version"]!=2{break}
                            (BrowserCommand::Message{visit,message},true)
                        }
                        Message::Ping(_)|Message::Pong(_)=>continue,
                        _=>break,
                    }
                }
            };
            let Some(response) = run(&h, command).await else {
                break;
            };
            if notify && !send(&mut ws, response).await {
                break;
            }
        }
    }
    let _ = run(&h, BrowserCommand::Close(visit)).await;
}
