//! Who may call the API: the session cookie, which keeps a browser signed in, and the
//! anti-forgery header on writes. [`guard`] checks both, in front of every API route.
//!
//! The cookie holds the session's token, and only the browser holds it; the store keeps a hash.
//! The cookie is:
//!
//! - `HttpOnly`: the page's scripts can't read it, so a script that shouldn't be there can't
//!   steal it;
//! - `Secure`: it travels only over HTTPS;
//! - `SameSite=Strict`: the browser sends it only with requests from the appliance's own pages, so
//!   another site can't make the browser act with it;
//! - named with the `__Host-` prefix, so the browser accepts it only with the three above and for
//!   this host alone: no other name on the network can set it or widen it;
//! - kept 400 days, the longest a browser keeps a cookie (see [`MAX_AGE`]), and set again with
//!   every answer, so a session in use never runs out.
//!
//! A session has no end of its own on the appliance yet: it lasts until it is ended. So far only a
//! takeover of setup ends sessions: those started on the device that drove it (a session remembers
//! the device it was started on); signing out comes later. How long a session may last is a later
//! decision; if it gets a limit, the time comes from the HAL's clock, like every time the core uses.

use std::sync::Arc;

use axum::{
    extract::{MatchedPath, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::Response,
};

use super::{caller::Caller, error::Rejection};
use crate::{
    engine::Engine,
    refusal::Refusal,
    resources::{Author, Via},
};

/// The session cookie's name.
pub const COOKIE: &str = "__Host-wrenway-session";

/// How long the browser keeps the cookie, in seconds: 400 days, the most a browser allows.
pub const MAX_AGE: u32 = 400 * 24 * 60 * 60;

/// The `Set-Cookie` value that gives a browser the session with `token`.
pub fn set_cookie(token: &str) -> String {
    format!("{COOKIE}={token}; Path=/; Max-Age={MAX_AGE}; HttpOnly; Secure; SameSite=Strict")
}

/// The anti-forgery header, which every write carries, with any value; the web UI sends `1`. A page
/// of another site can make a browser send a form, with its cookies even, but it can't add a header
/// of its own: that takes a script, and the browser lets a script of another site send one only when
/// the appliance agrees, which it never does. (`SameSite=Strict` already keeps the cookie off such
/// requests; the header is the second lock, and it guards the writes made before any session exists,
/// such as saving the admin password.)
pub const ANTI_FORGERY: &str = "Wrenway-Anti-Forgery";

/// What must answer before sign-in, once the admin password exists: the sign-in itself, and the
/// recovery, which a device alone with the box soon after it booted uses when its owner can't sign
/// in ([`crate::recovery`]): whether it is open to that device, the factory reset without the
/// password, and the restore of a configuration file with the file's password; and whether a request
/// came to the router's old address (#320), which a browser there shows on the sign-in page too. Each is a method and a
/// route, as the router names it.
const BEFORE_SIGN_IN: &[(Method, &str)] = &[
    (Method::POST, "/api/v1/accounts/{id}/sessions"),
    (Method::GET, "/api/v1/system/recovery"),
    (Method::GET, "/api/v1/system/old-address"),
    (Method::POST, "/api/v1/system/recovery/factory-reset"),
    (Method::POST, "/api/v1/system/recovery/restore"),
];

/// The guard in front of every API route.
///
/// - A write without the [`ANTI_FORGERY`] header is refused with 403 `missing_anti_forgery_header`.
/// - Until the admin password exists, anyone may call the API: anyone who reaches the appliance
///   may take over setup until then. Once it exists, a request needs a session, except for
///   [`BEFORE_SIGN_IN`], and one without is refused with 401 `not_signed_in`.
/// - A signed-in request carries its [`Author`] to the handler, as an extension of the request:
///   the account, through the web UI (a session cookie is only ever a browser's). A change that
///   becomes a revision records it as who made it. A handler that changes something takes it as a
///   parameter `by: Option<Extension<Author>>` (absent when nobody is signed in, as before the
///   password exists) and hands the engine `by.map(|Extension(author)| author)`: the author itself,
///   unwrapped from axum's `Extension`, or `None`.
pub(super) async fn guard(
    State(engine): State<Arc<Engine>>,
    mut request: Request,
    next: Next,
) -> Result<Response, Rejection> {
    let write = !matches!(*request.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if write && !request.headers().contains_key(ANTI_FORGERY) {
        return Err(Rejection::new(
            StatusCode::FORBIDDEN,
            "missing_anti_forgery_header",
            format!("A write needs the {ANTI_FORGERY} header."),
        ));
    }
    let mut session = None;
    if let Some(token) = token(request.headers())
        && let Some(account) = engine.session_account(token)?
    {
        let token = token.to_owned();
        let author = Author { account, via: Via::Web };
        request.extensions_mut().insert(author.clone());
        join_setup_device(&engine, &mut request, &token, author).await?;
        session = Some(token);
    }
    let signed_in = session.is_some();
    let before_sign_in = request.extensions().get::<MatchedPath>().is_some_and(|route| {
        BEFORE_SIGN_IN.iter().any(|(method, path)| method == request.method() && *path == route.as_str())
    });
    if !signed_in && !before_sign_in && engine.password_saved()? {
        return Err(Refusal::not_signed_in().into());
    }
    let mut response = next.run(request).await;
    // A browser keeps a cookie at most 400 days from when it was last set. Setting it again with
    // every answer keeps a session in use from ever running out, so nobody types the password
    // again on a device they use. An answer that sets a cookie of its own, such as a sign-in,
    // keeps that one.
    if let Some(token) = session
        && !response.headers().contains_key(header::SET_COOKIE)
        && let Ok(cookie) = HeaderValue::from_str(&set_cookie(&token))
    {
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    Ok(response)
}

/// Activate's handover from the setup Wi-Fi (#300): a request signed in with a session started on
/// the device that drove setup, from another device in Untrusted while Activate's confirm window is
/// open, makes both one machine ([`Engine::join_setup_device`]). The request goes on as from that
/// machine.
async fn join_setup_device(engine: &Engine, request: &mut Request, token: &str, by: Author) -> Result<(), Rejection> {
    let Some(caller) = request.extensions().get::<Caller>().cloned() else { return Ok(()) };
    let Some(device) = &caller.device else { return Ok(()) };
    if let Some(machine) = engine.join_setup_device(token, device, caller.by_address.as_ref(), by).await? {
        request.extensions_mut().insert(Caller { device: Some(machine), ..caller });
    }
    Ok(())
}

/// Whether a client with this session token, or none, may be answered: it is signed in, or the
/// admin password doesn't exist yet. A live subscription asks this before every message it sends,
/// so one opened before the password existed stops once it does.
pub(super) fn admitted(engine: &Engine, token: Option<&str>) -> Result<bool, crate::engine::Error> {
    if let Some(token) = token
        && engine.session_account(token)?.is_some()
    {
        return Ok(true);
    }
    Ok(!engine.password_saved()?)
}

/// The session token a request's cookies carry, if they carry one.
pub(super) fn token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .find_map(|cookie| cookie.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}
