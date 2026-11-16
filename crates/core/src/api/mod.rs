//! The REST API under `/api/v1`, and its OpenAPI document.
//!
//! One file per resource. Each declares its routes with `utoipa`'s `#[utoipa::path]` next to its
//! handlers, so the OpenAPI document is generated from the same code that serves the requests and
//! can't drift from it. The web UI's TypeScript client is generated from that document
//! (`pnpm --dir web gen:api`).
//!
//! **Adding a resource:** a file here with its handlers and a `routes()` function, merged in
//! [`v1`] below, and its message types in [`events`] if it is live.
//!
//! There is no authentication yet. Sessions and the anti-forgery header come with the admin
//! password, as a layer on the router in [`router`].

mod devices;
mod error;
pub mod events;
mod wans;

use std::sync::Arc;

use axum::{Json, routing::get};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

pub use error::ApiError;

use crate::engine::Engine;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Wrenway",
        version = "1",
        description = "The REST API of a Wrenway appliance. Every resource has a `spec` that \
            clients write and a `status` that only the appliance writes. Live updates arrive over \
            the WebSocket at `/api/v1/events`: send a `ClientMessage`, receive `ServerMessage`s."
    ),
    components(schemas(events::ClientMessage, events::ServerMessage))
)]
struct ApiDoc;

/// Every route under `/api/v1`, with its part of the OpenAPI document.
fn v1() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().merge(devices::routes()).merge(wans::routes()).merge(events::routes())
}

fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::with_openapi(ApiDoc::openapi()).nest("/api/v1", v1())
}

/// The OpenAPI document, generated from the code.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut document = routes().split_for_parts().1;
    // utoipa copies the license from Cargo.toml, and the project's license isn't decided yet.
    document.info.license = None;
    document
}

/// The OpenAPI document as the text that is served and committed for the web UI.
pub fn openapi_json() -> String {
    let mut text = openapi().to_pretty_json().expect("the OpenAPI document serialises");
    text.push('\n');
    text
}

/// The REST API's router, with its OpenAPI document at `/api/v1/openapi.json`. The web server
/// ([`crate::web`]) serves it over HTTPS only.
pub fn router(engine: Arc<Engine>) -> axum::Router {
    let (api, _) = routes().split_for_parts();
    let document = Arc::new(openapi());
    api.route("/api/v1/openapi.json", get(move || async move { Json(document.as_ref().clone()) })).with_state(engine)
}
