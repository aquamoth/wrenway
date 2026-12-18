//! `/api/v1/infrastructure`: the household's switches and access points, which the appliance finds
//! by itself as it hears them, and the check, trust and access group of each one set up by hand.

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
        .routes(routes!(get_infrastructure, update_infrastructure))
        .routes(routes!(check))
        .routes(routes!(adopt))
        .routes(routes!(admin_password))
}

/// The admin password the router gave a switch it adopted.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AdminPassword {
    /// Its admin password, as its model's user (`Adoption.user`), for its own settings page.
    pub admin_password: String,
}

/// The admin password the router verified on a switch. After a later failure on a switch
/// that saves each change, the recovery password is available until the core restarts.
/// Only an explicit request returns the password. It is never cached.
#[utoipa::path(
    get,
    path = "/infrastructure/{id}/admin-password",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's id")),
    responses(
        (status = 200, description = "Its admin password", body = AdminPassword),
        (status = 404, description = "No such switch or no password available (`not_adopted`)", body = ApiError)
    )
)]
async fn admin_password(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<([(axum::http::HeaderName, &'static str); 1], Json<AdminPassword>), Rejection> {
    let admin_password = engine.admin_password(&InfrastructureId(id))?;
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], Json(AdminPassword { admin_password })))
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
        (status = 422, description = "The change can't be made, such as an empty name, trust for one behind a switch or an access point nobody trusted yet (`behind_untrusted`): trust goes outward from the router, one hop at a time", body = ApiError)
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

/// Adopt a switch (#205): the router sets it up itself, rather than the owner by hand. Offered only
/// for a trusted switch reached by cable, of a model the router adopts (a GS1900), at its factory
/// settings and on a firmware adoption was tested with: `status.adoption.state` is `offered` (and
/// `status.adoptable` true). It runs on by itself as a job (`kind` `adopt`, followed on the `jobs`
/// topic), step by step (`status.step`), each read back before the next: the router's port toward
/// it carries the Infrastructure VLAN; its VLANs, then its ports by role, over SNMP; a new admin
/// password, the router's SNMP community, read-only, and `public` removed, through its web UI; its
/// management on the Infrastructure VLAN by DHCP; then the router waits until it answers there, and
/// only then has it save its settings. A step that fails stops it with why (`status.error`), nothing
/// saved on the switch, which the router brings back to its factory settings where it can, and where
/// it can't, the error says what the owner does instead (a power cycle, or a factory reset for one
/// whose password holds through a restart). Once adopted, the router keeps the admin password it gave
/// it (`GET /infrastructure/{id}/admin-password`), and checks it as it would one set up by hand.
#[utoipa::path(
    post,
    path = "/infrastructure/{id}/adopt",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's id")),
    responses(
        (status = 202, description = "The adoption, running", body = Job),
        (status = 404, body = ApiError),
        (status = 409, description = "An adoption runs already (`adopting`)", body = ApiError),
        (status = 422, description = "It isn't offered for adoption, with why (`not_adoptable`), it waits while the appliance finds where it or another switch on its port is cabled (`placing`), a switch nearer the router is to be adopted or set up first, named in the message (`out_of_order`), or the appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn adopt(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Job>), Rejection> {
    let job = engine.adopt(&InfrastructureId(id), by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}
