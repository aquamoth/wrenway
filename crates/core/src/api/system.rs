//! `/api/v1/system`: the appliance itself: the installed firmware's version, restarting it or
//! returning it to first boot (a factory reset), and the recovery, which a device alone with the box
//! soon after it booted may use to regain access ([`crate::recovery`]).

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Rejection},
};
use crate::{
    engine::Engine,
    resources::{Author, Recovery, RecoveryStatus, System},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(get_system))
        .routes(routes!(restart))
        .routes(routes!(factory_reset))
        .routes(routes!(get_recovery))
        .routes(routes!(factory_reset_alone))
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

/// Read whether the recovery is open to the device asking: the router booted less than 10 minutes
/// ago, and for a minute at least it has heard this device on one of its ports and nothing else.
/// While it is, signing in on this device moves it into Home, and it may factory reset the router
/// without the admin password. It answers before sign-in, since a device that lost its session, or
/// whose owner forgot the password, asks it from the sign-in page.
#[utoipa::path(get, path = "/system/recovery", tag = "system", responses((status = 200, body = Recovery)))]
async fn get_recovery(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Recovery>, Rejection> {
    let open = engine.recovery_open(caller.device.as_ref()).await?;
    Ok(Json(Recovery { status: RecoveryStatus { open } }))
}

/// The last resort, for an owner who forgot the admin password: a factory reset without it, from the
/// one device alone with the router soon after it started (see `GET /system/recovery`). It erases
/// what a factory reset with the password erases, and the box powers off once it is done. It
/// answers before sign-in.
#[utoipa::path(
    post,
    path = "/system/recovery/factory-reset",
    tag = "system",
    responses(
        (status = 202, description = "The factory reset is under way; the box powers off once it is done"),
        (status = 422, description = "The recovery isn't open to this device (`not_alone`)", body = ApiError)
    )
)]
async fn factory_reset_alone(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
) -> Result<StatusCode, Rejection> {
    engine.factory_reset_alone(caller.device.as_ref()).await?;
    Ok(StatusCode::ACCEPTED)
}
