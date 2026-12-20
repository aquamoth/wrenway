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
    OpenApiRouter::new()
        .routes(routes!(list_devices))
        .routes(routes!(get_device, update_device, forget_device))
        .routes(routes!(merge_device))
        .routes(routes!(split_device))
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

/// Which device is one machine with this one (#287).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceMerge {
    /// The other device, by its id.
    #[schema(example = "2")]
    pub with: String,
}

/// Which hardware address of a device is not this machine (#287).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSplit {
    /// One of the device's hardware addresses that came with a device merged into it.
    #[schema(example = "02:00:00:00:00:05")]
    pub hardware_address: String,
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
    let device = engine.update_device(&DeviceId(id), &update.spec, by, caller.by_address.as_ref()).await?;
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
    engine.forget_device(&DeviceId(id), by, caller.by_address.as_ref()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Say this device and another are one machine (#287): the one the appliance knew first keeps its
/// name, access group, icon and everything else set for it, whichever is named in the path, and the
/// other's hardware addresses become its own, each placed in its access group. What was set for the
/// other goes, and it is listed nowhere of its own. It is a revision like any change, so a rollback to
/// before it has both back as they were. Nothing merges two devices by itself, not even by their
/// names.
#[utoipa::path(
    post,
    path = "/devices/{id}/merge",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id")),
    request_body = DeviceMerge,
    responses(
        (status = 200, description = "The machine: the device the appliance knew first, with every hardware address of both", body = Device),
        (status = 404, description = "Either device doesn't exist, or was merged into another already", body = ApiError),
        (status = 422, description = "It names the device itself (`same_device`), or the machine's access group would cut off the device the request comes from (`cuts_your_own_access`)", body = ApiError)
    )
)]
async fn merge_device(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(merge): Json<DeviceMerge>,
) -> Result<Json<Device>, Rejection> {
    let by = by.map(|Extension(author)| author);
    let device = engine.merge_devices(&DeviceId(id), &DeviceId(merge.with), by, caller.by_address.as_ref()).await?;
    Ok(Json(caller.mark(device)))
}

/// Say a hardware address of this device is not this machine (#287): the device it came with when
/// it was merged into this one is a device of its own again, with nothing set for it, in Home before
/// Activate and in Untrusted from Activate on. It is a revision like any change.
#[utoipa::path(
    post,
    path = "/devices/{id}/split",
    tag = "devices",
    params(("id" = String, Path, description = "The device's id")),
    request_body = DeviceSplit,
    responses(
        (status = 201, description = "The device split off", body = Device),
        (status = 404, body = ApiError),
        (status = 422, description = "The device has no such hardware address (`no_such_hardware_address`), it is the one the appliance first knew the device by (`own_hardware_address`), or splitting it off would cut off the device the request comes from (`cuts_your_own_access`)", body = ApiError)
    )
)]
async fn split_device(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(split): Json<DeviceSplit>,
) -> Result<(StatusCode, Json<Device>), Rejection> {
    let by = by.map(|Extension(author)| author);
    let device = engine.split_device(&DeviceId(id), &split.hardware_address, by, caller.by_address.as_ref()).await?;
    Ok((StatusCode::CREATED, Json(caller.mark(device))))
}
