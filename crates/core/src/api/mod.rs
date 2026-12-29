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
//! **Who may call it** is decided in one place, [`session::guard`], a layer on every route in
//! [`router`]: a write needs the anti-forgery header, and once the admin password exists every
//! request needs a session, except the few that setup must answer before sign-in, which that
//! module lists. A new route is guarded without doing anything.
//!
//! **A write that arrives after its deadline** is refused in [`deadline::refuse_late`], the outermost
//! layer, so a client that gave a request up can be sure it never acts later.
//!
//! **Which device a request comes from** is told in one place too, [`caller::resolve`], another
//! layer on every route: by the source address of the connection alone. A handler takes it as
//! `Extension(caller): Extension<Caller>`; every device that goes out to a
//! client is marked for it (`Caller::mark`), saying whether it is theirs. The server must hand on each connection's address
//! (`into_make_service_with_connect_info::<SocketAddr>()`), as [`crate::web::serve`] does.

mod accounts;
mod anomalies;
mod caller;
mod changesets;
mod deadline;
mod devices;
mod error;
pub mod events;
mod floor_plans;
mod groups;
mod icons;
mod infrastructure;
mod jobs;
mod links;
mod open_door;
mod plugins;
mod reserved_addresses;
mod revisions;
mod schedules;
mod session;
mod setup;
mod sign_ins;
mod sites;
mod speed_tests;
mod system;
mod traffic;
mod wans;
mod wifi;

use std::sync::Arc;

use axum::{Json, middleware, routing::get};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

pub use caller::LocalAddress;
pub use error::ApiError;

use crate::engine::Engine;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Wrenway",
        version = "1",
        description = "The REST API of a Wrenway appliance. Every resource has a `spec` that \
            clients write and a `status` that only the appliance writes. Live updates arrive over \
            the WebSocket at `/api/v1/events`: send a `ClientMessage`, receive `ServerMessage`s. \
            As it opens, and every two seconds from then on, the socket also sends a heartbeat, \
            `{\"topic\": \"heartbeat\", \"now\": …}`, whatever it is subscribed to: a client that \
            hears nothing for about five seconds has lost the appliance, even when the socket seems \
            open, and should open a new one.\n\n\
            A write may carry a deadline, the `Wrenway-Deadline` header, in milliseconds on the \
            core's clock, which each heartbeat's `now` reads: a stopwatch since the core started, \
            not a time of day. A write that arrives after its deadline is refused with 412 \
            `too_late`, and nothing is done, so a client that gave a request up can be sure it \
            never acts later. The client keeps the difference between `now` and its own clock, so \
            the two clocks never have to agree. A write without the header is taken whenever it \
            arrives.\n\n\
            Every write (`POST`, `PATCH`, `DELETE`) carries the `anti_forgery` header, or it is \
            refused with 403. Until the admin password is saved, nothing else is needed. Once it \
            is, every request and every live subscription needs the `session` cookie, or it is \
            refused with 401 `not_signed_in`; only signing in needs none. Saving the password and \
            signing in set the cookie, and every answer to a signed-in request sets it again."
    ),
    components(schemas(events::ClientMessage, events::ServerMessage)),
    modifiers(&Security)
)]
struct ApiDoc;

/// The session cookie and the anti-forgery header, named in the OpenAPI document for clients.
struct Security;

impl utoipa::Modify for Security {
    fn modify(&self, document: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
        let components = document.components.get_or_insert_with(Default::default);
        let cookie = ApiKeyValue::with_description(
            session::COOKIE,
            "The session: HttpOnly, Secure and SameSite=Strict, set by saving the admin password or signing in.",
        );
        components.add_security_scheme("session", SecurityScheme::ApiKey(ApiKey::Cookie(cookie)));
        let header =
            ApiKeyValue::with_description(session::ANTI_FORGERY, "On every write, with any value, such as `1`.");
        components.add_security_scheme("anti_forgery", SecurityScheme::ApiKey(ApiKey::Header(header)));
    }
}

/// Every route under `/api/v1`, with its part of the OpenAPI document.
fn v1() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .merge(setup::routes())
        .merge(accounts::routes())
        .merge(devices::routes())
        .merge(groups::routes())
        .merge(icons::routes())
        .merge(system::routes())
        .merge(wans::routes())
        .merge(revisions::routes())
        .merge(changesets::routes())
        .merge(reserved_addresses::routes())
        .merge(schedules::routes())
        .merge(infrastructure::routes())
        .merge(links::routes())
        .merge(anomalies::routes())
        .merge(jobs::routes())
        .merge(plugins::routes())
        .merge(wifi::routes())
        .merge(traffic::routes())
        .merge(sites::routes())
        .merge(floor_plans::routes())
        .merge(speed_tests::routes())
        .merge(open_door::routes())
        .merge(events::routes())
        // One count for all that takes the admin password.
        .layer(axum::Extension(Arc::new(sign_ins::SignIns::default())))
}

fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::with_openapi(ApiDoc::openapi()).nest("/api/v1", v1())
}

/// The OpenAPI document, generated from the code.
pub fn openapi() -> utoipa::openapi::OpenApi {
    routes().split_for_parts().1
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
    // The core's clock starts with the API.
    deadline::now();
    let (api, _) = routes().split_for_parts();
    let document = Arc::new(openapi());
    api.route("/api/v1/openapi.json", get(move || async move { Json(document.as_ref().clone()) }))
        // Every route above, and only those: the web UI's own files need no session.
        .route_layer(middleware::from_fn_with_state(engine.clone(), session::guard))
        .route_layer(middleware::from_fn_with_state(engine.clone(), caller::resolve))
        // Outermost: a write past its deadline is refused as it arrives, before anything else.
        .route_layer(middleware::from_fn(deadline::refuse_late))
        .with_state(engine)
}
