//! `/api/v1/changesets`: changes as clients apply them. A changeset applies several operations at
//! once, all or none, as one revision (`POST /changesets`), and can be previewed first
//! (`POST /changesets/preview`), which keeps nothing on the appliance. The confirm window is here too:
//! the window that is open (`/changesets/pending`) and its confirm, and the notice of the latest one
//! that reverted, until it is dismissed (`/changesets/reverted`).

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Query, Rejection},
};
use crate::{
    engine::Engine,
    resources::{AppliedChangeset, Author, ChangesetSpec, ConfirmWindow, Preview, RevertNotice, RevisionId},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(apply))
        .routes(routes!(preview))
        .routes(routes!(get_pending))
        .routes(routes!(confirm))
        .routes(routes!(get_reverted, dismiss_reverted))
}

/// A changeset, as a client sends it.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewChangeset {
    pub spec: ChangesetSpec,
}

/// Preview a changeset: what applying it would do now, worked out without saving anything. It
/// answers what its revision would say, every device, access group, WAN and schedule it would
/// change as it would be before and after, why it is risky (`warnings`), and the confirm window it
/// would join (`joins`), since every change made while one is open joins it. It is refused as
/// applying it would be. Nothing is kept on the appliance: the answer's `spec` is the changeset with
/// the revision it was previewed against as its `base`, and applying that is refused with 409
/// `changed_since_preview` once anything it touches has changed since.
#[utoipa::path(
    post,
    path = "/changesets/preview",
    tag = "changesets",
    request_body = NewChangeset,
    responses(
        (status = 200, description = "What it would do", body = Preview),
        (status = 404, description = "An operation names something there isn't, or `base` is no revision", body = ApiError),
        (status = 409, description = "Something it touches changed since `base` (`changed_since_preview`)", body = ApiError),
        (status = 422, description = "An operation can't be made; the refusal says which", body = ApiError)
    )
)]
async fn preview(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    Json(new): Json<NewChangeset>,
) -> Result<Json<Preview>, Rejection> {
    // The device the request comes from, so a change that cuts its own management access is risky.
    let preview = engine.preview(&new.spec, caller.by_address.as_ref()).await?;
    Ok(Json(caller.mark_preview(preview)))
}

/// Apply a changeset: every operation in order, each on what the ones before it left, all of them
/// or none, saved as one revision. Each is the same change as its single write (`update_device` is
/// `PATCH /devices/{id}`). Every live subscriber hears each item that changed.
///
/// A risky changeset (its preview says so) is applied at once and opens the confirm window; one
/// applied while a window is open joins it, risky or not, and restarts its 90 seconds. Either way it
/// answers that window at `status.pending`: unless a client confirms it
/// (`POST /changesets/pending/confirm`) before the window's deadline, by the appliance's clock, every
/// change in it reverts, and the revert is a revision of its own.
#[utoipa::path(
    post,
    path = "/changesets",
    tag = "changesets",
    request_body = NewChangeset,
    responses(
        (status = 201, description = "Applied: the revision it made, and the confirm window it is pending in, if any", body = AppliedChangeset),
        (status = 200, description = "It changes nothing, so nothing was saved", body = AppliedChangeset),
        (status = 404, description = "An operation names something there isn't, or `base` is no revision", body = ApiError),
        (status = 409, description = "Something it touches changed since `base`, the revision it was previewed against (`changed_since_preview`): preview it again. Or it came after the open confirm window's deadline, which reverted just then (`reverted`)", body = ApiError),
        (status = 422, description = "An operation can't be made (the refusal says which), or the appliance can't reach its hardware", body = ApiError)
    )
)]
async fn apply(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    by: Option<Extension<Author>>,
    Json(new): Json<NewChangeset>,
) -> Result<(StatusCode, Json<AppliedChangeset>), Rejection> {
    let applied = engine.apply(&new.spec, by.map(|Extension(author)| author), caller.by_address.as_ref()).await?;
    let status = match applied.status.revision {
        Some(_) => StatusCode::CREATED,
        None => StatusCode::OK,
    };
    Ok((status, Json(applied)))
}

