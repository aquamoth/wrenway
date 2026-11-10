//! PROTOTYPE — the router's MCP server and OAuth authorization server, stubbed. Question: how does Claude Code or
//! Codex on the owner's computer come to trust the router's self-signed certificate and link to it?
//! (Prototype: linking an AI agent.)
//!
//! Serves over HTTPS with the router's certificate:
//! - MCP streamable HTTP at `/mcp`, with one read-only tool and `instructions` for the agent;
//! - OAuth 2.1 metadata, dynamic client registration, an `/authorize` that approves at once (the consent page comes
//!   later), `/token` and `/revoke`;
//! - `/cert.pem`, and the per-client link scripts under `/link/`, with `{{BASE}}` filled in.
//!
//! Usage: ai-link-stub <host> <port> <cert.pem> <key.pem> <link-scripts-dir>

use axum::{
    Form, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_server::tls_rustls::RustlsConfig;
use rand::{Rng, distr::Alphanumeric};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

struct App {
    base: String,
    cert: String,
    scripts: PathBuf,
    tokens: Mutex<HashSet<String>>,
}
type S = State<Arc<App>>;

fn token() -> String {
    rand::rng().sample_iter(&Alphanumeric).take(32).map(char::from).collect()
}

fn log(msg: impl AsRef<str>) {
    println!("{}", msg.as_ref());
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let [_, host, port, cert, key, scripts] = a.as_slice() else {
        eprintln!("usage: ai-link-stub <host> <port> <cert.pem> <key.pem> <link-scripts-dir>");
        std::process::exit(2);
    };
    let port: u16 = port.parse().expect("port");
    let base = if port == 443 { format!("https://{host}") } else { format!("https://{host}:{port}") };
    let app = Arc::new(App {
        base: base.clone(),
        cert: std::fs::read_to_string(cert).expect("cert"),
        scripts: scripts.into(),
        tokens: Mutex::new(HashSet::new()),
    });

    let routes = Router::new()
        .route("/.well-known/oauth-protected-resource", get(prm))
        .route("/.well-known/oauth-protected-resource/mcp", get(prm))
        .route("/.well-known/oauth-authorization-server", get(asm))
        .route("/.well-known/openid-configuration", get(asm))
        .route("/authorize", get(authorize))
        .route("/token", post(token_ep))
        .route("/register", post(register))
        .route("/revoke", post(|| async { log("REVOKE"); StatusCode::OK }))
        .route("/mcp", get(mcp_get).post(mcp_post).delete(|| async { StatusCode::OK }))
        .route("/cert.pem", get(cert_pem))
        .route("/link/{file}", get(link_script))
        .with_state(app)
        .layer(axum::middleware::from_fn(log_request));

    let tls = RustlsConfig::from_pem_file(cert, key).await.expect("tls");
    log(format!("listening on {base}"));
    // `[::]` takes IPv4 too on Linux; `.local` names often resolve to IPv6 first.
    axum_server::bind_rustls(SocketAddr::from(([0u16; 8], port)), tls)
        .serve(routes.into_make_service())
        .await
        .unwrap();
}

/// One line per request with its status, so a client that gives up during discovery shows where.
async fn log_request(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let line = format!("{} {}", req.method(), req.uri().path());
    let res = next.run(req).await;
    log(format!("  {line} -> {}", res.status().as_u16()));
    res
}

async fn prm(State(s): S) -> Json<Value> {
    Json(json!({
        "resource": format!("{}/mcp", s.base),
        "authorization_servers": [s.base],
        "scopes_supported": ["wrenway"],
        "bearer_methods_supported": ["header"],
    }))
}

async fn asm(State(s): S) -> Json<Value> {
    let b = &s.base;
    Json(json!({
        "issuer": b,
        "authorization_endpoint": format!("{b}/authorize"),
        "token_endpoint": format!("{b}/token"),
        "registration_endpoint": format!("{b}/register"),
        "revocation_endpoint": format!("{b}/revoke"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
        "scopes_supported": ["wrenway"],
    }))
}

/// Approves at once. The real page asks the owner, who is signed in with the admin password.
async fn authorize(State(s): S, Query(q): Query<HashMap<String, String>>) -> Response {
    log(format!("AUTHORIZE client_id={:?}", q.get("client_id")));
    let Some(redirect) = q.get("redirect_uri") else { return StatusCode::BAD_REQUEST.into_response() };
    let sep = if redirect.contains('?') { '&' } else { '?' };
    let state = q.get("state").cloned().unwrap_or_default();
    let loc = format!("{redirect}{sep}code={}&state={}&iss={}", token(), enc(&state), enc(&s.base));
    Redirect::to(&loc).into_response()
}

fn enc(v: &str) -> String {
    v.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn token_ep(State(s): S, Form(f): Form<HashMap<String, String>>) -> Json<Value> {
    log(format!("TOKEN grant={:?} client_id={:?}", f.get("grant_type"), f.get("client_id")));
    let t = token();
    s.tokens.lock().unwrap().insert(t.clone());
    Json(json!({ "access_token": t, "token_type": "Bearer", "expires_in": 3600, "refresh_token": token(), "scope": "wrenway" }))
}

async fn register(Json(mut j): Json<Value>) -> (StatusCode, Json<Value>) {
    log(format!("REGISTER {}", j.get("client_name").unwrap_or(&Value::Null)));
    j["client_id"] = json!(format!("dcr-{}", &token()[..8]));
    j["token_endpoint_auth_method"] = json!("none");
    (StatusCode::CREATED, Json(j))
}

fn authed(s: &App, h: &HeaderMap) -> bool {
    h.get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| s.tokens.lock().unwrap().contains(t))
}

fn challenge(s: &App) -> Response {
    let v = format!(r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource/mcp", scope="wrenway""#, s.base);
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, v)]).into_response()
}

