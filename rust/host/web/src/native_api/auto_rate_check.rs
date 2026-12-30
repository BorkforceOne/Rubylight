//! Offer a single short check to the idle page of a paired, launch-authorized PC.
use super::{Failure, Reply, caller, json, read_body, require};
use axum::{
    Extension,
    extract::{Request, State},
    http::StatusCode,
};
use butterpollo_session::native::LAUNCH;
use butterpollo_stream::{auto_rate, state::Shared, tls::Connection};
use rubylight_native_api::{auto_rate_check as wire, error::ErrorCode};

pub async fn write(
    State(h): State<Shared>,
    Extension(c): Extension<Connection>,
    request: Request,
) -> Reply {
    let client = caller(&h, &c)?;
    require(&client, LAUNCH, "Launch apps")?;
    let body = read_body(request).await?;
    let invalid = || {
        Failure::new(
            ErrorCode::InvalidRequest,
            "A conventional Auto rate is required.",
        )
    };
    let req: wire::Request = serde_json::from_slice(&body).map_err(|_| invalid())?;
    if !wire::RATE.contains(&req.wanted_kbps) || c.second_screen {
        return Err(invalid().into());
    }
    let offer = tokio::task::spawn_blocking(move || auto_rate::idle(&h, &c, &client.uuid, req))
        .await
        .ok()
        .flatten()
        .ok_or_else(|| {
            Failure::new(
                ErrorCode::TemporarilyUnavailable,
                "A rate check is not available right now.",
            )
        })?;
    Ok(json(StatusCode::OK, &offer))
}
