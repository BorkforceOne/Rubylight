//! `POST /library/update` (`docs/native-api.md`, "Updates of games"): asks a game's store to
//! update it, without a stream. Needs Launch apps, since playing the game updates it too; a
//! device paired from an invite only joins the game being played.
use super::{Failure, Reply, caller, json, read_body, require};
use axum::{
    Extension,
    extract::{Request, State},
    http::StatusCode,
};
use butterpollo_session::{invites::invited_guest, native::LAUNCH, state::Client};
use butterpollo_stream::{game_updates, state::Shared, tls::Connection};
use rubylight_native_api::{error::ErrorCode, library::UpdateRequest};

fn permitted(client: &Client) -> Result<(), Failure> {
    require(client, LAUNCH, "Launch apps")?;
    if invited_guest(client).is_some() {
        return Err(Failure::new(
            ErrorCode::Forbidden,
            "A device paired from an invite can't update games on this PC.",
        ));
    }
    Ok(())
}

pub async fn update(
    State(h): State<Shared>,
    Extension(c): Extension<Connection>,
    request: Request,
) -> Reply {
    permitted(&caller(&h, &c)?)?;
    let bytes = read_body(request).await?;
    let request: UpdateRequest = serde_json::from_slice(&bytes).map_err(|error| {
        Failure::new(
            ErrorCode::InvalidRequest,
            format!("The body is not a game update request: {error}."),
        )
    })?;
    tokio::task::spawn_blocking(move || {
        // The permission as the console has it now.
        permitted(&caller(&h, &c)?)?;
        Ok(json(
            StatusCode::OK,
            &game_updates::ask(&h, &request.install_id)?,
        ))
    })
    .await
    .map_err(|error| Failure::internal("update the game", error))?
}
