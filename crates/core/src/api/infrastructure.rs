//! `/api/v1/infrastructure`: the household's switches and access points, and the scan that finds
//! them.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Serialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, Infrastructure, Job},
    state::InfrastructureId,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_infrastructure)).routes(routes!(get_infrastructure)).routes(routes!(scan))
}

/// Every switch and access point a scan has found.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct InfrastructureList {
    pub items: Vec<Infrastructure>,
}

/// List the switches and access points, in the order a scan first found them.
#[utoipa::path(
    get,
    path = "/infrastructure",
    tag = "infrastructure",
    responses((status = 200, body = InfrastructureList))
)]
async fn list_infrastructure(State(engine): State<Arc<Engine>>) -> Result<Json<InfrastructureList>, Rejection> {
    Ok(Json(InfrastructureList { items: engine.infrastructure()? }))
}

/// Read one switch or access point.
#[utoipa::path(
    get,
    path = "/infrastructure/{id}",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    responses((status = 200, body = Infrastructure), (status = 404, body = ApiError))
)]
async fn get_infrastructure(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<Infrastructure>, Rejection> {
    Ok(Json(engine.infrastructure_item(&InfrastructureId(id))?))
}

/// Scan the network for switches and access points, and for devices with a fixed address that never
/// ask for one. The appliance reads every address of its range over SNMP (v2c, community `public`).
///
/// A scan is a job: this answers it at once, and the scan runs on. Follow it on the `jobs` topic of
/// the live updates, as it goes and until it is done; what it finds arrives on the `infrastructure`
/// and `devices` topics as it is found. While a scan runs, this answers that one instead of starting
/// another.
#[utoipa::path(
    post,
    path = "/infrastructure/scan",
    tag = "infrastructure",
    responses(
        (status = 202, description = "The scan, running", body = Job),
        (status = 422, description = "The appliance can't reach its hardware, so it can't tell the time to stamp what it finds with (`no_hal`)", body = ApiError)
    )
)]
async fn scan(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
) -> Result<(StatusCode, Json<Job>), Rejection> {
    let job = engine.scan(by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}
