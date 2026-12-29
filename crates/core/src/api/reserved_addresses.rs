//! `/api/v1/reserved-addresses`: the addresses the DHCP server keeps for one device each.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, ReservedAddress},
    state::ReservedAddressSpecPatch,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_reserved_addresses)).routes(routes!(
        get_reserved_address,
        reserve_address,
        release_address
    ))
}

/// Every reserved address.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ReservedAddressList {
    pub items: Vec<ReservedAddress>,
}

/// An address to reserve.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReservedAddressUpdate {
    pub spec: ReservedAddressSpecPatch,
}

/// List the reserved addresses, lowest first.
#[utoipa::path(get, path = "/reserved-addresses", tag = "reserved_addresses", responses((status = 200, body = ReservedAddressList)))]
async fn list_reserved_addresses(State(engine): State<Arc<Engine>>) -> Result<Json<ReservedAddressList>, Rejection> {
    Ok(Json(ReservedAddressList { items: engine.reserved_addresses()? }))
}

/// Read the address reserved for one hardware address.
#[utoipa::path(
    get,
    path = "/reserved-addresses/{id}",
    tag = "reserved_addresses",
    params(("id" = String, Path, description = "The device's hardware address, such as `02:00:00:00:00:01`")),
    responses((status = 200, body = ReservedAddress), (status = 404, body = ApiError))
)]
async fn get_reserved_address(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
) -> Result<Json<ReservedAddress>, Rejection> {
    Ok(Json(engine.reserved_address(&id)?))
}

/// Reserve an address for a device, or change the one reserved for it. From now on the DHCP server
/// gives it to that device and to nobody else; whoever holds another address, or this one without it
/// being theirs, changes when it next renews, within minutes. The device may be offline, or one the
/// router has never seen: that one goes into the access group whose subnet the address is in when it
/// turns up, under the `name` given here.
#[utoipa::path(
    put,
    path = "/reserved-addresses/{id}",
    tag = "reserved_addresses",
    params(("id" = String, Path, description = "The device's hardware address, such as `02:00:00:00:00:01`, in either case, with colons, dashes or nothing between its bytes")),
    request_body = ReservedAddressUpdate,
    responses(
        (status = 200, description = "The reserved address", body = ReservedAddress),
        (status = 409, description = "The router isn't activated yet (`not_activated`)", body = ApiError),
        (status = 422, description = "It can't be reserved: what is written is no hardware address (`invalid_hardware_address`) or no IPv4 address (`invalid_address`), the hardware address is a switch's or an access point's (`not_a_device`), the address is in no access group's subnet (`no_such_subnet`), is the router's own, the network's or the broadcast address (`address_not_free`), is reserved for another device (`address_reserved`), or is in the subnet of another access group than the device is in (`other_group`)", body = ApiError)
    )
)]
async fn reserve_address(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<ReservedAddressUpdate>,
) -> Result<Json<ReservedAddress>, Rejection> {
    Ok(Json(engine.reserve_address(&id, &update.spec, by.map(|Extension(author)| author)).await?))
}

/// Reserve no address for this hardware address any longer. Its device stays in its access
/// group, and may keep the address for as long as it goes on renewing it.
#[utoipa::path(
    delete,
    path = "/reserved-addresses/{id}",
    tag = "reserved_addresses",
    params(("id" = String, Path, description = "The device's hardware address, such as `02:00:00:00:00:01`")),
    responses((status = 204, description = "No longer reserved"), (status = 404, body = ApiError))
)]
async fn release_address(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    engine.release_address(&id, by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::NO_CONTENT)
}
