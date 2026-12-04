//! `/api/v1/infrastructure`: the household's switches and access points, the scan that finds them,
//! and the check, trust and access group of each one set up by hand.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, Infrastructure, Job},
    state::{InfrastructureId, InfrastructureSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(list_infrastructure))
        .routes(routes!(get_infrastructure, update_infrastructure, forget_infrastructure))
        .routes(routes!(check))
        .routes(routes!(scan))
}

/// Every switch and access point a scan has found.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct InfrastructureList {
    pub items: Vec<Infrastructure>,
}

/// A change to a switch or an access point: the fields of its `spec` to change. Fields left out stay
/// as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InfrastructureUpdate {
    pub spec: InfrastructureSpecPatch,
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

/// Change what people set for a switch or an access point: its name, its access group (`black_hole`
/// sends it to the Black hole, `untrusted` takes it out again), and whether it is trusted, which
/// makes it Reported. It applies at once, and every live subscriber hears it as it is now.
#[utoipa::path(
    patch,
    path = "/infrastructure/{id}",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    request_body = InfrastructureUpdate,
    responses(
        (status = 200, description = "The switch or access point, changed", body = Infrastructure),
        (status = 404, body = ApiError),
        (status = 422, description = "The change can't be made, such as an empty name, or trusting it before its check has passed (`not_checked`)", body = ApiError)
    )
)]
async fn update_infrastructure(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<InfrastructureUpdate>,
) -> Result<Json<Infrastructure>, Rejection> {
    let by = by.map(|Extension(author)| author);
    Ok(Json(engine.update_infrastructure(&InfrastructureId(id), &update.spec, by).await?))
}

/// Forget a switch or an access point that is gone for good: everything set for it goes (its name,
/// its access group, trust), with its links and the anomalies accepted on it, and it is listed
/// nowhere. It is a revision like any change, so a rollback to before it brings it back as it was.
/// Should it be heard or found again, it is a new one, in Untrusted: at once, when the appliance sees
/// it on the network now.
#[utoipa::path(
    delete,
    path = "/infrastructure/{id}",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    responses(
        (status = 204, description = "Forgotten"),
        (status = 404, body = ApiError),
        (status = 422, description = "It isn't set up by hand: the appliance itself, or an inferred switch (`not_set_up_by_hand`)", body = ApiError)
    )
)]
async fn forget_infrastructure(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    engine.forget_infrastructure(&InfrastructureId(id), by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Check a switch or an access point set up by hand: the appliance reads it over SNMP (v2c,
/// community `public`) at its address (where a scan found it, or its latest lease since), and it
/// passes when it answers as the same switch or access point. It takes a second or two at most, so it
/// answers when it is done, with the item and how the check went in `status.check`; live subscribers
/// hear it too. Once a check has passed, it can be trusted.
#[utoipa::path(
    post,
    path = "/infrastructure/{id}/check",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    responses(
        (status = 200, description = "The switch or access point, with how the check went", body = Infrastructure),
        (status = 404, body = ApiError)
    )
)]
async fn check(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Infrastructure>, Rejection> {
    Ok(Json(engine.check(&InfrastructureId(id)).await?))
}
