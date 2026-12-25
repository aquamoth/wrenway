//! `/api/v1/open-door`: the open door, by which a new device goes straight into one access group
//! (#451).

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    refusal::Refusal,
    resources::{Author, OpenDoor, OpenDoorSpec},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_open_door, open_the_door)).routes(routes!(close_the_door))
}

/// Which access group to open the door to.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewOpenDoor {
    pub spec: OpenDoorSpec,
}

/// Read the open door, while one is open: which access group it is open to, how long is left, and who
/// it let in. The live topic `open_door` follows it.
#[utoipa::path(
    get,
    path = "/open-door",
    tag = "open-door",
    responses((status = 200, body = OpenDoor), (status = 404, description = "None is open (`no_open_door`)", body = ApiError))
)]
async fn get_open_door(State(engine): State<Arc<Engine>>) -> Result<Json<OpenDoor>, Rejection> {
    let closed = || Refusal::not_found("no_open_door", "No access group is open to new devices.");
    Ok(Json(engine.open_door().ok_or_else(closed)?))
}

/// Open the door to an access group for five minutes: each device nobody has seen before that joins the
/// network meanwhile goes straight into that group, as a revision by whoever opened the door. Show the
/// household's Wi-Fi code once this answers. One open already closes, to the same group too. Anyone
/// who may move a device may open it.
#[utoipa::path(
    post,
    path = "/open-door",
    tag = "open-door",
    request_body = NewOpenDoor,
    responses(
        (status = 201, description = "It is open", body = OpenDoor),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 409, description = "The router isn't set up yet (`not_activated`)", body = ApiError),
        (status = 422, description = "There is no such group (`no_such_group`), it is Untrusted or the Black hole (`no_door_there`), or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn open_the_door(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(new): Json<NewOpenDoor>,
) -> Result<(StatusCode, Json<OpenDoor>), Rejection> {
    let open = engine.open_the_door(&new.spec, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::CREATED, Json(open)))
}

/// Close a door: a new device lands in Untrusted again. The devices it let in stay. It answers the
/// same when that door is closed already; one opened after it stays open.
#[utoipa::path(
    delete,
    path = "/open-door/{id}",
    tag = "open-door",
    params(("id" = String, Path, description = "The door's id")),
    responses(
        (status = 204, description = "It is closed"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError)
    )
)]
async fn close_the_door(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<StatusCode, Rejection> {
    engine.close_the_door(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}
