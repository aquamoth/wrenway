//! `/api/v1/groups`: the access groups.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Path, Query, Rejection},
};
use crate::{
    engine::Engine,
    resources::{Author, Group},
    state::{GroupId, GroupSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_groups, create_group)).routes(routes!(
        get_group,
        update_group,
        delete_group
    ))
}

/// Every access group.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GroupList {
    pub items: Vec<Group>,
}

/// A new access group of the owner's own: its `spec`, which needs a name, and may give anything else a
/// change to a group may (what it may connect to, its subnet and VLAN ID, a pause, its icon). What it leaves
/// out: it may connect to the internet but to no other group nor to the management, it isn't paused, and the
/// appliance picks its subnet and VLAN ID.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewGroup {
    pub spec: GroupSpecPatch,
}

/// Where a deleted access group's devices go.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeleteGroupQuery {
    /// The access group its devices move to, by its id: Untrusted unless given.
    #[param(value_type = Option<String>, example = "untrusted")]
    pub devices_to: Option<String>,
}

/// A change to an access group: the fields of its `spec` to change. Fields left out stay as they
/// are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupUpdate {
    pub spec: GroupSpecPatch,
}

/// List the access groups, in the order they are offered: Home, the groups the owner created in the
/// order they were made, Visitors, Untrusted and the Black hole.
#[utoipa::path(get, path = "/groups", tag = "groups", responses((status = 200, body = GroupList)))]
async fn list_groups(State(engine): State<Arc<Engine>>) -> Result<Json<GroupList>, Rejection> {
    Ok(Json(GroupList { items: engine.groups()? }))
}

/// Create an access group of the owner's own. It gets an id of the appliance's own (`1`, `2`, … in
/// the order groups are made, never one a deleted group had), and a group subnet and VLAN ID picked
/// as for any group, unless the request gives them. Its devices reach each other and the internet,
/// with no throttle, and other groups and the appliance's management only as its spec allows. Home may
/// connect to it (`reaches`) from the start.
/// It applies at once, and every live subscriber hears it.
#[utoipa::path(
    post,
    path = "/groups",
    tag = "groups",
    request_body = NewGroup,
    responses(
        (status = 201, description = "The access group, created", body = Group),
        (status = 422, description = "It can't be made, such as one with no name or an empty one (`invalid_name`), the name of another group (`name_taken`), a group in `reaches` that doesn't exist (`no_such_group`) or is the Black hole (`black_hole`), or a subnet or VLAN ID that can't be its own (`invalid_subnet`, `subnet_taken`, `invalid_vlan`, `vlan_taken`)", body = ApiError)
    )
)]
async fn create_group(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(new): Json<NewGroup>,
) -> Result<(StatusCode, Json<Group>), Rejection> {
    let group = engine.create_group(&new.spec, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::CREATED, Json(group)))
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

/// Change what people set for an access group, such as its name, what it may connect to, or its subnet
/// and VLAN ID. It applies at once, and every live subscriber hears the group as it is now. What it may no
/// longer connect to is cut off at once, open connections included. Visitors and Untrusted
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
        (status = 422, description = "The change can't be made, such as an empty name, a new name for a group that keeps its own, the name of another group (`name_taken`), a pause of the group the device the request comes from is in (`cuts_your_own_access`), a group in `reaches` that doesn't exist (`no_such_group`) or is the Black hole, or anything the Black hole may connect to (`black_hole`), the management access of the last group that has it (`last_management`), a subnet that isn't private or written as `192.168.42.0/24` (`invalid_subnet`) or that overlaps the LAN subnet, another group's or a network upstream (`subnet_taken`) or has no room for an address reserved in the one it has (`no_room_for_reserved`), VLAN 1 or one out of range (`invalid_vlan`), another group's VLAN (`vlan_taken`), or an icon not named as one (`invalid_icon`)", body = ApiError)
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
    Ok(Json(engine.update_group(&GroupId(id), &update.spec, by, caller.by_address.as_ref()).await?))
}

/// Delete an access group the owner created. Its devices move to `devices_to` (Untrusted unless
/// given) in the same change, and its schedules lose it: a schedule that covered no other group is
/// deleted with it, as are the addresses reserved in its subnet. A built-in group (`status.built_in`) can't be deleted. A rollback brings it back,
/// with its devices and schedules.
#[utoipa::path(
    delete,
    path = "/groups/{id}",
    tag = "groups",
    params(("id" = String, Path, description = "The access group's id, such as `1`"), DeleteGroupQuery),
    responses(
        (status = 204, description = "Deleted"),
        (status = 404, body = ApiError),
        (status = 422, description = "It can't be deleted: it is built in (`built_in`), `devices_to` names no group (`no_such_group`) or this one (`same_group`), or the device the request comes from would move where it no longer reaches the appliance (`cuts_your_own_access`)", body = ApiError)
    )
)]
async fn delete_group(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    Query(query): Query<DeleteGroupQuery>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    let devices_to = query.devices_to.map_or_else(GroupId::untrusted, GroupId);
    let by = by.map(|Extension(author)| author);
    engine.delete_group(&GroupId(id), &devices_to, by, caller.by_address.as_ref()).await?;
    Ok(StatusCode::NO_CONTENT)
}
