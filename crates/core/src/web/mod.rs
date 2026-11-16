//! The web server: what browsers and other clients reach.
//!
//! - **HTTPS**, with the appliance's own [`certificate`]: the REST API under `/api/v1`, its live
//!   updates over the WebSocket, and the built web UI as static files ([`ui`]). Everything a
//!   client can do is here, so a password or a session cookie never travels in plain text.
//! - **Plain HTTP**: only the [`doorway`]. Whatever host or path a request asks for, it gets the
//!   one page that sends the browser on to HTTPS.

pub mod certificate;
mod doorway;
mod ui;

use std::{path::PathBuf, sync::Arc};

use axum_server::tls_rustls::RustlsConfig;
use certificate::Certificate;

use crate::{api, engine::Engine};

/// Serves HTTPS on `https` and the doorway on `http`, until either listener fails. `ui` is the
/// directory of the built web UI (`pnpm --dir web build` leaves it in `web/dist`).
pub async fn serve(
    engine: Arc<Engine>,
    https: std::net::TcpListener,
    http: std::net::TcpListener,
    certificate: Certificate,
    ui: PathBuf,
) -> std::io::Result<()> {
    let doorway = doorway::router(https.local_addr()?.port());
    let app = api::router(engine).merge(ui::router(&ui));

    https.set_nonblocking(true)?;
    http.set_nonblocking(true)?;
    // axum-server does the TLS handshakes, each in a task of its own, so a slow client can't hold
    // up the others; axum alone serves plain HTTP only.
    let secure = axum_server::from_tcp_rustls(https, RustlsConfig::from_config(certificate.tls()))
        .serve(app.into_make_service());
    let plain = axum::serve(tokio::net::TcpListener::from_std(http)?, doorway);
    tokio::select! {
        served = secure => served,
        served = plain => served,
    }
}
