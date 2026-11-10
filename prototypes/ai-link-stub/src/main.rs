//! PROTOTYPE — the router's MCP server and OAuth authorization server, stubbed. Questions: how does Claude Code or
//! Codex on the owner's computer come to trust the router's self-signed certificate and link to it, and what does the
//! owner see while it happens? (Prototype: linking an AI agent.)
//!
//! Serves over HTTPS with the router's certificate:
//! - MCP streamable HTTP at `/mcp`, with one read-only tool and `instructions` for the agent;
//! - OAuth 2.1 metadata, dynamic client registration, `/authorize`, `/token` and `/revoke`. `/authorize` sends the
//!   owner's browser to the web UI's consent page, which posts back to `/authorize/decide` with the admin password;
//! - `/cert.pem`, and the per-client link scripts under `/link/`, with `{{BASE}}` filled in;
//! - for the web UI: `/link/info` (the copied commands and the fingerprint), `/link/status` (linked agents), and
//!   `/prototype/password`, where the mock wizard tells the stub the admin password it saved.
//!
//! Usage: ai-link-stub <host> <port> <cert.pem> <key.pem> <link-scripts-dir> [--ui <web-ui-url>] [--auto-approve]
//! With --auto-approve, `/authorize` approves at once (for scripted tests of the link commands).

