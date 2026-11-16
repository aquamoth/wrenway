//! `/api/v1/setup`: first boot, the wizard's place, and Activate.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, Revision, Setup},
    state::SetupSpecPatch,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_setup, update_setup)).routes(routes!(activate))
}

/// A change to setup: the fields of its `spec` to change. Fields left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupUpdate {
    pub spec: SetupSpecPatch,
}

/// Read where first boot is: the wizard's step, whether the admin password is saved, and whether
/// the appliance is activated.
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
        (status = 422, description = "The wizard can't go there, such as past the admin password before it is saved, or anywhere once the appliance is activated", body = ApiError)
    )
)]
async fn update_setup(
    State(engine): State<Arc<Engine>>,
    Json(update): Json<SetupUpdate>,
) -> Result<Json<Setup>, Rejection> {
    Ok(Json(engine.update_setup(&update.spec)?))
}

/// Activate the appliance: the end of first boot, once. It needs only the admin password: no
/// internet, no WAN. From then on every device is routed as its access group says, the WAN stays
/// where it is now and no longer moves by itself, and the wizard is gone. It makes revision 1, so
/// history starts with a working network; nothing saved before it is a revision.
#[utoipa::path(
    post,
    path = "/setup/activate",
    tag = "setup",
    responses(
        (status = 201, description = "Activated: revision 1", body = Revision),
        (status = 409, description = "The appliance is activated already", body = ApiError),
        (status = 422, description = "It can't be activated now: the admin password isn't saved yet, or the appliance can't reach its hardware", body = ApiError)
    )
)]
async fn activate(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
) -> Result<(StatusCode, Json<Revision>), Rejection> {
    let revision = engine.activate(by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::CREATED, Json(revision)))
}