async fn mcp_get(State(s): S, h: HeaderMap) -> Response {
    if !authed(&s, &h) { return challenge(&s) }
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

const INSTRUCTIONS: &str = "You are linked to a home router managed by Wrenway. The owner is setting it up. \
Start with the overview tool, then help the owner with what the router reports. Never change settings without \
the owner's go-ahead.";

async fn mcp_post(State(s): S, h: HeaderMap, Json(msg): Json<Value>) -> Response {
    if !authed(&s, &h) {
        log("POST /mcp without a token -> 401");
        return challenge(&s);
    }
    let method = msg["method"].as_str().unwrap_or_default();
    log(format!("MCP {method}"));
    if method == "server/discover" { return StatusCode::BAD_REQUEST.into_response() }
    let Some(id) = msg.get("id").cloned() else { return StatusCode::ACCEPTED.into_response() };
    let result = match method {
        "initialize" => json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "wrenway-stub", "version": "0.0.0" },
            "instructions": INSTRUCTIONS,
        }),
        "tools/list" => json!({ "tools": [{
            "name": "overview",
            "description": "What the router knows right now: internet, firmware, and setup progress.",
            "inputSchema": { "type": "object", "properties": {} },
        }]}),
        "tools/call" => json!({ "content": [{ "type": "text",
            "text": "Internet: connected. Firmware: 0.9.0 (0.9.1 available). Setup: admin password set; network not scanned yet." }] }),
        _ => json!({}),
    };
    let mut r = Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response();
    if method == "initialize" {
        r.headers_mut().insert("mcp-session-id", HeaderValue::from_static("s1"));
    }
    r
}

async fn cert_pem(State(s): S) -> impl IntoResponse {
    log("GET /cert.pem");
    ([(header::CONTENT_TYPE, "application/x-pem-file")], s.cert.clone())
}

/// A link script, served over HTTPS. The copied command fetches it only after it trusts the certificate.
async fn link_script(State(s): S, Path(file): Path<String>) -> Response {
    if file.contains('/') || file.contains("..") { return StatusCode::NOT_FOUND.into_response() }
    log(format!("GET /link/{file}"));
    match std::fs::read_to_string(s.scripts.join(&file)) {
        Ok(body) => ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body.replace("{{BASE}}", &s.base)).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
