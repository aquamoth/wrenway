//! `/api/v1/anomalies`: where the network doesn't carry out the appliance's plan for it, as the
//! appliance works it out (#151); the owner accepts a limitation the household may live with, which
//! closes it, and a fault clears itself once fixed (#159).

use std::sync::Arc;

use axum::{Extension, extract::State};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Anomaly, AnomalySpecPatch, Author},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_anomalies)).routes(routes!(get_anomaly, update_anomaly))
}

/// Every anomaly the appliance worked out.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AnomalyList {
    pub items: Vec<Anomaly>,
}

/// The body of `PATCH /anomalies/{id}`: the fields of `spec` to change; any left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AnomalyUpdate {
    pub spec: AnomalySpecPatch,
}

/// List the anomalies, accepted or not, kind by kind: each with what it is on, why, what would fix
/// it, and for a limitation, what accepting it keeps.
#[utoipa::path(get, path = "/anomalies", tag = "anomalies", responses((status = 200, body = AnomalyList)))]
async fn list_anomalies(State(engine): State<Arc<Engine>>) -> Result<Json<AnomalyList>, Rejection> {
    Ok(Json(AnomalyList { items: engine.anomalies()? }))
}

/// Read one anomaly.
#[utoipa::path(
    get,
    path = "/anomalies/{id}",
    tag = "anomalies",
    params(("id" = String, Path, description = "The anomaly's id: its kind and the item, or the item's port, it is on")),
    responses((status = 200, body = Anomaly), (status = 404, body = ApiError))
)]
async fn get_anomaly(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Anomaly>, Rejection> {
    Ok(Json(engine.anomaly(&id)?))
}

/// Accept a limitation the household may live with (`accepted: true`), keeping what its
/// `status.keep` says, which closes it, or take that back (`false`). It stays accepted should it go
/// and come again. A fault can't be accepted (422 `not_acceptable`): it clears itself once fixed. It
/// applies at once, and every live subscriber hears the anomalies as they are now.
#[utoipa::path(
    patch,
    path = "/anomalies/{id}",
    tag = "anomalies",
    params(("id" = String, Path, description = "The anomaly's id: its kind and the item, or the item's port, it is on")),
    request_body = AnomalyUpdate,
    responses(
        (status = 200, description = "The anomaly, changed", body = Anomaly),
        (status = 404, body = ApiError),
        (status = 422, description = "A fault, which can't be accepted", body = ApiError)
    )
)]
async fn update_anomaly(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<AnomalyUpdate>,
) -> Result<Json<Anomaly>, Rejection> {
    let by = by.map(|Extension(author)| author);
    Ok(Json(engine.update_anomaly(&id, &update.spec, by).await?))
}
