//! `/api/v1/changesets`: changes as clients apply them. So far only what the confirm window needs:
//! the window that is open (`/changesets/pending`) and its confirm. Preview and applying several
//! operations at once come later, here.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, ConfirmWindow, RevisionId},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(get_pending)).routes(routes!(confirm))
}

/// A confirm: the window it confirms, by its id.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    pub id: RevisionId,
}

/// Read the confirm window, while one is open: a risky change was applied, and reverts at its
/// `deadline` unless the client that made it confirms. Every change made while it is open joins it
/// and moves the deadline, and they revert together. The live topic `confirm_window` follows it.
#[utoipa::path(
    get,
    path = "/changesets/pending",
    tag = "changesets",
    responses(
        (status = 200, body = ConfirmWindow),
        (status = 404, description = "No change is pending", body = ApiError)
    )
)]
async fn get_pending(State(engine): State<Arc<Engine>>) -> Result<Json<ConfirmWindow>, Rejection> {
    let window = engine.confirm_window()?;
    Ok(Json(window.ok_or_else(|| Rejection::from(crate::engine::not_pending(None)))?))
}

/// Confirm the confirm window: every change in it stays, and it no longer reverts. The client that
/// made a risky change confirms once it reaches the appliance again under the new state: the web UI
/// when its live socket reconnects. Name the window by its id, so that a confirm never keeps another
/// window's changes than the one the client saw. Every live subscriber hears the window close.
#[utoipa::path(
    post,
    path = "/changesets/pending/confirm",
    tag = "changesets",
    request_body = Confirm,
    responses(
        (status = 204, description = "Confirmed"),
        (status = 404, description = "That window isn't open: it was confirmed or reverted already", body = ApiError),
        (status = 422, description = "The appliance can't reach its hardware right now, so nobody can tell whether the change is in effect: the window keeps running", body = ApiError)
    )
)]
async fn confirm(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(confirm): Json<Confirm>,
) -> Result<StatusCode, Rejection> {
    engine.confirm(confirm.id, by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::NO_CONTENT)
}
