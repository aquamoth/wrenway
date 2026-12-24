//! The web server: what browsers and other clients reach.
//!
//! - **HTTPS**, with the appliance's own [`certificate`]: the REST API under `/api/v1`, its live
//!   updates over the WebSocket, and the built web UI as static files ([`ui`]). Everything a
//!   client can do is here, so a password or a session cookie never travels in plain text.
//! - **Plain HTTP**: only the [`doorway`]. A request for the appliance's own name gets the one page
//!   that sends the browser on to HTTPS, whatever its path; a request for any other host is
//!   redirected to that page, so a captive device's system sees a captive portal.
//!
//! On the appliance systemd opens both ports and passes them to the core ([`systemd`]); in
//! development the core binds its own.

pub mod certificate;
mod doorway;
#[cfg(windows)]
mod owner_only;
pub mod systemd;
mod ui;

use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use axum::{Extension, middleware::AddExtension};
use axum_server::{accept::Accept, tls_rustls::RustlsConfig};
use certificate::Certificate;
use tokio::net::TcpStream;
use tower::Layer;

use crate::{api, engine::Engine};

/// The most requests a client may have open on one connection (HTTP/2). A browser waits with the rest.
const REQUESTS_AT_ONCE: u32 = 32;

/// The two ports the web server answers on, already bound, so the caller knows their addresses
/// (a test binds port 0 and reads which port it got), or passed by systemd ([`systemd::listeners`]).
pub struct Listeners {
    /// HTTPS: the web UI, the REST API and its live updates.
    pub https: std::net::TcpListener,
    /// Plain HTTP: the doorway.
    pub http: std::net::TcpListener,
}

/// Serves HTTPS and the doorway, until either listener fails. `ui` is the directory of the
/// built web UI (`pnpm --dir web build` leaves it in `web/dist`).
pub async fn serve(
    engine: Arc<Engine>,
    Listeners { https, http }: Listeners,
    certificate: Certificate,
    ui: PathBuf,
) -> std::io::Result<()> {
    let doorway = doorway::router(engine.clone(), http.local_addr()?.port(), https.local_addr()?.port());
    let app = api::router(engine).merge(ui::router(&ui));

    // Tokio waits for connections without blocking a thread, so it needs the listeners in
    // non-blocking mode; a listener the standard library bound starts out blocking.
    https.set_nonblocking(true)?;
    http.set_nonblocking(true)?;
    // axum-server does the TLS handshakes, each in a task of its own, so a slow client can't hold
    // up the others; axum alone serves plain HTTP only.
    let mut secure = axum_server::from_tcp_rustls(https, RustlsConfig::from_config(certificate.tls()));
    // The firewall limits the connections from outside; what each may hold is limited here.
    secure.http_builder().http2().max_concurrent_streams(REQUESTS_AT_ONCE);
    let secure = secure
        // And the appliance's own end of each, which tells which of its addresses a browser came by.
        .map(|tls| tls.acceptor(WithLocalAddress))
        // Each connection's address goes with its requests: it is how the API tells which device a
        // request comes from (`api::caller`).
        .serve(app.into_make_service_with_connect_info::<SocketAddr>());
    let plain = axum::serve(
        tokio::net::TcpListener::from_std(http)?,
        doorway.into_make_service_with_connect_info::<doorway::FromTheBox>(),
    );
    tokio::select! {
        served = secure => served,
        served = plain => served,
    }
}

/// Puts the address each connection was made to on every request over it ([`api::LocalAddress`]),
/// before the TLS handshake: which of the appliance's addresses a browser came by (#320).
#[derive(Debug, Clone, Copy)]
struct WithLocalAddress;

impl<S> Accept<TcpStream, S> for WithLocalAddress {
    type Stream = TcpStream;
    type Service = AddExtension<S, api::LocalAddress>;
    type Future = std::future::Ready<std::io::Result<(TcpStream, Self::Service)>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let local = stream.local_addr().map(|address| Extension(api::LocalAddress(address)).layer(service));
        std::future::ready(local.map(|service| (stream, service)))
    }
}
