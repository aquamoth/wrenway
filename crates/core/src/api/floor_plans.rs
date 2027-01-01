//! `/api/v1/floor-plans`: the home's floor plans behind the network map, and where items are placed on
//! it (#419). Everyone who is signed in sees them; only the root account changes them.

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{DefaultBodyLimit, State, rejection::BytesRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{
    caller::Caller,
    error::{ApiError, Json, Path, Rejection},
    icons::Image,
};
use crate::{
    engine::{Engine, floor_plan_too_large},
    floor_plans::MOST_BYTES,
    refusal::Refusal,
    resources::{Author, FloorPlanImage, FloorPlans, FloorPlansSpecPatch, Measuring, Spot},
    state::InfrastructureId,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(upload_floor_plan_image))
        // The body is never read past the most an upload may be.
        .layer(DefaultBodyLimit::max(MOST_BYTES))
        .routes(routes!(get_floor_plans, update_floor_plans))
        .routes(routes!(get_floor_plan_image))
        .routes(routes!(measure_wifi))
        .routes(routes!(forget_measurements))
        .routes(routes!(forget_measurement))
}

/// Read the floor plans and where items are placed. The live topic `floor_plans` goes on from it.
#[utoipa::path(get, path = "/floor-plans", tag = "floor-plans", responses((status = 200, body = FloorPlans)))]
async fn get_floor_plans(State(engine): State<Arc<Engine>>) -> Json<FloorPlans> {
    Json(engine.floor_plans())
}

/// A change to the floor plans.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FloorPlansUpdate {
    pub spec: FloorPlansSpecPatch,
    /// The access points that were moved in the home, by id: what was measured of their Wi-Fi is of where
    /// they were, and is removed (#421). One whose place on the map was only corrected isn't one of them.
    #[serde(default)]
    pub moved: Vec<InfrastructureId>,
}

/// Change the floor plans, and where items are placed: each list is replaced whole. It is no revision:
/// it is neither in History nor in the configuration file. Only the root account may.
#[utoipa::path(
    patch,
    path = "/floor-plans",
    tag = "floor-plans",
    request_body = FloorPlansUpdate,
    responses(
        (status = 200, body = FloorPlans),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 422, description = "Something can't be drawn there (`invalid_floor_plans`), or a plan names an image the router doesn't have (`no_such_image`)", body = ApiError)
    )
)]
async fn update_floor_plans(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Json(update): Json<FloorPlansUpdate>,
) -> Result<Json<FloorPlans>, Rejection> {
    Ok(Json(engine.update_floor_plans(update.spec, &update.moved, by.map(|Extension(author)| author))?))
}

/// Upload an image for a floor plan: a PNG, a JPEG or a WebP of at most 10 MB and 16 megapixels, as the
/// request's body. The router decodes it, turns it upright as its Exif says, and keeps an image of at
/// most 2400 pixels a side that it encoded itself. The upload alone changes nothing: a `PATCH` then
/// names it in a plan. One no plan names is removed a day later, at the next upload. Only the root
/// account may.
#[utoipa::path(
    post,
    path = "/floor-plans/images",
    tag = "floor-plans",
    request_body(
        description = "The image, as its bytes",
        content((Image = "image/png"), (Image = "image/jpeg"), (Image = "image/webp"))
    ),
    responses(
        (status = 201, description = "The image, kept", body = FloorPlanImage),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 413, description = "The image is larger than 10 MB (`too_large`)", body = ApiError),
        (status = 422, description = "It is no PNG, JPEG or WebP image (`not_an_image`), it doesn't decode (`unreadable_image`), or it has more than 16 megapixels (`too_many_pixels`)", body = ApiError)
    )
)]
async fn upload_floor_plan_image(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    body: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<FloorPlanImage>), Rejection> {
    let body = body.map_err(|rejected| match rejected.status() {
        StatusCode::PAYLOAD_TOO_LARGE => {
            let refusal = floor_plan_too_large();
            Rejection::new(StatusCode::PAYLOAD_TOO_LARGE, refusal.code(), refusal.message())
        }
        status => Rejection::new(status, "invalid_request", rejected.body_text()),
    })?;
    let image = engine.upload_floor_plan(body.to_vec(), by.map(|Extension(author)| author)).await?;
    Ok((StatusCode::CREATED, Json(image)))
}

