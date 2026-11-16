//! `/api/v1/revisions`: the appliance's history, which is its activity log. There is no other.

use std::sync::Arc;

use axum::extract::State;
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{Json, Query, Rejection};
use crate::{
    engine::Engine,
    resources::{Revision, RevisionId},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_revisions))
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
