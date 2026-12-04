//! `/api/v1/links`: the links the appliance worked out, between its ports and the items of
//! infrastructure on them. Nobody sets or confirms one (#160): they are only what it works out.

use std::sync::Arc;

use axum::extract::State;
use serde::Serialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{engine::Engine, resources::Link};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new().routes(routes!(list_links)).routes(routes!(get_link))
}

/// Every link the appliance worked out.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LinkList {
    pub items: Vec<Link>,
}

/// List the links, in the order of the appliance's ports, each port's from the box outwards: each
/// with its two ends, where the appliance worked it out from, and the speed it runs at.
#[utoipa::path(get, path = "/links", tag = "links", responses((status = 200, body = LinkList)))]
async fn list_links(State(engine): State<Arc<Engine>>) -> Result<Json<LinkList>, Rejection> {
    Ok(Json(LinkList { items: engine.links()? }))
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