use axum::{
    Form, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_server::tls_rustls::RustlsConfig;
use base64::Engine;
use rand::{Rng, distr::Alphanumeric};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

struct App {
    base: String,
    cert: String,
    fingerprint: String,
    scripts: PathBuf,
    ui: Option<String>,
    auto_approve: bool,
    tokens: Mutex<HashSet<String>>,
    password: Mutex<Option<String>>,
    sessions: Mutex<HashSet<String>>, // the owner's signed-in browsers, by session cookie
    pending: Mutex<HashMap<String, HashMap<String, String>>>, // consent request id -> /authorize parameters
    codes: Mutex<HashMap<String, String>>,                     // authorization code -> client name
    registered: Mutex<HashMap<String, String>>,                // DCR client id -> client name
    grants: Mutex<Vec<Value>>,
    armed: Mutex<Option<String>>, // the agent the setup page is waiting for; link requests from any other are refused
}
type S = State<Arc<App>>;

fn token() -> String {
    rand::rng().sample_iter(&Alphanumeric).take(32).map(char::from).collect()
}

fn log(msg: impl AsRef<str>) {
    println!("{}", msg.as_ref());
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

/// The SHA-256 fingerprint of the certificate's DER bytes, in the colon form `openssl x509 -fingerprint` prints.
fn fingerprint(pem: &str) -> String {
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(b64).expect("certificate PEM");
    Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 {
        eprintln!("usage: ai-link-stub <host> <port> <cert.pem> <key.pem> <link-scripts-dir> [--ui <url>] [--auto-approve]");
        std::process::exit(2);
    }
    let (host, port, cert, key, scripts) = (&a[1], &a[2], &a[3], &a[4], &a[5]);
    let ui = a.iter().position(|x| x == "--ui").and_then(|i| a.get(i + 1)).cloned();
    let auto_approve = a.iter().any(|x| x == "--auto-approve");
    let port: u16 = port.parse().expect("port");
    let base = if port == 443 { format!("https://{host}") } else { format!("https://{host}:{port}") };
    let cert_pem = std::fs::read_to_string(cert).expect("cert");
    let app = Arc::new(App {
        base: base.clone(),
        fingerprint: fingerprint(&cert_pem),
        cert: cert_pem,
        scripts: scripts.into(),
        ui,
        auto_approve,
        tokens: Mutex::new(HashSet::new()),
        password: Mutex::new(None),
        sessions: Mutex::new(HashSet::new()),
        pending: Mutex::new(HashMap::new()),
        codes: Mutex::new(HashMap::new()),
        registered: Mutex::new(HashMap::new()),
        grants: Mutex::new(Vec::new()),
        armed: Mutex::new(None),
    });

    let routes = Router::new()
        .route("/.well-known/oauth-protected-resource", get(prm))
        .route("/.well-known/oauth-protected-resource/mcp", get(prm))
        .route("/.well-known/oauth-authorization-server", get(asm))
        .route("/.well-known/openid-configuration", get(asm))
        .route("/authorize", get(authorize))
        .route("/authorize/decide", post(decide))
        .route("/authorize/request/{id}", get(request_open))
        .route("/token", post(token_ep))
        .route("/register", post(register))
        .route("/revoke", post(|| async { StatusCode::OK }))
        .route("/mcp", get(mcp_get).post(mcp_post).delete(|| async { StatusCode::OK }))
        .route("/cert.pem", get(cert_pem_ep))
        .route("/link/info", get(link_info))
        .route("/link/status", get(link_status))
        .route("/link/cancel", post(link_cancel))
        .route("/link/start", post(link_start))
        .route("/link/{file}", get(link_script))
        .route("/prototype/password", post(set_password))
        .route("/session", get(session_ep))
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
    log(format!("{line} -> {}", res.status().as_u16()));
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

/// The name the owner sees for a client: from its CIMD client id, or what it registered as.
fn client_name(s: &App, client_id: &str) -> String {
    if client_id.contains("claude.ai") { return "Claude Code".into() }
    if client_id.contains("chatgpt.com") { return "Codex".into() }
    s.registered.lock().unwrap().get(client_id).cloned().unwrap_or_else(|| "An AI agent".into())
}

fn back_to_client(s: &App, q: &HashMap<String, String>, result: &str) -> Response {
    let redirect = &q["redirect_uri"];
    let sep = if redirect.contains('?') { '&' } else { '?' };
    let state = q.get("state").cloned().unwrap_or_default();
    Redirect::to(&format!("{redirect}{sep}{result}&state={}&iss={}", enc(&state), enc(&s.base))).into_response()
}

/// The CLI opens this in the owner's browser. It hands over to the web UI's consent page.
async fn authorize(State(s): S, Query(q): Query<HashMap<String, String>>) -> Response {
    if !q.contains_key("redirect_uri") { return StatusCode::BAD_REQUEST.into_response() }
    let client = client_name(&s, q.get("client_id").map(String::as_str).unwrap_or_default());
    if s.auto_approve || s.ui.is_none() {
        let code = token();
        s.codes.lock().unwrap().insert(code.clone(), client);
        return back_to_client(&s, &q, &format!("code={code}"));
    }
    // Only while the setup page waits for this agent: a CLI run that the owner cancelled, or one for the other agent,
    // lands on the consent page's "no longer waiting" view.
    let id = if s.armed.lock().unwrap().as_deref() == Some(client.as_str()) {
        let id = token();
        s.pending.lock().unwrap().insert(id.clone(), q);
        id
    } else {
        log(format!("REFUSED {client}: the setup page isn't waiting for it"));
        "closed".into()
    };
    Redirect::to(&format!("{}/?consent={id}&client={}", s.ui.as_ref().unwrap(), enc(&client))).into_response()
}

/// The consent page posts here: Allow needs the admin password; Deny sends the client an access_denied.
async fn decide(State(s): S, h: HeaderMap, Form(f): Form<HashMap<String, String>>) -> Response {
    let Some(q) = f.get("req").and_then(|id| s.pending.lock().unwrap().remove(id)) else {
        return (StatusCode::BAD_REQUEST, "This request has expired. Run the command again.").into_response();
    };
    if f.get("allow").map(String::as_str) != Some("1") {
        return back_to_client(&s, &q, "error=access_denied");
    }
    // The owner's own browser already holds a session; anyone else must give the admin password.
    let ok = signed_in(&s, &h) || s.password.lock().unwrap().as_deref().is_some_and(|p| Some(p) == f.get("password").map(String::as_str));
    if !ok {
        let id = f["req"].clone();
        let client = client_name(&s, q.get("client_id").map(String::as_str).unwrap_or_default());
        s.pending.lock().unwrap().insert(id.clone(), q);
        return Redirect::to(&format!("{}/?consent={id}&client={}&wrong=1", s.ui.as_ref().unwrap(), enc(&client))).into_response();
    }
    let code = token();
    s.codes.lock().unwrap().insert(code.clone(), client_name(&s, q.get("client_id").map(String::as_str).unwrap_or_default()));
    back_to_client(&s, &q, &format!("code={code}"))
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
    if f.get("grant_type").map(String::as_str) == Some("authorization_code") {
        let client = f.get("code").and_then(|c| s.codes.lock().unwrap().remove(c));
        if let Some(client) = client {
            log(format!("LINKED {client}"));
            *s.armed.lock().unwrap() = None;
            let mut g = s.grants.lock().unwrap();
            g.retain(|x| x["client"] != client.as_str());
            g.push(json!({ "client": client, "at": now() }));
        }
    }
    let t = token();
    s.tokens.lock().unwrap().insert(t.clone());
    Json(json!({ "access_token": t, "token_type": "Bearer", "expires_in": 3600, "refresh_token": token(), "scope": "wrenway" }))
}

async fn register(State(s): S, Json(mut j): Json<Value>) -> (StatusCode, Json<Value>) {
    let id = format!("dcr-{}", &token()[..8]);
    let name = j["client_name"].as_str().unwrap_or("An AI agent").to_string();
    s.registered.lock().unwrap().insert(id.clone(), name);
    j["client_id"] = json!(id);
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
    if !authed(&s, &h) { return challenge(&s) }
    let method = msg["method"].as_str().unwrap_or_default();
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

async fn cert_pem_ep(State(s): S) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/x-pem-file")], s.cert.clone())
}

/// What the web UI's link page shows: one copied command per client and OS, with the certificate's fingerprint.
async fn link_info(State(s): S) -> Json<Value> {
    let (b, fp) = (&s.base, &s.fingerprint);
    let unix = |c: &str| format!(
        "mkdir -p ~/.wrenway && curl -fsSk {b}/cert.pem -o ~/.wrenway/router.pem && openssl x509 -in ~/.wrenway/router.pem -noout -fingerprint -sha256 | grep -qi '={fp}$' && curl -fsS --cacert ~/.wrenway/router.pem {b}/link/{c}.sh -o ~/.wrenway/link.sh && sh ~/.wrenway/link.sh");
    let win = |c: &str| format!(
        "$d=\"$HOME\\.wrenway\"; $p=\"$d\\router.pem\"; New-Item -ItemType Directory -Force $d | Out-Null; curl.exe -fsSk {b}/cert.pem -o $p; $c=New-Object Security.Cryptography.X509Certificates.X509Certificate2 $p; if (([BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($c.RawData)) -replace '-',':') -eq '{fp}') {{ curl.exe -fsS --ssl-no-revoke --cacert $p {b}/link/{c}.ps1 | Out-String | Invoke-Expression }} else {{ Write-Host 'The certificate does not match the router page.' }}");
    Json(json!({
        "base": b, "fingerprint": fp,
        "commands": {
            "claude": { "mac": unix("claude"), "linux": unix("claude"), "windows": win("claude") },
            "codex": { "mac": unix("codex"), "linux": unix("codex"), "windows": win("codex") },
        },
    }))
}

async fn link_status(State(s): S) -> Json<Value> {
    Json(json!({ "grants": *s.grants.lock().unwrap() }))
}

/// Saving the admin password signs this browser in, as the root account's first session. The cookie is HttpOnly, so
/// page scripts can't read it, and SameSite=Strict, so other sites can't make the browser send it. (The real one is
/// also Secure; the prototype's web UI runs on plain http://localhost.)
async fn set_password(State(s): S, Json(j): Json<Value>) -> Response {
    *s.password.lock().unwrap() = j["password"].as_str().map(String::from);
    let t = token();
    s.sessions.lock().unwrap().insert(t.clone());
    let cookie = format!("wrenway_session={t}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000");
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

fn signed_in(s: &App, h: &HeaderMap) -> bool {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).any(|c| {
        c.trim().strip_prefix("wrenway_session=").is_some_and(|t| s.sessions.lock().unwrap().contains(t))
    })
}

/// Whether this browser is the owner's, so the consent page knows whether to ask for the password.
async fn session_ep(State(s): S, h: HeaderMap) -> Json<Value> {
    Json(json!({ "signedIn": signed_in(&s, &h) }))
}


/// The wizard's Cancel: withdraws every open link request, and every approval the CLI hasn't yet exchanged for a token,
/// so a consent page left open in a browser can't complete the link afterwards. Only the owner's browser may do it.
async fn link_cancel(State(s): S, h: HeaderMap) -> StatusCode {
    if !signed_in(&s, &h) { return StatusCode::FORBIDDEN }
    *s.armed.lock().unwrap() = None;
    let n = s.pending.lock().unwrap().drain().count() + s.codes.lock().unwrap().drain().count();
    log(format!("CANCELLED {n} open link request(s)"));
    StatusCode::NO_CONTENT
}

/// The setup page shows the command for one agent: from now on the router accepts a link request from that agent only.
async fn link_start(State(s): S, h: HeaderMap, Json(j): Json<Value>) -> StatusCode {
    if !signed_in(&s, &h) { return StatusCode::FORBIDDEN }
    let name = match j["client"].as_str() { Some("claude") => "Claude Code", Some("codex") => "Codex", _ => return StatusCode::BAD_REQUEST };
    *s.armed.lock().unwrap() = Some(name.into());
    log(format!("WAITING for {name}"));
    StatusCode::NO_CONTENT
}

/// Whether a consent request is still open, so the consent page can say so before the owner answers it.
async fn request_open(State(s): S, Path(id): Path<String>) -> StatusCode {
    if s.pending.lock().unwrap().contains_key(&id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
}
/// A link script, served over HTTPS. The copied command fetches it only after it trusts the certificate.
async fn link_script(State(s): S, Path(file): Path<String>) -> Response {
    if file.contains('/') || file.contains("..") { return StatusCode::NOT_FOUND.into_response() }
    match std::fs::read_to_string(s.scripts.join(&file)) {
        Ok(body) => ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body.replace("{{BASE}}", &s.base)).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
