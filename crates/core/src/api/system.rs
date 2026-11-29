//! `/api/v1/system`: the appliance itself, so far the installed firmware's version.

use std::sync::Arc;

use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::Json;
use crate::{engine::Engine, resources::System};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_system))
}

/// Read what the appliance knows about itself: the installed firmware's version. Whether an update
/// exists is not known yet; it needs signed release metadata, which comes later.
#[utoipa::path(get, path = "/system", tag = "system", responses((status = 200, body = System)))]
async fn get_system() -> Json<System> {
    Json(System::installed())
}