/// A confirm: the window it confirms, by its id.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    pub id: RevisionId,
    /// Last revision proved by the new connection. Omission proves only the opening revision.
    pub revision: Option<RevisionId>,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PendingQuery {
    /// Require the HAL to have taken the changes before opening a fresh connection.
    pub for_probe: Option<bool>,
}

/// Read the confirm window, while one is open: a risky change was applied, and reverts at its
/// `deadline` unless the client that made it confirms. Every change made while it is open joins it
/// and moves the deadline, and they revert together. The live topic `confirm_window` follows it.
#[utoipa::path(
    get,
    path = "/changesets/pending",
    tag = "changesets",
    params(PendingQuery),
    responses(
        (status = 200, body = ConfirmWindow),
        (status = 409, description = "Still applying the changes. Try again before probing.", body = ApiError),
        (status = 404, description = "No change is pending", body = ApiError)
    )
)]
async fn get_pending(
    State(engine): State<Arc<Engine>>,
    Query(query): Query<PendingQuery>,
) -> Result<Json<ConfirmWindow>, Rejection> {
    let window =
        if query.for_probe.unwrap_or_default() { engine.window_for_probe().await? } else { engine.confirm_window()? };
    Ok(Json(window.ok_or_else(|| Rejection::from(crate::engine::not_pending(None)))?))
}

/// Confirm the confirm window: every change in it stays, and it no longer reverts. The client that
/// made a risky change confirms once it reaches the appliance again under the new state: the web UI
/// opens a new connection after reading the window with `for_probe=true`. Name the window and
/// the latest revision seen before probing. Every live subscriber hears the window close.
#[utoipa::path(
    post,
    path = "/changesets/pending/confirm",
    tag = "changesets",
    request_body = Confirm,
    responses(
        (status = 204, description = "Confirmed"),
        (status = 409, description = "Still applying or a later revision joined. Probe again.", body = ApiError),
        (status = 404, description = "That window isn't open: it was confirmed or reverted already", body = ApiError),
        (status = 422, description = "The appliance can't reach its hardware right now, so nobody can tell whether the change is in effect: the window keeps running", body = ApiError)
    )
)]
async fn confirm(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(confirm): Json<Confirm>,
) -> Result<StatusCode, Rejection> {
    engine.confirm(confirm.id, confirm.revision.unwrap_or(confirm.id), by.map(|Extension(author)| author)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read the revert notice: the latest confirm window that reverted because nobody confirmed it in
/// time, by its changes' summaries and when it reverted. It stays until someone dismisses it, after
/// a restart of the appliance too, and a newer revert takes its place, so every client can show it
/// until then. The live topic `revert_notice` follows it.
#[utoipa::path(
    get,
    path = "/changesets/reverted",
    tag = "changesets",
    responses(
        (status = 200, body = RevertNotice),
        (status = 404, description = "No revert waits to be dismissed (`no_revert_notice`)", body = ApiError)
    )
)]
async fn get_reverted(State(engine): State<Arc<Engine>>) -> Result<Json<RevertNotice>, Rejection> {
    let notice = engine.revert_notice().ok_or_else(|| {
        Rejection::from(crate::refusal::Refusal::not_found("no_revert_notice", "No revert waits to be dismissed."))
    })?;
    Ok(Json(notice))
}

/// Dismiss the revert notice, for every client: each hears it gone. With none, it does nothing, so
/// two clients that dismiss it at once both succeed. Like every write, it needs a session once the
/// admin password exists; before that, anyone who reaches the setup may.
#[utoipa::path(
    delete,
    path = "/changesets/reverted",
    tag = "changesets",
    responses(
        (status = 204, description = "Dismissed, or there was none"),
        (status = 401, description = "Nobody is signed in, once the admin password exists (`not_signed_in`)", body = ApiError)
    )
)]
async fn dismiss_reverted(State(engine): State<Arc<Engine>>) -> Result<StatusCode, Rejection> {
    engine.dismiss_revert_notice()?;
    Ok(StatusCode::NO_CONTENT)
}
