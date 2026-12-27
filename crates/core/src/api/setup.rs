//! `/api/v1/setup`: first boot, the wizard's place, who drives setup, and Activate.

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
    resources::{Author, Revision, Setup},
    state::SetupSpecPatch,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_setup, update_setup)).routes(routes!(take_over)).routes(routes!(activate))
}

/// A change to setup: the fields of its `spec` to change. Fields left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupUpdate {
    pub spec: SetupSpecPatch,
}

/// Read where first boot is: the wizard's step, whether the admin password is saved, whether the
/// appliance is activated, and which device drives setup.
#[utoipa::path(get, path = "/setup", tag = "setup", responses((status = 200, body = Setup)))]
async fn get_setup(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Setup>, Rejection> {
    Ok(Json(caller.mark_setup(engine.setup()?)))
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
    Extension(caller): Extension<Caller>,
    Json(update): Json<SetupUpdate>,
) -> Result<Json<Setup>, Rejection> {
    Ok(Json(caller.mark_setup(engine.update_setup(&update.spec)?)))
}

/// Take setup over: from now on the device this request comes from drives setup. One device drives
/// it at a time. Before the admin password exists anyone may take it; once it exists this needs a
/// session, so a second device signs in with the password first. The device that drove setup goes
/// back to Untrusted, loses its internet and is signed out, and its live sockets close; this one is
/// placed in Home and, once the password is saved, alone has the internet until Activate. After a
/// takeover from another device the wizard starts again at its first step, with everything saved
/// kept. Asked from the device driving setup already, nothing changes. Asked from an address the
/// appliance knows no device at yet, it waits up to 10 seconds for that device's lease (#299).
#[utoipa::path(
    post,
    path = "/setup/takeover",
    tag = "setup",
    responses(
        (status = 200, description = "Setup, driven from this device (or by nobody, from a device the appliance can't tell)", body = Setup),
        (status = 422, description = "The appliance is activated: first boot is over", body = ApiError)
    )
)]
async fn take_over(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Setup>, Rejection> {
    let caller = caller.known_soon(&engine).await?;
    Ok(Json(caller.mark_setup(engine.take_over(caller.device.as_ref()).await?)))
}

/// Activate the appliance: the end of first boot, once. It needs only the admin password, no
/// internet. From then on every device is routed as its access group says, the WAN stays
/// where it is now and no longer moves by itself, and the wizard is gone. Set the WAN's port first
/// when it is null: with none, the appliance serves only the ports its owner's devices are on until
/// it is set. It makes revision 1, so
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
