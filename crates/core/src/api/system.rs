//! `/api/v1/system`: the appliance itself: the installed firmware's version, and restarting it or
//! returning it to first boot (a factory reset).

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, System},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_system)).routes(routes!(restart)).routes(routes!(factory_reset))
}

/// Read what the appliance knows about itself: the installed firmware's version. Whether an update
/// exists is not known yet; it needs signed release metadata, which comes later.
#[utoipa::path(get, path = "/system", tag = "system", responses((status = 200, body = System)))]
async fn get_system() -> Json<System> {
    Json(System::installed())
}

/// Restart the box, keeping everything. It answers once the box has started going down: every
/// client then loses the appliance until it is back, signed in still. It is no revision.
#[utoipa::path(
    post,
    path = "/system/restart",
    tag = "system",
    responses(
        (status = 202, description = "The box is restarting"),
        (status = 401, description = "Nobody is signed in, such as before the admin password is saved", body = ApiError),
        (status = 422, description = "The appliance can't reach its hardware right now (`no_hal`)", body = ApiError)
    )
)]
async fn restart(State(engine): State<Arc<Engine>>, by: Option<Extension<Author>>) -> Result<StatusCode, Rejection> {
    engine.restart(by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::ACCEPTED)
}

/// The admin password, typed again for a factory reset.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FactoryReset {
    #[schema(example = "otter-maple-canyon-ember-417")]
    pub password: String,
}

/// Return the appliance to first boot: its configuration, accounts, sessions, agent grants,
/// certificate, logs and statistics are erased, and the installed system version is kept. Then the
/// box powers off, ready to hand on; on its next start it is at first boot, with a new
/// certificate. It needs the admin password again. Once answered it goes on whatever happens, a
/// power cut included: every client loses the appliance at once, and nothing is answered after.
#[utoipa::path(
    post,
    path = "/system/factory-reset",
    tag = "system",
    request_body = FactoryReset,
    responses(
        (status = 202, description = "The factory reset is under way; the box powers off once it is done"),
        (status = 401, description = "That isn't the admin password, or there is none yet (`wrong_password`)", body = ApiError)
    )
)]
async fn factory_reset(
    State(engine): State<Arc<Engine>>,
    Json(reset): Json<FactoryReset>,
) -> Result<StatusCode, Rejection> {
    engine.factory_reset(&reset.password).await?;
    Ok(StatusCode::ACCEPTED)
}