/// A floor plan's image, by its hash. Its name is its content, so it is cached for good.
#[utoipa::path(
    get,
    path = "/floor-plans/images/{hash}",
    tag = "floor-plans",
    params(("hash" = String, Path, description = "The image's hash")),
    responses(
        (status = 200, description = "The image", content((Image = "image/png"), (Image = "image/jpeg"))),
        (status = 404, description = "The router has no such image (`no_such_image`)", body = ApiError)
    )
)]
async fn get_floor_plan_image(
    State(engine): State<Arc<Engine>>,
    Path(hash): Path<String>,
) -> Result<Response, Rejection> {
    let (media_type, bytes) = engine
        .floor_plan_image(&hash)?
        .ok_or_else(|| Refusal::not_found("no_such_image", "The router has no such image."))?;
    let headers = [
        (header::CONTENT_TYPE, media_type.as_str()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, max-age=31536000, immutable"),
    ];
    Ok((headers, bytes).into_response())
}

/// Where the phone that asks stands.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MeasuringUpdate {
    /// The place to measure; null while it is at none.
    pub place: Option<Spot>,
    /// Whether whoever carries it walks on (#523): `place` is then where it is just now, null while nobody can tell.
    #[serde(default)]
    pub walking: bool,
}

/// Measure the Wi-Fi with the phone this request comes from (#421), at the place it stands. The router
/// asks the phone, through the access point it is on, which access points it hears. Send it about once a
/// second for as long as someone measures: that keeps the phone awake to answer, and the router stops
/// asking some seconds after the last one. Start before the first place is known, with none. A place
/// left before it is done is not kept. One that is done is, in place of what was measured there before, and is then among the floor plans'
/// `measurements`. With `walking`, send where the phone is about twice a second: places are then measured on
/// the way, each in the middle of where the phone was when it heard what it tells of. Only the root account may.
#[utoipa::path(
    put,
    path = "/floor-plans/measuring",
    tag = "floor-plans",
    request_body = MeasuringUpdate,
    responses(
        (status = 200, body = Measuring),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 422, description = "There is no such plan (`no_such_floor_plan`), or that isn't on it (`invalid_floor_plans`)", body = ApiError)
    )
)]
async fn measure_wifi(
    State(engine): State<Arc<Engine>>,
    Extension(caller): Extension<Caller>,
    by: Option<Extension<Author>>,
    Json(update): Json<MeasuringUpdate>,
) -> Result<Json<Measuring>, Rejection> {
    Ok(Json(
        engine.measure_wifi(caller.address, update.place, update.walking, by.map(|Extension(author)| author)).await?,
    ))
}

/// Remove everything that was measured of the Wi-Fi. Only the root account may.
#[utoipa::path(
    delete,
    path = "/floor-plans/measurements",
    tag = "floor-plans",
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError)
    )
)]
async fn forget_measurements(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
) -> Result<StatusCode, Rejection> {
    engine.forget_measured(None, by.map(|Extension(author)| author))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove what was measured at one place. Only the root account may.
#[utoipa::path(
    delete,
    path = "/floor-plans/measurements/{id}",
    tag = "floor-plans",
    params(("id" = String, Path, description = "The measurement's id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Nobody is signed in (`not_signed_in`)", body = ApiError),
        (status = 403, description = "Only the root account may (`root_only`)", body = ApiError),
        (status = 404, description = "There is no such measurement (`no_such_measurement`)", body = ApiError)
    )
)]
async fn forget_measurement(
    State(engine): State<Arc<Engine>>,
    by: Option<Extension<Author>>,
    Path(id): Path<String>,
) -> Result<StatusCode, Rejection> {
    engine.forget_measured(Some(&id), by.map(|Extension(author)| author))?;
    Ok(StatusCode::NO_CONTENT)
}
