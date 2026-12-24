//! `/api/v1/accounts`: who signs in. This build has only the root account, which saving the admin
//! password creates.

use std::{sync::Arc, time::Instant};

use axum::{
    Extension,
    extract::State,
    http::{HeaderMap, StatusCode, header::SET_COOKIE},
    middleware,
};
use serde::{Deserialize, Serialize};
use utoipa_axum::{
    router::{OpenApiRouter, UtoipaMethodRouterExt},
    routes,
};

use super::{
    caller::Caller,
    error::{ApiError, Json, Path, Rejection},
    session,
    sign_ins::{SignIns, small_and_soon},
};
use crate::{
    engine::{Engine, HANDOFF_LASTS},
    refusal::Refusal,
    resources::{Account, Author},
    state::AccountId,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(list_accounts, create_account))
        .routes(routes!(update_account))
        .routes(routes!(sign_in).layer(middleware::from_fn(small_and_soon)))
        .routes(routes!(hand_off))
        .layer(Extension(Arc::new(SignIns::default())))
}

/// Every account.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AccountList {
    pub items: Vec<Account>,
}

/// The root account to create, with its password.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAccount {
    pub spec: NewAccountSpec,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAccountSpec {
    /// The admin password: 12 to 1024 characters. The appliance keeps only a hash of it.
    #[schema(example = "otter-maple-canyon-ember-417")]
    pub password: String,
    /// The time zone of the browser that saves it, by its IANA name: the appliance tells the time of
    /// day in it from then on, so schedules run on the clocks at home. Left out, the appliance stays
    /// on UTC. Refused (`unknown_time_zone`) when the appliance's time zone database doesn't know it.
    #[schema(example = "America/New_York")]
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// Save the admin password. It creates the root account, and signs this browser in: the answer
/// sets the session cookie. From then on every request needs a session. The device it is saved
/// from drives setup (`setup`'s `status.driven_by`): it is placed in Home, and until Activate it
/// alone has the internet. Saved from an address the appliance knows no device at yet, it waits up
/// to 10 seconds for that device's lease (#299). The browser's time zone, sent with it, becomes the
/// appliance's.
#[utoipa::path(
    post,
    path = "/accounts",
    tag = "accounts",
    request_body = NewAccount,
    responses(
        (status = 201, description = "The root account, created; the session cookie is set", body = Account),
        (status = 409, description = "The admin password is saved already", body = ApiError),
        (status = 422, description = "The password can't be used, such as one that is too short, or the time zone isn't one the appliance knows", body = ApiError)
    )
)]
async fn create_account(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Json(new): Json<NewAccount>,
) -> Result<(StatusCode, [(axum::http::HeaderName, String); 1], Json<Account>), Rejection> {
    let caller = caller.known_soon(&engine).await?;
    let (account, token) =
        engine.save_password(&new.spec.password, new.spec.time_zone.as_deref(), caller.device.as_ref()).await?;
    signed_in_with(&engine, &caller, &headers).await;
    Ok((StatusCode::CREATED, [(SET_COOKIE, session::set_cookie(&token))], Json(account)))
}

/// List the accounts. Empty until the admin password is saved.
#[utoipa::path(get, path = "/accounts", tag = "accounts", responses((status = 200, body = AccountList)))]
async fn list_accounts(State(engine): State<Arc<Engine>>) -> Result<Json<AccountList>, Rejection> {
    Ok(Json(AccountList { items: engine.accounts()? }))
}

/// How to sign in: the admin password, or a sign-in handed over from the router's old address
/// (`handoff`, #195): exactly one of them.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignIn {
    #[schema(example = "otter-maple-canyon-ember-417")]
    #[serde(default)]
    pub password: Option<String>,
    /// The token `POST /accounts/{id}/handoffs` gave a page on this same device, at the router's
    /// address in the device's old subnet: it works once, from this device, within 10 minutes.
    #[serde(default)]
    pub handoff: Option<String>,
}

/// Sign in: a new session for this browser, whose cookie the answer sets. It is the one request
/// that needs no session once the admin password exists. With `handoff` instead of the password, a
/// page signs itself in at the router's address in its device's new subnet, which its session's
/// cookie doesn't reach, since a cookie belongs to the address it was set at (#195).
#[utoipa::path(
    post,
    path = "/accounts/{id}/sessions",
    tag = "accounts",
    params(("id" = String, Path, description = "The account's id: `root`")),
    request_body = SignIn,
    responses(
        (status = 204, description = "Signed in; the session cookie is set"),
        (status = 401, description = "Incorrect admin password (`wrong_password`), or a sign-in handed over that can't be used (`handoff_refused`): used already, run out, or handed to another device", body = ApiError),
        (status = 404, description = "There is no such account, such as before the admin password is saved", body = ApiError),
        (status = 408, description = "The request took too long to arrive (`too_slow`)", body = ApiError),
        (status = 413, description = "The request is too large for a sign-in (`too_large`)", body = ApiError),
        (status = 422, description = "Neither the password nor a handoff, or both (`password_or_handoff`)", body = ApiError),
        (status = 429, description = "Too many wrong passwords came from this address (`too_many_passwords`): the message says for how many seconds none is looked at", body = ApiError)
    )
)]
async fn sign_in(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Extension(sign_ins): Extension<Arc<SignIns>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(sign_in): Json<SignIn>,
) -> Result<(StatusCode, [(axum::http::HeaderName, String); 1]), Rejection> {
    let id = AccountId(id);
    sign_ins.try_from(caller.address, Instant::now())?;
    let token = match (&sign_in.password, &sign_in.handoff) {
        (Some(password), None) => engine.sign_in(&id, password, caller.device.as_ref()).await?,
        (None, Some(handoff)) => engine.sign_in_handed(&id, handoff, caller.device.as_ref())?,
        _ => {
            return Err(
                Refusal::invalid("password_or_handoff", "Sign in with the admin password, or with a handoff.").into()
            );
        }
    };
    sign_ins.right_from(caller.address);
    signed_in_with(&engine, &caller, &headers).await;
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, session::set_cookie(&token))]))
}

