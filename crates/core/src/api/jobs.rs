//! `/api/v1/jobs`: the long actions the appliance runs, such as an install.

use std::sync::Arc;

use axum::extract::State;
use serde::Serialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Job, JobId},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_jobs)).routes(routes!(get_job))
}

/// Jobs, oldest first.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct JobList {
    pub items: Vec<Job>,
}

/// List the jobs since the appliance started, oldest first: at most the 16 newest, the running ones
/// among them. What a job did is kept where it belongs, so the list starts afresh at a restart.
#[utoipa::path(get, path = "/jobs", tag = "jobs", responses((status = 200, body = JobList)))]
async fn list_jobs(State(engine): State<Arc<Engine>>) -> Json<JobList> {
    Json(JobList { items: engine.jobs() })
}

/// Read one job.
#[utoipa::path(
    get,
    path = "/jobs/{id}",
    tag = "jobs",
    params(("id" = String, Path, description = "The job's id")),
    responses((status = 200, body = Job), (status = 404, body = ApiError))
)]
async fn get_job(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Job>, Rejection> {
    Ok(Json(engine.job(&JobId(id))?))
}
