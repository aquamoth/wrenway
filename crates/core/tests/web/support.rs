//! A running web server for web tests: the real HTTPS and plain-HTTP listeners on free ports, a
//! certificate in a directory of its own, and a stand-in for the built web UI. The core behind it
//! has an in-memory store and no HAL, which these tests aren't about.

use std::{net::SocketAddr, path::Path, sync::Arc};

use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_tungstenite::WebSocketStream;
use wrenway_core::{
    engine::Engine,
    store::SqliteStore,
    web::{self, Listeners, certificate::Certificate},
};

/// The stand-in for the built web UI: what `pnpm --dir web build` leaves in `web/dist`.
pub const INDEX_HTML: &str = "<!doctype html><title>Wrenway</title><div id=\"root\"></div>";
pub const ASSET_PATH: &str = "/assets/index-1a2b3c.js";
pub const ASSET_JS: &str = "console.log('the web UI')";

pub struct TestWeb {
    _dirs: Vec<tempfile::TempDir>,
    pub https: SocketAddr,
    pub http: SocketAddr,
    certificate: String,
    server: tokio::task::JoinHandle<()>,
}

impl TestWeb {
    /// A web server with a fresh directory for its certificate.
    pub async fn start() -> Self {
        let store_dir = tempfile::tempdir().unwrap();
        let mut web = Self::start_in(store_dir.path()).await;
        web._dirs.push(store_dir);
        web
    }

    /// A web server keeping its certificate in `store_dir`, as a core keeps it next to its store.
    pub async fn start_in(store_dir: &Path) -> Self {
        let ui = tempfile::tempdir().unwrap();
        std::fs::write(ui.path().join("index.html"), INDEX_HTML).unwrap();
        std::fs::create_dir(ui.path().join("assets")).unwrap();
        std::fs::write(ui.path().join(ASSET_PATH.trim_start_matches('/')), ASSET_JS).unwrap();

        let certificate = Certificate::load_or_create(store_dir).unwrap();
        let https = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let http = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (https_address, http_address) = (https.local_addr().unwrap(), http.local_addr().unwrap());
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        let pem = certificate.pem().to_owned();
        let ui_dir = ui.path().to_path_buf();
        let server =
            tokio::spawn(
                async move { web::serve(engine, Listeners { https, http }, certificate, ui_dir).await.unwrap() },
            );
        TestWeb { _dirs: vec![ui], https: https_address, http: http_address, certificate: pem, server }
    }

    /// The certificate this server presented when it started, as PEM text.
    pub fn certificate(&self) -> &str {
        &self.certificate
    }

    /// `https://router.local:<port><path>`: the appliance by its name.
    pub fn https_url(&self, path: &str) -> String {
        format!("https://router.local:{}{path}", self.https.port())
    }

    /// `http://127.0.0.1:<port><path>`, on the plain-HTTP listener.
    pub fn http_url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.http.port())
    }

    /// A client that reaches `router.local` at this server and trusts only `certificate`.
    pub fn https_client(&self, certificate: &str) -> reqwest::Client {
        reqwest::Client::builder()
            .use_preconfigured_tls(trusting(certificate))
            .resolve("router.local", self.https)
            .build()
            .unwrap()
    }

    /// A plain-HTTP client. (reqwest is built with TLS, so it needs a TLS configuration even here.)
    pub fn http_client(&self) -> reqwest::Client {
        reqwest::Client::builder().use_preconfigured_tls(trusting(&self.certificate)).build().unwrap()
    }

    /// A WebSocket at `path` over HTTPS, trusting only this server's certificate.
    pub async fn wss(
        &self,
        path: &str,
    ) -> Result<WebSocketStream<TlsStream<TcpStream>>, tokio_tungstenite::tungstenite::Error> {
        let tcp = TcpStream::connect(self.https).await.unwrap();
        let tls = TlsConnector::from(Arc::new(trusting(&self.certificate)))
            .connect(ServerName::try_from("router.local").unwrap(), tcp)
            .await
            .unwrap();
        tokio_tungstenite::client_async(self.https_url(path).replacen("https", "wss", 1), tls)
            .await
            .map(|(socket, _)| socket)
    }
}

impl Drop for TestWeb {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// A TLS client configuration whose only trusted certificate is `pem`: pinned, nothing ignored.
fn trusting(pem: &str) -> ClientConfig {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_slice(pem.as_bytes()).unwrap()).unwrap();
    ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth()
}