/// The browser that just signed in on the caller's device, by its User-Agent, tells the system the
/// device likely runs (#224). The sign-in stands even when that can't be kept.
async fn signed_in_with(engine: &Engine, caller: &Caller, headers: &HeaderMap) {
    let agent = headers.get(axum::http::header::USER_AGENT).and_then(|v| v.to_str().ok());
    if let Err(e) = engine.signed_in_with(caller.device.as_ref(), agent).await {
        tracing::warn!("the browser signed in from device {:?} couldn't be kept: {e}", caller.device);
    }
}

/// A sign-in handed over: the token, which works once, from this device, until it runs out.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct Handoff {
    #[schema(example = "6f1c0d2e9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d")]
    pub token: String,
    /// How many seconds it lasts from now: 600.
    #[schema(example = 600)]
    pub lasts_seconds: u64,
}

/// Hand a sign-in over: a one-time token for a page on this same device to sign in with
/// (`POST /accounts/{id}/sessions` with `handoff`) at another of the router's addresses, where this
/// session's cookie doesn't reach (#195). A page opened at the router's address in its device's
/// subnet asks for one while its device moves to another subnet, and takes it there in the address's
/// fragment, which no request carries. It is bound to this device, as the router tells it by its
/// address, works once, and lasts 10 minutes; a new one replaces the last. The router keeps only its
/// hash, in memory, so a restart of the core ends it.
#[utoipa::path(
    post,
    path = "/accounts/{id}/handoffs",
    tag = "accounts",
    params(("id" = String, Path, description = "The account's id: `root`")),
    responses(
        (status = 201, description = "The sign-in to hand over", body = Handoff),
        (status = 404, description = "This session's account isn't that one", body = ApiError),
        (status = 422, description = "The router can't tell which device this is (`unknown_device`)", body = ApiError)
    )
)]
async fn hand_off(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
) -> Result<(StatusCode, Json<Handoff>), Rejection> {
    let id = AccountId(id);
    let Some(Extension(author)) = by else {
        return Err(Refusal::not_signed_in().into());
    };
    if author.account != id {
        return Err(Refusal::not_found("no_such_account", format!("There is no account {id} signed in here.")).into());
    }
    let token = engine.hand_off(&id, caller.device.as_ref())?;
    Ok((StatusCode::CREATED, Json(Handoff { token, lasts_seconds: HANDOFF_LASTS.as_secs() })))
}

/// A change to an account: the fields of its `spec` to change.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountUpdate {
    pub spec: AccountSpecPatch,
    /// The admin password as it is now, which a new one takes from Activate on.
    #[serde(default)]
    #[schema(example = "otter-maple-canyon-ember-417")]
    pub current_password: Option<String>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountSpecPatch {
    /// A new password: 12 to 1024 characters. The appliance keeps only a hash of it.
    #[serde(default)]
    #[schema(example = "harbor-violet-quartz-meadow-208")]
    pub password: Option<String>,
}

/// Change what people set for an account: its password. Every other session of the account ends; the
/// one that changes it stays signed in.
#[utoipa::path(
    patch,
    path = "/accounts/{id}",
    tag = "accounts",
    params(("id" = String, Path, description = "The account's id: `root`")),
    request_body = AccountUpdate,
    responses(
        (status = 200, description = "The account, changed", body = Account),
        (status = 401, description = "The current password is wrong (`wrong_password`)", body = ApiError),
        (status = 404, body = ApiError),
        (status = 422, description = "The password can't be used, such as one that is too short, or the current one is needed too (`current_password_needed`)", body = ApiError),
        (status = 429, description = "Too many wrong passwords came from this address (`too_many_passwords`)", body = ApiError)
    )
)]
async fn update_account(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Extension(sign_ins): Extension<Arc<SignIns>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    headers: HeaderMap,
    Json(update): Json<AccountUpdate>,
) -> Result<Json<Account>, Rejection> {
    let id = AccountId(id);
    match &update.spec.password {
        Some(password) => {
            let by = by.map(|Extension(author)| author);
            let current = update.current_password.as_deref();
            if current.is_some() {
                sign_ins.try_from(caller.address, Instant::now())?;
            }
            let account = engine.change_password(&id, password, current, by, session::token(&headers)).await?;
            if current.is_some() {
                sign_ins.right_from(caller.address);
            }
            Ok(Json(account))
        }
        None => Ok(Json(engine.account(&id)?)),
    }
}
