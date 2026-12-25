//! `…/sites`: which sites a device, or an access group's devices, used in a day, a week or a month, and
//! for how long (#390). Only the root account reads it, and erases it.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Query, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, SitesPeriod, SitesUsed},
    state::{DeviceId, GroupId},
    usage::Of,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(device_sites, erase_device_sites))
        .routes(routes!(group_sites, erase_group_sites))
}

/// Which days to read.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SitesQuery {
    /// A day, a week from Monday, or a calendar month.
    #[param(inline)]
    pub period: SitesPeriod,
    /// Any day in it, in the appliance's time zone. Today when left out.
    #[param(value_type = Option<String>, example = "2030-01-07")]
    pub date: Option<jiff::civil::Date>,
}

/// Read which sites a device used in a day, a week or a month, and for how long. Counted while it is in
/// an access group with `count_sites` on, and kept for a year: minutes and bytes by the day, never a page
/// or a time of day. Only the root account may.
#[utoipa::path(
    get,
    path = "/devices/{id}/sites",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id"), SitesQuery),
    responses(
        (status = 200, body = SitesUsed),
        (status = 400, description = "No such period or date", body = ApiError),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 404, body = ApiError),
        (status = 422, description = "Nobody can tell the time yet", body = ApiError)
    )
)]
async fn device_sites(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
    Query(query): Query<SitesQuery>,
) -> Result<Json<SitesUsed>, Rejection> {
    Ok(Json(engine.sites(&Of::Device(DeviceId(id)), query.period, query.date, by.map(|by| by.0))?))
}

/// Read which sites an access group's devices used, while they were in it, in a day, a week or a month,
/// and for how long. Counted while the group's `count_sites` is on. Only the root account may.
#[utoipa::path(
    get,
    path = "/groups/{id}/sites",
    tag = "groups",
    params(("id" = String, Path, description = "The group's id"), SitesQuery),
    responses(
        (status = 200, body = SitesUsed),
        (status = 400, description = "No such period or date", body = ApiError),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 404, body = ApiError),
        (status = 422, description = "Nobody can tell the time yet", body = ApiError)
    )
)]
async fn group_sites(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
    Query(query): Query<SitesQuery>,
) -> Result<Json<SitesUsed>, Rejection> {
    Ok(Json(engine.sites(&Of::Group(GroupId(id)), query.period, query.date, by.map(|by| by.0))?))
}

/// Erase everything kept of which sites a device used, in whichever group. Only the root account may.
#[utoipa::path(
    delete,
    path = "/devices/{id}/sites",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id")),
    responses(
        (status = 204, description = "It is erased"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 404, body = ApiError)
    )
)]
async fn erase_device_sites(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
) -> Result<StatusCode, Rejection> {
    engine.erase_sites(&Of::Device(DeviceId(id)), by.map(|by| by.0))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Erase everything kept of which sites an access group's devices used while they were in it. Only the
/// root account may.
#[utoipa::path(
    delete,
    path = "/groups/{id}/sites",
    tag = "groups",
    params(("id" = String, Path, description = "The group's id")),
    responses(
        (status = 204, description = "It is erased"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 404, body = ApiError)
    )
)]
async fn erase_group_sites(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
) -> Result<StatusCode, Rejection> {
    engine.erase_sites(&Of::Group(GroupId(id)), by.map(|by| by.0))?;
    Ok(StatusCode::NO_CONTENT)
}
