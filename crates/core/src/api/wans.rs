//! `/api/v1/wans`: how the appliance reaches the internet.

use std::sync::Arc;

use axum::{Extension, extract::State};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Path, Query, Rejection},
    traffic::UsageQuery,
};
use crate::{
    engine::Engine,
    resources::{Author, Wan, WanId, WanUsage},
    state::WanSpecPatch,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_wans)).routes(routes!(get_wan, update_wan)).routes(routes!(wan_usage))
}

/// The WANs. There is one for now.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WanList {
    pub items: Vec<Wan>,
}

/// A change to a WAN: the fields of its `spec` to change. Fields left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WanUpdate {
    pub spec: WanSpecPatch,
}

/// List the WANs.
#[utoipa::path(get, path = "/wans", tag = "wans", responses((status = 200, body = WanList)))]
async fn list_wans(State(engine): State<Arc<Engine>>) -> Result<Json<WanList>, Rejection> {
    Ok(Json(WanList { items: engine.wans()? }))
}

/// Read one WAN.
#[utoipa::path(
    get,
    path = "/wans/{id}",
    tag = "wans",
    params(("id" = String, Path, description = "The WAN's id")),
    responses((status = 200, body = Wan), (status = 404, body = ApiError))
)]
async fn get_wan(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Wan>, Rejection> {
    Ok(Json(engine.wan(&WanId(id))?))
}

/// Read how much went over the internet cable and over each phone in a day, a month or a year, what the
/// appliance itself sent and received too. One that never carried anything is left out.
#[utoipa::path(
    get,
    path = "/wans/{id}/usage",
    tag = "wans",
    params(("id" = String, Path, description = "The WAN's id"), UsageQuery),
    responses(
        (status = 200, body = WanUsage),
        (status = 400, description = "No such period or date", body = ApiError),
        (status = 404, body = ApiError),
        (status = 422, description = "Nobody can tell the time yet", body = ApiError)
    )
)]
async fn wan_usage(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<WanUsage>, Rejection> {
    Ok(Json(engine.wan_usage(&WanId(id), query.period, query.date)?))
}

/// Set the WAN by hand: make any port of the box the WAN, with a lease or not, or mobile internet over
/// USB the home's only internet; and set how long the internet cable must have worked again before what is
/// still open on mobile internet is ended. Once a port or mobile internet is set, the
/// appliance no longer picks the WAN by itself, so no lease on another port moves it. It applies
/// at once, and every live subscriber hears the WAN as it is now. Before Activate, the port the device
/// the request comes from is on is refused: it would cut that device off (`cuts_your_own_access`).
#[utoipa::path(
    patch,
    path = "/wans/{id}",
    tag = "wans",
    params(("id" = String, Path, description = "The WAN's id")),
    request_body = WanUpdate,
    responses(
        (status = 200, description = "The WAN, changed", body = Wan),
        (status = 404, body = ApiError),
        (status = 422, description = "The change can't be made, such as a port the box doesn't have, or before Activate the port the device the request comes from is on (`cuts_your_own_access`)", body = ApiError)
    )
)]
async fn update_wan(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<WanUpdate>,
) -> Result<Json<Wan>, Rejection> {
    let by = by.map(|Extension(author)| author);
    Ok(Json(engine.update_wan(&WanId(id), &update.spec, by, caller.by_address.as_ref()).await?))
}
