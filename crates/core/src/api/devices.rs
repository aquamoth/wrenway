//! `/api/v1/devices`: the household's devices.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Path, Rejection},
};
use crate::{
    engine::Engine,
    resources::{Author, Device},
    state::{DeviceId, DeviceSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_devices)).routes(routes!(get_device, update_device, forget_device))
}

/// Every device the appliance has seen.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DeviceList {
    pub items: Vec<Device>,
}

/// A change to a device: the fields of its `spec` to change. Fields left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceUpdate {
    pub spec: DeviceSpecPatch,
}

/// List the devices, in the order the appliance first saw them.
#[utoipa::path(get, path = "/devices", tag = "devices", responses((status = 200, body = DeviceList)))]
async fn list_devices(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<DeviceList>, Rejection> {
    let items = engine.devices()?.into_iter().map(|d| caller.mark(d)).collect();
    Ok(Json(DeviceList { items }))
}

/// Read one device.
#[utoipa::path(
    get,
    path = "/devices/{id}",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id")),
    responses((status = 200, body = Device), (status = 404, body = ApiError))
)]
async fn get_device(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<Device>, Rejection> {
    Ok(Json(caller.mark(engine.device(&DeviceId(id))?)))
}

/// Change what people set for a device, such as its name. It applies at once, and every live
/// subscriber hears the device as it is now.
#[utoipa::path(
    patch,
    path = "/devices/{id}",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id")),
    request_body = DeviceUpdate,
    responses(
        (status = 200, description = "The device, changed", body = Device),
        (status = 404, body = ApiError),
        (status = 422, description = "The change can't be made, such as an empty name, an icon not named as one (`invalid_icon`), or it would pause or move the device the request comes from (`cuts_your_own_access`)", body = ApiError)
    )
)]
async fn update_device(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<DeviceUpdate>,
) -> Result<Json<Device>, Rejection> {
    let by = by.map(|Extension(author)| author);
    let device = engine.update_device(&DeviceId(id), &update.spec, by, caller.device.as_ref()).await?;
    Ok(Json(caller.mark(device)))
}

/// Forget a device that is gone for good: everything set for it goes (its name, its access group, a
/// pause), and it is listed nowhere. It is a revision like any change, so a rollback to before it
/// brings the device back as it was. Should the device connect again, it is a new device, in
/// Untrusted: at once, when the appliance sees it on the network now.
#[utoipa::path(
    delete,
    path = "/devices/{id}",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id")),
    responses(
        (status = 204, description = "Forgotten"),
        (status = 404, body = ApiError),
        (status = 422, description = "It is the device the request comes from (`cuts_your_own_access`)", body = ApiError)
    )
)]
async fn forget_device(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    let by = by.map(|Extension(author)| author);
    engine.forget_device(&DeviceId(id), by, caller.device.as_ref()).await?;
    Ok(StatusCode::NO_CONTENT)
}
