//! `/api/v1/accounts`: who signs in. This build has only the root account, which saving the admin
//! password creates.

use std::sync::Arc;

use axum::{
    Extension,
    extract::State,
    http::{StatusCode, header::SET_COOKIE},
};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Path, Rejection},
    session,
};
use crate::{
    engine::Engine,
    resources::{Account, Author},
    state::AccountId,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(list_accounts, create_account))
        .routes(routes!(update_account))
        .routes(routes!(sign_in))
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
    /// The admin password: at least 12 characters. The appliance keeps only a hash of it.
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
/// alone has the internet. The browser's time zone, sent with it, becomes the appliance's.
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
    Json(new): Json<NewAccount>,
) -> Result<(StatusCode, [(axum::http::HeaderName, String); 1], Json<Account>), Rejection> {
    let (account, token) =
        engine.save_password(&new.spec.password, new.spec.time_zone.as_deref(), caller.device.as_ref()).await?;
    Ok((StatusCode::CREATED, [(SET_COOKIE, session::set_cookie(&token))], Json(account)))
}

/// List the accounts. Empty until the admin password is saved.
#[utoipa::path(get, path = "/accounts", tag = "accounts", responses((status = 200, body = AccountList)))]
async fn list_accounts(State(engine): State<Arc<Engine>>) -> Result<Json<AccountList>, Rejection> {
    Ok(Json(AccountList { items: engine.accounts()? }))
}

/// The password to sign in with.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignIn {
    #[schema(example = "otter-maple-canyon-ember-417")]
    pub password: String,
}

/// Sign in: a new session for this browser, whose cookie the answer sets. It is the one request
/// that needs no session once the admin password exists.
#[utoipa::path(
    post,
    path = "/accounts/{id}/sessions",
    tag = "accounts",
    params(("id" = String, Path, description = "The account's id: `root`")),
    request_body = SignIn,
    responses(
        (status = 204, description = "Signed in; the session cookie is set"),
        (status = 401, description = "Incorrect admin password (`wrong_password`)", body = ApiError),
        (status = 404, description = "There is no such account, such as before the admin password is saved", body = ApiError)
    )
)]
async fn sign_in(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    Json(sign_in): Json<SignIn>,
) -> Result<(StatusCode, [(axum::http::HeaderName, String); 1]), Rejection> {
    let token = engine.sign_in(&AccountId(id), &sign_in.password, caller.device.as_ref()).await?;
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, session::set_cookie(&token))]))
}

/// A change to an account: the fields of its `spec` to change.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountUpdate {
    pub spec: AccountSpecPatch,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AccountSpecPatch {
    /// A new password: at least 12 characters. The appliance keeps only a hash of it.
    #[serde(default)]
    #[schema(example = "harbor-violet-quartz-meadow-208")]
    pub password: Option<String>,
}

/// Change what people set for an account: its password. Every session stays signed in.
#[utoipa::path(
    patch,
    path = "/accounts/{id}",
    tag = "accounts",
    params(("id" = String, Path, description = "The account's id: `root`")),
    request_body = AccountUpdate,
    responses(
        (status = 200, description = "The account, changed", body = Account),
        (status = 404, body = ApiError),
        (status = 422, description = "The password can't be used, such as one that is too short", body = ApiError)
    )
)]
async fn update_account(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<AccountUpdate>,
) -> Result<Json<Account>, Rejection> {
    let id = AccountId(id);
    match &update.spec.password {
        Some(password) => Ok(Json(engine.change_password(&id, password, by.map(|Extension(author)| author)).await?)),
        None => Ok(Json(engine.account(&id)?)),
    }
}
