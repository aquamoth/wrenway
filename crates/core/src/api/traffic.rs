//! `…/traffic` and `…/usage`: what the whole home, a device, an access group or a port sent and
//! received, as a history a live chart starts from, and by the day, month and year. Read-only metrics
//! under the resource each belongs to. The live topics `traffic` and `port_traffic` go on from a
//! history ([`super::events`]).

use std::sync::Arc;

use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Query, Rejection};
use crate::{
    engine::Engine,
    resources::{TrafficHistory, Usage, UsagePeriod},
    state::{DeviceId, GroupId, InfrastructureId},
    usage::Of,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(home_traffic))
        .routes(routes!(watch_traffic))
        .routes(routes!(device_traffic))
        .routes(routes!(group_traffic))
        .routes(routes!(port_traffic))
        .routes(routes!(home_usage))
        .routes(routes!(device_usage))
        .routes(routes!(group_usage))
}

/// Read the whole home's traffic to and from the internet over time, by access group.
#[utoipa::path(get, path = "/traffic", tag = "traffic", responses((status = 200, body = TrafficHistory), (status = 422, description = "Nobody can tell the time yet", body = ApiError)))]
async fn home_traffic(State(engine): State<Arc<Engine>>) -> Result<Json<TrafficHistory>, Rejection> {
    Ok(Json(engine.traffic(&Of::Home)?))
}

/// Watch the traffic: while a page shows a live chart, the appliance reads it every second, not every
/// 10, and live subscribers to `traffic` hear each reading. A watch lasts 15 seconds: the page says it
/// again every 10 seconds or so while it shows the chart. The appliance's own ports are read with it.
#[utoipa::path(
    post,
    path = "/traffic/watch",
    tag = "traffic",
    responses((status = 204, description = "It is read every second for the next 15 seconds"))
)]
async fn watch_traffic(State(engine): State<Arc<Engine>>) -> StatusCode {
    engine.watch_traffic();
    StatusCode::NO_CONTENT
}

/// Read a device's traffic to and from the internet over time.
#[utoipa::path(
    get,
    path = "/devices/{id}/traffic",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id")),
    responses((status = 200, body = TrafficHistory), (status = 404, body = ApiError), (status = 422, description = "Nobody can tell the time yet", body = ApiError))
)]
async fn device_traffic(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<TrafficHistory>, Rejection> {
    Ok(Json(engine.traffic(&Of::Device(DeviceId(id)))?))
}

/// Read an access group's traffic to and from the internet over time: what its devices sent and
/// received while they were in it.
#[utoipa::path(
    get,
    path = "/groups/{id}/traffic",
    tag = "groups",
    params(("id" = String, Path, description = "The group's id, or `infrastructure`")),
    responses((status = 200, body = TrafficHistory), (status = 404, body = ApiError), (status = 422, description = "Nobody can tell the time yet", body = ApiError))
)]
async fn group_traffic(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<TrafficHistory>, Rejection> {
    Ok(Json(engine.traffic(&Of::Group(GroupId(id)))?))
}

/// Read a port's traffic over time, to and from wherever its cable leads. The appliance's own ports
/// are counted all the time and kept; a switch's or an access point's are kept for two hours at most,
/// none from before the appliance started, and closely only while a page watched it.
#[utoipa::path(
    get,
    path = "/infrastructure/{id}/ports/{port}/traffic",
    tag = "infrastructure",
    params(
        ("id" = String, Path, description = "The switch's, access point's or appliance's id"),
        ("port" = u32, Path, description = "The port's number")
    ),
    responses((status = 200, body = TrafficHistory), (status = 404, body = ApiError), (status = 422, description = "Nobody can tell the time yet", body = ApiError))
)]
async fn port_traffic(
    State(engine): State<Arc<Engine>>,
    Path((id, port)): Path<(String, u32)>,
) -> Result<Json<TrafficHistory>, Rejection> {
    Ok(Json(engine.traffic(&Of::Port(InfrastructureId(id), port))?))
}

/// Which usage to read.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UsageQuery {
    /// A day, a calendar month or a calendar year.
    #[param(inline)]
    pub period: UsagePeriod,
    /// Any day in it, in the appliance's time zone. Today when left out.
    #[param(value_type = Option<String>, example = "2030-01-07")]
    pub date: Option<jiff::civil::Date>,
}

/// Read how much the whole home sent to and received from the internet in a day, a month or a year,
/// by access group.
#[utoipa::path(
    get,
    path = "/usage",
    tag = "traffic",
    params(UsageQuery),
    responses((status = 200, body = Usage), (status = 400, description = "No such period or date", body = ApiError), (status = 422, description = "Nobody can tell the time yet", body = ApiError))
)]
async fn home_usage(
    State(engine): State<Arc<Engine>>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<Usage>, Rejection> {
    Ok(Json(engine.usage(&Of::Home, query.period, query.date)?))
}

/// Read how much a device sent to and received from the internet in a day, a month or a year.
#[utoipa::path(
    get,
    path = "/devices/{id}/usage",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id"), UsageQuery),
    responses(
        (status = 200, body = Usage),
        (status = 400, description = "No such period or date", body = ApiError),
        (status = 404, body = ApiError),
        (status = 422, description = "Nobody can tell the time yet", body = ApiError)
    )
)]
async fn device_usage(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<Usage>, Rejection> {
    Ok(Json(engine.usage(&Of::Device(DeviceId(id)), query.period, query.date)?))
}

/// Read how much an access group's devices sent to and received from the internet, while they were in
/// it, in a day, a month or a year.
#[utoipa::path(
    get,
    path = "/groups/{id}/usage",
    tag = "groups",
    params(("id" = String, Path, description = "The group's id, or `infrastructure`"), UsageQuery),
    responses(
        (status = 200, body = Usage),
        (status = 400, description = "No such period or date", body = ApiError),
        (status = 404, body = ApiError),
        (status = 422, description = "Nobody can tell the time yet", body = ApiError)
    )
)]
async fn group_usage(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<Usage>, Rejection> {
    Ok(Json(engine.usage(&Of::Group(GroupId(id)), query.period, query.date)?))
}
