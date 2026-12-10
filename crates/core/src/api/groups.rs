//! `/api/v1/groups`: the access groups.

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
    resources::{Author, Group},
    state::{GroupId, GroupSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_groups)).routes(routes!(get_group, update_group, delete_group))
}

/// Every access group.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GroupList {
    pub items: Vec<Group>,
}

/// A change to an access group: the fields of its `spec` to change. Fields left out stay as they
/// are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupUpdate {
    pub spec: GroupSpecPatch,
}

/// List the access groups, in the order they are offered: the built-in ones are Home, Visitors,
/// Untrusted and the Black hole.
#[utoipa::path(get, path = "/groups", tag = "groups", responses((status = 200, body = GroupList)))]
async fn list_groups(State(engine): State<Arc<Engine>>) -> Result<Json<GroupList>, Rejection> {
    Ok(Json(GroupList { items: engine.groups()? }))
}

/// Read one access group.
#[utoipa::path(
    get,
    path = "/groups/{id}",
    tag = "groups",
    params(("id" = String, Path, description = "The access group's id, such as `home`")),
    responses((status = 200, body = Group), (status = 404, body = ApiError))
)]
async fn get_group(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Group>, Rejection> {
    Ok(Json(engine.group(&GroupId(id))?))
}

/// Change what people set for an access group, such as its name, or its subnet and VLAN ID. It
/// applies at once, and every live subscriber hears the group as it is now. Visitors and Untrusted
/// keep their names (`status.fixed`): for them only the name they have is taken. A new subnet moves
/// the group's devices to it: a device alone on one of the box's ports at once, any other at its next
/// renewal.
#[utoipa::path(
    patch,
    path = "/groups/{id}",
    tag = "groups",
    params(("id" = String, Path, description = "The access group's id, such as `home`")),
    request_body = GroupUpdate,
    responses(
        (status = 200, description = "The access group, changed", body = Group),
        (status = 404, body = ApiError),
        (status = 422, description = "The change can't be made, such as an empty name, a new name for a group that keeps its own, a pause of the group the device the request comes from is in (`cuts_your_own_access`), a subnet that isn't private or written as `192.168.42.0/24` (`invalid_subnet`) or that overlaps the LAN subnet, another group's or a network upstream (`subnet_taken`), VLAN 1 or one out of range (`invalid_vlan`), another group's VLAN (`vlan_taken`), or an icon not named as one (`invalid_icon`)", body = ApiError)
    )
)]
async fn update_group(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<GroupUpdate>,
) -> Result<Json<Group>, Rejection> {
    let by = by.map(|Extension(author)| author);
    Ok(Json(engine.update_group(&GroupId(id), &update.spec, by, caller.device.as_ref()).await?))
}

/// Delete an access group. A built-in group (`status.built_in`) can't be deleted, and so far every
/// group is built in, so this is always refused: groups of an owner's own come in a later build.
#[utoipa::path(
    delete,
    path = "/groups/{id}",
    tag = "groups",
    params(("id" = String, Path, description = "The access group's id, such as `home`")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 404, body = ApiError),
        (status = 422, description = "A built-in group can't be deleted", body = ApiError)
    )
)]
async fn delete_group(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<StatusCode, Rejection> {
    engine.delete_group(&GroupId(id))?;
    Ok(StatusCode::NO_CONTENT)
}
