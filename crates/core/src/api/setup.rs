//! `/api/v1/setup`: first boot, and the wizard's place.

use std::sync::Arc;

use axum::extract::State;
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Rejection};
use crate::{engine::Engine, resources::Setup, state::SetupSpecPatch};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_setup, update_setup))
}

/// A change to setup: the fields of its `spec` to change. Fields left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupUpdate {
    pub spec: SetupSpecPatch,
}

/// Read where first boot is: the wizard's step, and whether the admin password is saved.
#[utoipa::path(get, path = "/setup", tag = "setup", responses((status = 200, body = Setup)))]
async fn get_setup(State(engine): State<Arc<Engine>>) -> Result<Json<Setup>, Rejection> {
    Ok(Json(engine.setup()?))
}

/// Move the wizard to another step. It resumes there, after a restart too.
#[utoipa::path(
    patch,
    path = "/setup",
    tag = "setup",
    request_body = SetupUpdate,
    responses(
        (status = 200, description = "Setup, changed", body = Setup),
        (status = 422, description = "The wizard can't go there, such as past the admin password before it is saved", body = ApiError)
    )
)]
async fn update_setup(
    State(engine): State<Arc<Engine>>,
    Json(update): Json<SetupUpdate>,
) -> Result<Json<Setup>, Rejection> {
    Ok(Json(engine.update_setup(&update.spec)?))
}
