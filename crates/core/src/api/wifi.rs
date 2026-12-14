//! `/api/v1/wifi`: the household's Wi-Fi, its name and its password.

use std::sync::Arc;

use axum::{Extension, extract::State};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Rejection};
use crate::{
    changeset::no_wifi,
    engine::Engine,
    resources::{Author, Wifi},
    state::{WifiSpec, WifiSpecPatch},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_wifi, update_wifi)).routes(routes!(suggestion))
}

/// A change to the Wi-Fi: the fields of its `spec` to change. Fields left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WifiUpdate {
    pub spec: WifiSpecPatch,
}

/// Read the household's Wi-Fi: its name and its password, to share them, and the access points that
/// serve it. A built-in radio or a trusted access point outside the Black hole brings it in
/// with a suggested name and password. Once it is in, it stays.
#[utoipa::path(
    get,
    path = "/wifi",
    tag = "wifi",
    responses(
        (status = 200, body = Wifi),
        (status = 404, description = "There is no Wi-Fi to configure yet (`no_wifi`)", body = ApiError)
    )
)]
async fn get_wifi(State(engine): State<Arc<Engine>>) -> Result<Json<Wifi>, Rejection> {
    Ok(Json(engine.wifi()?.ok_or_else(no_wifi)?))
}

/// Change the household's Wi-Fi: its name, its password, or both. Live subscribers hear the saved settings.
/// Managed radios start broadcasting them at activation. Later changes apply to reachable radios
/// immediately and open or join the 90-second confirm window. Offline radios catch up on return.
/// A signed-in client must confirm it from management or it reverts. Update manually managed
/// access points separately.
#[utoipa::path(
    patch,
    path = "/wifi",
    tag = "wifi",
    request_body = WifiUpdate,
    responses(
        (status = 200, description = "The Wi-Fi, changed", body = Wifi),
        (status = 404, description = "There is no Wi-Fi to configure yet (`no_wifi`)", body = ApiError),
        (status = 422, description = "The change can't be made: a name that isn't 1 to 32 bytes (`invalid_wifi_name`), or a password that isn't 8 to 63 printable ASCII characters (`invalid_wifi_password`)", body = ApiError)
    )
)]
async fn update_wifi(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(update): Json<WifiUpdate>,
) -> Result<Json<Wifi>, Rejection> {
    Ok(Json(engine.update_wifi(&update.spec, by.map(|Extension(author)| author)).await?))
}

/// A fresh suggestion of a name and a password, each new with every request, for a client that offers
/// another one: nothing is saved until it is sent back with `PATCH /wifi`.
#[utoipa::path(get, path = "/wifi/suggestion", tag = "wifi", responses((status = 200, body = WifiSpec)))]
async fn suggestion() -> Json<WifiSpec> {
    Json(WifiSpec::suggested())
}
