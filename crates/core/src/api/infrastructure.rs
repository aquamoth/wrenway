//! `/api/v1/infrastructure`: the household's switches and access points, which the appliance finds
//! by itself as it hears them, and the check, trust and access group of each one set up by hand.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, Infrastructure},
    state::{InfrastructureId, InfrastructureSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(list_infrastructure))
        .routes(routes!(get_infrastructure, update_infrastructure, forget_infrastructure))
        .routes(routes!(check))
}

/// Every switch and access point the appliance has found.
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

/// List the switches and access points, in the order the appliance first found them.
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
        (status = 422, description = "The change can't be made, such as an empty name, trust for one behind a switch or an access point nobody trusted yet (`behind_untrusted`): trust goes outward from the router, one hop at a time; or taking trust from one reached by cable (`trusted_by_cable`), which is trusted from the moment it is found", body = ApiError)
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

/// Check a switch or an access point set up by hand: the appliance reads it over SNMP (v2c) at its
/// address (where it was last heard, or its latest lease since) with the router's own community
/// (`status.hand_setup.snmp_community`) and with `public`, and it passes when it answers the
/// router's community as the same switch or access point, no longer answers `public`, and the
/// router's community can't change its settings (the appliance sets `sysLocation` to the value it
/// has, which a read-only community must refuse). It takes a second or two at most, so it answers
/// when it is done, with the item and how the check went in `status.check`, and why it failed in
/// `status.check_failure`; live subscribers hear it too. Only a trusted one is checked: trust comes
/// first, then the hand setup, and then the check confirms it. Every switch and access point is
/// read again at once too, so the wiring follows what changed on it.
#[utoipa::path(
    post,
    path = "/infrastructure/{id}/check",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    responses(
        (status = 200, description = "The switch or access point, with how the check went", body = Infrastructure),
        (status = 404, body = ApiError),
        (status = 422, description = "It isn't trusted yet (`not_trusted`)", body = ApiError)
    )
)]
async fn check(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Infrastructure>, Rejection> {
    Ok(Json(engine.check(&InfrastructureId(id)).await?))
}
