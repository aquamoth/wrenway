//! `/api/v1/revisions`: the appliance's history, which is its activity log (there is no other), and
//! rolling back to one of them.

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Path, Query, Rejection},
};
use crate::{
    engine::Engine,
    resources::{Author, ConfirmWindow, Revision, RevisionId},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_revisions)).routes(routes!(roll_back))
}

/// Revisions, newest first.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RevisionList {
    pub items: Vec<Revision>,
}

/// Which revisions to list.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RevisionsQuery {
    /// Only the revisions older than this one, by its id: to go further back, the id of the last
    /// revision of the page before.
    #[param(value_type = Option<String>, example = "101")]
    pub before: Option<u64>,
}

/// List the revisions, newest first: every change applied since Activate, which made revision 1,
/// each with when, who and a summary of what changed. This is the activity log. A revision holds the
/// appliance's whole state as anyone set it then, which stays in the appliance; the list doesn't
/// carry it.
///
/// It answers at most 100, the newest. When it answers a full page, `before` with the id of the
/// last one lists the 100 before that, and so on, until a page has fewer.
#[utoipa::path(
    get,
    path = "/revisions",
    tag = "revisions",
    params(RevisionsQuery),
    responses(
        (status = 200, body = RevisionList),
        (status = 400, description = "`before` isn't a revision's id", body = super::ApiError)
    )
)]
async fn list_revisions(
    State(engine): State<Arc<Engine>>,
    Query(query): Query<RevisionsQuery>,
) -> Result<Json<RevisionList>, Rejection> {
    Ok(Json(RevisionList { items: engine.latest_revisions(query.before.map(RevisionId))? }))
}

/// Roll back to this revision: the appliance returns to it, exactly as it was then, as a new
/// revision, so that it can be undone the same way. Everything anyone set returns to what it was
/// then, the accounts' passwords included; who is signed in, and what the appliance only observes,
/// stays as it is.
///
/// It is a risky change: it is applied at once and answers the confirm window it opens, or joins
/// when one is open already. Unless the client confirms the window (`POST
/// /changesets/pending/confirm`) before its deadline, 90 seconds after the window's latest change by
/// the appliance's clock, every change in it reverts, and the revert is a revision of its own.
#[utoipa::path(
    post,
    path = "/revisions/{id}/rollback",
    tag = "revisions",
    params(("id" = String, Path, description = "The revision to return to")),
    responses(
        (status = 201, description = "Rolled back: the new revision, pending in the confirm window it opened or joined", body = ConfirmWindow),
        (status = 400, description = "The id isn't a revision's id", body = ApiError),
        (status = 404, description = "There is no such revision", body = ApiError),
        (status = 409, description = "It came just after a confirm window ran out, before the appliance had reverted it: the window reverts now, and nothing else changes", body = ApiError),
        (status = 422, description = "It can't be rolled back now: the appliance is as it was then already, the appliance can't reach its hardware, or it would pause or move the device the request comes from, or pause its group (`cuts_your_own_access`)", body = ApiError)
    )
)]
async fn roll_back(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
    by: Option<Extension<Author>>,
) -> Result<(StatusCode, Json<ConfirmWindow>), Rejection> {
    let window =
        engine.roll_back(RevisionId(id), by.map(|Extension(author)| author), caller.by_address.as_ref()).await?;
    Ok((StatusCode::CREATED, Json(window)))
}
