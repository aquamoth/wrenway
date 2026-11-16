//! `/api/v1/schedules`: schedules, which turn access groups' internet off at set times.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, Schedule},
    state::{ScheduleId, ScheduleSpec, ScheduleSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_schedules, create_schedule)).routes(routes!(
        get_schedule,
        update_schedule,
        delete_schedule
    ))
}

/// Every schedule.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScheduleList {
    pub items: Vec<Schedule>,
}

/// A new schedule: its whole `spec`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSchedule {
    pub spec: ScheduleSpec,
}

/// A change to a schedule: the fields of its `spec` to change. Fields left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleUpdate {
    pub spec: ScheduleSpecPatch,
}

/// List the schedules, oldest first, each with its running and next block.
#[utoipa::path(get, path = "/schedules", tag = "schedules", responses((status = 200, body = ScheduleList)))]
async fn list_schedules(State(engine): State<Arc<Engine>>) -> Result<Json<ScheduleList>, Rejection> {
    Ok(Json(ScheduleList { items: engine.schedules()? }))
}

/// Create a schedule. It applies at once: while one of its blocks runs, its access groups' internet
/// is off, and the appliance's management stays reachable. Every live subscriber hears it, and the
/// access groups it changes.
#[utoipa::path(
    post,
    path = "/schedules",
    tag = "schedules",
    request_body = NewSchedule,
    responses(
        (status = 201, description = "The schedule, created", body = Schedule),
        (status = 422, description = "It can't be made, such as one with no access group, or no block", body = ApiError)
    )
)]
async fn create_schedule(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(new): Json<NewSchedule>,
) -> Result<(StatusCode, Json<Schedule>), Rejection> {
    let schedule = engine.create_schedule(&new.spec, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::CREATED, Json(schedule)))
}

/// Read one schedule.
#[utoipa::path(
    get,
    path = "/schedules/{id}",
    tag = "schedules",
    params(("id" = String, Path, description = "The schedule's id")),
    responses((status = 200, body = Schedule), (status = 404, body = ApiError))
)]
async fn get_schedule(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Schedule>, Rejection> {
    Ok(Json(engine.schedule(&ScheduleId(id))?))
}

/// Change what people set for a schedule, such as deactivating it (`active: false`): then it turns
/// nothing off until it is activated again. It applies at once, and every live subscriber hears it.
#[utoipa::path(
    patch,
    path = "/schedules/{id}",
    tag = "schedules",
    params(("id" = String, Path, description = "The schedule's id")),
    request_body = ScheduleUpdate,
    responses(
        (status = 200, description = "The schedule, changed", body = Schedule),
        (status = 404, body = ApiError),
        (status = 422, description = "The change can't be made, such as an empty name", body = ApiError)
    )
)]
async fn update_schedule(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<ScheduleUpdate>,
) -> Result<Json<Schedule>, Rejection> {
    Ok(Json(engine.update_schedule(&ScheduleId(id), &update.spec, by.map(|Extension(author)| author)).await?))
}

/// Delete a schedule: whatever it turned off comes back on at once. Live subscribers to
/// `schedules` hear every schedule again, without it.
#[utoipa::path(
    delete,
    path = "/schedules/{id}",
    tag = "schedules",
    params(("id" = String, Path, description = "The schedule's id")),
    responses((status = 204, description = "Deleted"), (status = 404, body = ApiError))
)]
async fn delete_schedule(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    engine.delete_schedule(&ScheduleId(id), by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::NO_CONTENT)
}
