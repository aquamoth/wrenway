//! `/api/v1/links`: the links the appliance worked out, between its ports and the items of
//! infrastructure on them; the owner confirms one, or sets one by hand where the appliance got one
//! wrong or couldn't see it (#149).

use std::sync::Arc;

use axum::{Extension, extract::State, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::Engine,
    resources::{Author, Link, LinkSpecPatch, NewLink},
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_links, create_link)).routes(routes!(get_link, update_link))
}

/// Every link the appliance worked out.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LinkList {
    pub items: Vec<Link>,
}

/// The body of `PATCH /links/{id}`: the fields of `spec` to change; any left out stay as they are.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkUpdate {
    pub spec: LinkSpecPatch,
}

/// List the links, in the order of the appliance's ports, then those set by hand: each with its two
/// ends, whether the owner confirmed it, where the appliance worked it out from, and the speed it
/// runs at.
#[utoipa::path(get, path = "/links", tag = "links", responses((status = 200, body = LinkList)))]
async fn list_links(State(engine): State<Arc<Engine>>) -> Result<Json<LinkList>, Rejection> {
    Ok(Json(LinkList { items: engine.links()? }))
}

/// Set a link by hand, where the appliance got one wrong or couldn't see it: it takes the place of
/// any link on either of its ports, and of any other link to its farther end's item, and stays
/// whatever a new reading says. It is confirmed. It applies at once, and every live subscriber hears
/// the links, and each item and device it changed.
#[utoipa::path(
    post,
    path = "/links",
    tag = "links",
    request_body = NewLink,
    responses(
        (status = 201, description = "The link, set by hand", body = Link),
        (status = 404, description = "An end names no item of infrastructure", body = ApiError),
        (status = 422, description = "It can't be set, such as one on the WAN's port (`invalid_link`), or to a switch nobody trusted (`not_reported`)", body = ApiError)
    )
)]
async fn create_link(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(new): Json<NewLink>,
) -> Result<(StatusCode, Json<Link>), Rejection> {
    let link = engine.create_link(&new.spec, by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::CREATED, Json(link)))
}

/// Read one link.
#[utoipa::path(
    get,
    path = "/links/{id}",
    tag = "links",
    params(("id" = String, Path, description = "The link's id: its end nearer the appliance, as `item:port`")),
    responses((status = 200, body = Link), (status = 404, body = ApiError))
)]
async fn get_link(State(engine): State<Arc<Engine>>, Path(id): Path<String>) -> Result<Json<Link>, Rejection> {
    Ok(Json(engine.link(&id)?))
}

/// Confirm a link the appliance worked out (`confirmed: true`), or take the confirmation back
/// (`false`). A confirmation counts while the appliance works out a link with the same ends. It
/// applies at once, and every live subscriber hears the links as they are now.
#[utoipa::path(
    patch,
    path = "/links/{id}",
    tag = "links",
    params(("id" = String, Path, description = "The link's id: its end nearer the appliance, as `item:port`")),
    request_body = LinkUpdate,
    responses(
        (status = 200, description = "The link, changed", body = Link),
        (status = 404, body = ApiError),
        (status = 422, description = "It can't be changed, such as a link set by hand that is to be unconfirmed (`set_by_hand`)", body = ApiError)
    )
)]
async fn update_link(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    by: Option<Extension<Author>>,
    Json(update): Json<LinkUpdate>,
) -> Result<Json<Link>, Rejection> {
    let by = by.map(|Extension(author)| author);
    Ok(Json(engine.update_link(&id, &update.spec, by).await?))
}
