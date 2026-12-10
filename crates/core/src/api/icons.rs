//! `/api/v1/icons`: images of one's own as devices' and access groups' icons (#225), uploaded and
//! served by their hash. Who may call it is as for the rest of the API (`session.rs`): once the admin
//! password exists, a session, which the web UI's `<img>` sends as it is same-origin.

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State, rejection::BytesRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::error::{ApiError, Json, Path, Rejection};
use crate::{
    engine::{Engine, too_large},
    refusal::Refusal,
    resources::UploadedIcon,
    uploads,
};

pub(super) fn routes() -> OpenApiRouter<Arc<Engine>> {
    OpenApiRouter::new()
        .routes(routes!(upload))
        // The body is never read past the most an upload may be.
        .layer(DefaultBodyLimit::max(uploads::MOST_BYTES))
        .routes(routes!(get_icon))
}

/// An image, as uploaded: its bytes alone, which say what it is, whatever the `Content-Type`.
#[derive(utoipa::ToSchema)]
#[schema(value_type = String, format = Binary)]
#[allow(dead_code)]
pub struct Image(Vec<u8>);

/// Upload an image of one's own as an icon: a PNG, a JPEG or a WebP of at most 1 MB and 16
/// megapixels, as the request's body. The router decodes it, turns it upright as its Exif says,
/// crops it square about its middle and keeps a PNG of it of at most 256 pixels a side that it
/// encoded itself: nothing else the upload carried (metadata, a location, text) is kept or served. It
/// answers the name a device's or an access group's `spec.icon` takes to show it, `upload:` and the
/// PNG's SHA-256, which a `PATCH` then sets: the upload alone changes nothing anyone set, and is no
/// revision. An image is kept while the current state or any revision names it; one nobody names is
/// removed an hour after its upload, at the next upload, or when the core starts again.
#[utoipa::path(
    post,
    path = "/icons",
    tag = "icons",
    request_body(
        description = "The image, as its bytes",
        content((Image = "image/png"), (Image = "image/jpeg"), (Image = "image/webp"))
    ),
    responses(
        (status = 201, description = "The image, kept", body = UploadedIcon),
        (status = 200, description = "The same image was kept already", body = UploadedIcon),
        (status = 413, description = "The image is larger than 1 MB (`too_large`)", body = ApiError),
        (status = 422, description = "It is no PNG, JPEG or WebP image (`not_an_image`), it doesn't decode (`unreadable_image`), or it has more than 16 megapixels (`too_many_pixels`)", body = ApiError)
    )
)]
async fn upload(
    State(engine): State<Arc<Engine>>,
    body: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<UploadedIcon>), Rejection> {
    let body = body.map_err(|rejected| match rejected.status() {
        StatusCode::PAYLOAD_TOO_LARGE => {
            let refusal = too_large();
            Rejection::new(StatusCode::PAYLOAD_TOO_LARGE, refusal.code(), refusal.message())
        }
        status => Rejection::new(status, "invalid_request", rejected.body_text()),
    })?;
    let (hash, new) = engine.upload_icon(body.to_vec()).await.map_err(|e| match e {
        crate::engine::Error::Refused(r) if r.code() == "too_large" => {
            Rejection::new(StatusCode::PAYLOAD_TOO_LARGE, r.code(), r.message())
        }
        e => e.into(),
    })?;
    let status = if new { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(UploadedIcon::new(hash))))
}

/// The image the router keeps as an icon, as a PNG, by its hash. Its name is its content, so it is
/// cached for good.
#[utoipa::path(
    get,
    path = "/icons/{hash}",
    tag = "icons",
    params(("hash" = String, Path, description = "The image's hash: the SHA-256 of its PNG, 64 lowercase hex digits")),
    responses(
        (status = 200, description = "The PNG", content_type = "image/png", body = Image),
        (status = 400, description = "That isn't an image's hash (`invalid_request`)", body = ApiError),
        (status = 404, description = "The router keeps no such image (`no_such_icon`)", body = ApiError)
    )
)]
async fn get_icon(State(engine): State<Arc<Engine>>, Path(hash): Path<String>) -> Result<Response, Rejection> {
    if !uploads::is_hash(&hash) {
        return Err(Rejection::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "An image is named by its hash: 64 lowercase hex digits.",
        ));
    }
    let png =
        engine.icon(&hash)?.ok_or_else(|| Refusal::not_found("no_such_icon", "The router keeps no such image."))?;
    let headers = [
        (header::CONTENT_TYPE, "image/png"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, max-age=31536000, immutable"),
    ];
    Ok((headers, png).into_response())
}
