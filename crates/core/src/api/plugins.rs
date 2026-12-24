//! `/api/v1/plugins`: the plugins (`docs/design/plugins.md`): those the owner installed and those on
//! offer, how each is, and its settings.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    plugins::Offers,
    resources::{Author, Plugin},
    state::{PluginSpecPatch, plugin_id},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(list_plugins))
        .routes(routes!(check_plugins))
        .routes(routes!(get_plugin, configure_plugin, remove_plugin))
        .routes(routes!(install_plugin))
        .routes(routes!(update_plugin))
}

/// Every plugin.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PluginList {
    /// The installed ones by name, then those on offer by name.
    pub items: Vec<Plugin>,
    /// Whether the router has the list of those on offer.
    pub offers: Offers,
}

/// A change to a plugin: the settings to change. Settings left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginUpdate {
    pub spec: PluginSpecPatch,
}

fn list(engine: &Engine) -> Result<Json<PluginList>, Rejection> {
    Ok(Json(PluginList { items: engine.plugins()?, offers: engine.plugin_offers() }))
}

/// List the plugins: the installed ones, then those on offer. It lists what the router knows and fetches
/// nothing; `POST /plugins/check` does.
#[utoipa::path(get, path = "/plugins", tag = "plugins", responses((status = 200, body = PluginList)))]
async fn list_plugins(State(engine): State<Arc<Engine>>) -> Result<Json<PluginList>, Rejection> {
    list(&engine)
}

/// Fetch the list of what is on offer, as a page does when it opens. It answers with every plugin once
/// the list came, or couldn't be had (`offers: unreachable`), or after five seconds with what the router
/// has by then (`offers: checking`), and a subscriber to `plugins` and `plugin_offers` hears the rest.
#[utoipa::path(
    post,
    path = "/plugins/check",
    tag = "plugins",
    responses(
        (status = 200, body = PluginList),
        (status = 409, description = "The router takes no plugins: it isn't set up (`not_activated`), runs from the install stick (`live`), or is a small box (`no_plugins`)", body = ApiError)
    )
)]
async fn check_plugins(State(engine): State<Arc<Engine>>) -> Result<Json<PluginList>, Rejection> {
    engine.check_plugins().await?;
    list(&engine)
}

/// Read one plugin, installed or on offer.
#[utoipa::path(
    get,
    path = "/plugins/{id}",
    tag = "plugins",
    params(("id" = String, Path, description = "The plugin's id")),
    responses((status = 200, body = Plugin), (status = 404, body = ApiError))
)]
async fn get_plugin(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Plugin>, Rejection> {
    Ok(Json(engine.plugin(&plugin_id(&id)?)?))
}

/// Install a plugin, in the newest version that fits. It is a change like any other, in the history; the
/// router then fetches, unpacks and starts it by itself, and `status.stage` says how far it is, which a
/// subscriber to `plugins` hears. One that is installed already stays so, and
/// what couldn't be fetched or used (`refused`) is tried again.
#[utoipa::path(
    post,
    path = "/plugins/{id}/install",
    tag = "plugins",
    params(("id" = String, Path, description = "The plugin's id")),
    responses(
        (status = 202, description = "The plugin, being installed", body = Plugin),
        (status = 403, description = "Only the root account may install plugins (`root_only`)", body = ApiError),
        (status = 404, description = "It isn't on offer (`no_such_plugin`)", body = ApiError),
        (status = 409, description = "It can't be installed now: the router isn't set up (`not_activated`), \
            runs from the install stick (`live`), is a small box (`no_plugins`), or has Wrenway itself on trial (`on_trial`); the list of \
            what is on offer didn't come yet (`no_list`); no version fits this Wrenway \
            (`needs_newer_wrenway`); or there isn't enough memory for it beside the other plugins (`no_memory`), or \
            disk (`no_room`)", body = ApiError)
    )
)]
async fn install_plugin(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<(StatusCode, Json<Plugin>), Rejection> {
    let plugin = engine.install_plugin(&plugin_id(&id)?, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::ACCEPTED, Json(plugin)))
}

/// Update a plugin to the version `status.update` offers. It is fetched, and then on trial for a minute:
/// if it doesn't start, stops or doesn't answer, the version before runs again, `status.failed` names the
/// one that failed, and only a newer one is offered from then on. An update that ends before its version
/// ran (its file was damaged on the way, or the router failed at it) is still offered, and `status.failed`
/// says nothing of it. It is no change of the configuration, so it isn't in the history. While an update is
/// under way, nothing changes.
#[utoipa::path(
    post,
    path = "/plugins/{id}/update",
    tag = "plugins",
    params(("id" = String, Path, description = "The plugin's id")),
    responses(
        (status = 202, description = "The plugin, being updated", body = Plugin),
        (status = 403, description = "Only the root account may update plugins (`root_only`)", body = ApiError),
        (status = 404, body = ApiError),
        (status = 409, description = "It can't be updated: it isn't installed (`not_installed`), there is no \
            newer version (`no_update`), Wrenway itself is on trial (`on_trial`), or it needs more memory \
            (`no_memory`) or disk (`no_room`) than there is", body = ApiError)
    )
)]
async fn update_plugin(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<(StatusCode, Json<Plugin>), Rejection> {
    let plugin = engine.upgrade_plugin(&plugin_id(&id)?, by.map(|Extension(author)| author))?;
    Ok((StatusCode::ACCEPTED, Json(plugin)))
}

/// Change settings of a plugin. It is sent them at once.
#[utoipa::path(
    patch,
    path = "/plugins/{id}",
    tag = "plugins",
    params(("id" = String, Path, description = "The plugin's id")),
    request_body = PluginUpdate,
    responses(
        (status = 200, description = "The plugin, changed", body = Plugin),
        (status = 404, body = ApiError),
        (status = 409, description = "It isn't installed (`not_installed`)", body = ApiError),
        (status = 422, description = "It has no such setting (`no_such_setting`), the value isn't of its kind \
            (`invalid_setting`), or there is no such access group (`no_such_group`)", body = ApiError)
    )
)]
async fn configure_plugin(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<PluginUpdate>,
) -> Result<Json<Plugin>, Rejection> {
    let by = by.map(|Extension(author)| author);
    Ok(Json(engine.update_plugin(&plugin_id(&id)?, &update.spec, by).await?))
}

/// Remove a plugin. It stops at once, and its data is erased, once no confirm window is open and Wrenway
/// itself isn't on trial; its settings stay in the history. Installed again before that, or brought back by
/// a rollback, it has its data still.
#[utoipa::path(
    delete,
    path = "/plugins/{id}",
    tag = "plugins",
    params(("id" = String, Path, description = "The plugin's id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 403, description = "Only the root account may remove plugins (`root_only`)", body = ApiError),
        (status = 404, body = ApiError),
        (status = 409, description = "It isn't installed (`not_installed`)", body = ApiError)
    )
)]
async fn remove_plugin(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    engine.remove_plugin(&plugin_id(&id)?, by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::NO_CONTENT)
}
