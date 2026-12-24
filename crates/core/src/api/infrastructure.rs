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
        .routes(routes!(watch))
        .routes(routes!(adopt))
        .routes(routes!(check_device_firmware))
        .routes(routes!(upgrade_device))
        .routes(routes!(admin_password))
}

/// The admin password the router gave a switch it adopted.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AdminPassword {
    /// Its admin password, as its model's user (`Adoption.user`), for its own settings page.
    pub admin_password: String,
}

/// The admin password the router gave a switch or access point it adopted, or, while an adoption
/// that changed it hasn't finished (`recovery_password_available`), the one that adoption set or was
/// setting, kept from before it was sent (#309).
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

/// Watch a switch, an access point or the appliance (#340, #344): while a page shows it, the router
/// reads its ports' links, PoE and byte counters every 3 seconds, not every 2 minutes (the
/// appliance's own ports' byte counters alone), so each port's `status.ports[].traffic` is that of
/// the last few seconds; live subscribers hear the item as it changes. A watch lasts 15 seconds: the
/// page says it again every 10 seconds or so while it shows the item. Once no page does, the item is
/// read as every other. Nothing else is read faster. An inferred switch is taken, and read no faster.
#[utoipa::path(
    post,
    path = "/infrastructure/{id}/watch",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's, access point's or appliance's id")),
    responses(
        (status = 204, description = "It is read every few seconds for the next 15 seconds"),
        (status = 404, body = ApiError)
    )
)]
async fn watch(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<StatusCode, Rejection> {
    engine.watch_item(&InfrastructureId(id))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Optional body for `POST /infrastructure/{id}/adopt`.
#[derive(Default, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AdoptRequest {
    /// Explicit go-ahead for an untested model or firmware (`status.adoption.untested` is set).
    #[serde(default)]
    pub confirm_untested: bool,
    /// The password on the device's label, for a model whose adoption asks for it
    /// (`status.adoption.asks_label_password`). Used once, to sign in; never kept.
    #[serde(default)]
    pub label_password: Option<String>,
}

impl std::fmt::Debug for AdoptRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdoptRequest")
            .field("confirm_untested", &self.confirm_untested)
            .field("label_password", &self.label_password.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// Adopt a switch or access point (#205): the router sets it up itself, rather than the owner by
/// hand. Offered for a trusted device reached by cable whose model has a registered driver and is
/// at its factory settings: `status.adoption.state` is `offered` (and `status.adoptable` true).
/// Models or firmware not yet tested carry `status.adoption.untested` and require
/// `{ "confirm_untested": true }`.
///
/// It runs on by itself as a job (`kind` `adopt`, followed on the `jobs` topic), step by step
/// (`status.steps`, `status.step`, `status.step_label`), committing only once the device answers
/// on the management network. A step that fails stops it with why (`status.error`) and recovers
/// where the driver can. Once adopted, the router keeps the admin password it gave it
/// (`GET /infrastructure/{id}/admin-password`), and checks it.
///
/// **Try again** (#258): where the last adoption failed after it changed the device
/// (`status.adoption.retry`), the same request picks it up where it failed, no go-ahead nor label
/// password needed: a step `resume` ("Sign in again") signs in with the admin password that
/// adoption set, wherever the router knew the device, and the steps it finds done on the device are
/// skipped (`found_done`). Should the device answer nowhere, or as something its driver doesn't
/// recognise, or a step that may have run be neither readable nor safe to repeat, it stops there and
/// isn't offered again: a factory reset is the way out.
#[utoipa::path(
    post,
    path = "/infrastructure/{id}/adopt",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    request_body(content = Option<AdoptRequest>, description = "Optional confirmation for an untested model or firmware, and the password on its label where it asks for one"),
    responses(
        (status = 202, description = "The adoption, running", body = Job),
        (status = 404, body = ApiError),
        (status = 409, description = "An adoption runs already (`adopting`)", body = ApiError),
        (status = 422, description = "It isn't offered for adoption (`not_adoptable`), needs an explicit go-ahead for an untested model or firmware (`confirm_untested`), needs the password on its label (`label_password`), waits while the appliance finds where it is cabled (`placing`), a device nearer the router must go first (`out_of_order`), or no HAL is connected (`no_hal`)", body = ApiError)
    )
)]
async fn adopt(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<Job>), Rejection> {
    let request: AdoptRequest = if body.is_empty() {
        AdoptRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| Rejection::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", e.to_string()))?
    };
    let author = by.map(|Extension(author)| author);
    let job =
        engine.adopt_with(&InfrastructureId(id), author, request.confirm_untested, request.label_password).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

/// Look up whether an adopted switch or access point has newer firmware (#416), as its sheet opens: at
/// its maker's site, unless that was read a moment ago. It answers with the item, what was found in
/// `status.adoption.upgrade`, within 5 seconds; what takes longer live subscribers hear once it came.
/// One that isn't adopted, or is offline, is answered as it is.
#[utoipa::path(
    post,
    path = "/infrastructure/{id}/firmware/check",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    responses(
        (status = 200, description = "The switch or access point, with what was found", body = Infrastructure),
        (status = 404, body = ApiError)
    )
)]
async fn check_device_firmware(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<Infrastructure>, Rejection> {
    Ok(Json(engine.check_device_firmware(&InfrastructureId(id)).await?))
}

/// The version to upgrade a switch or an access point to.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceUpgradeRequest {
    /// As `status.adoption.upgrade.newer.version` tells it.
    #[schema(example = "V2.90(AAZI.4)")]
    pub version: String,
}

/// Upgrade the firmware of an adopted switch or access point (#416): the router fetches the version from
/// its maker, checks that it is the file the maker names, and has the device install it. The device
/// restarts, and what is connected to it is offline meanwhile; it keeps its settings and the admin
/// password the router gave it.
///
/// It runs on by itself as a job (`kind` `upgrade_device`, followed on the `jobs` topic), step by step
/// (`status.steps`), and is done once the device is back on that version and passed its check. One that
/// fails says why (`status.error`, and `status.adoption.upgrade.failure` on the item), and may be tried
/// again.
#[utoipa::path(
    post,
    path = "/infrastructure/{id}/upgrade",
    tag = "infrastructure",
    params(("id" = String, Path, description = "The switch's or access point's id")),
    request_body = DeviceUpgradeRequest,
    responses(
        (status = 202, description = "The upgrade, running", body = Job),
        (status = 404, body = ApiError),
        (status = 409, description = "Another device is being adopted (`adopting`) or upgraded, or the router itself is (`upgrading`)", body = ApiError),
        (status = 422, description = "The router didn't adopt it (`not_adopted`), it is offline (`offline`), there is no such version for the router to install on it (`no_such_version`), or no HAL is connected (`no_hal`)", body = ApiError)
    )
)]
async fn upgrade_device(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
    Json(request): Json<DeviceUpgradeRequest>,
) -> Result<(StatusCode, Json<Job>), Rejection> {
    let by = by.map(|Extension(author)| author);
    let job = engine.upgrade_device(&InfrastructureId(id), &request.version, by).await?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}
