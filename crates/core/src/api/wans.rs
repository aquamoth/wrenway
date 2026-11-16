//! `/api/v1/wans`: how the appliance reaches the internet.

use std::sync::Arc;

use axum::extract::State;
use serde::Serialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Wan, WanId},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_wans)).routes(routes!(get_wan))
}

/// The WANs. There is one for now.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WanList {
    pub items: Vec<Wan>,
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
