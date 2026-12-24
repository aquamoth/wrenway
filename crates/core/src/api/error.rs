use axum::{
    extract::rejection::{JsonRejection, PathRejection, QueryRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;

use crate::{
    engine::Error,
    refusal::{Refusal, RefusalKind},
};

/// What the API answers when it says no: a stable code for programs and a message for people.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApiError {
    #[schema(example = "invalid_name")]
    pub code: String,
    #[schema(example = "A device's name needs 1 to 64 characters.")]
    pub message: String,
}

/// An [`ApiError`] with its HTTP status: what a handler returns when it says no.
#[derive(Debug)]
pub struct Rejection(StatusCode, ApiError);

impl Rejection {
    pub(super) fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        Rejection(status, ApiError { code: code.into(), message: message.into() })
    }
}

impl IntoResponse for Rejection {
    fn into_response(self) -> Response {
        (self.0, axum::Json(self.1)).into_response()
    }
}

impl From<Refusal> for Rejection {
    fn from(r: Refusal) -> Self {
        let status = match r.kind {
            RefusalKind::NotFound => StatusCode::NOT_FOUND,
            RefusalKind::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
            RefusalKind::Conflict => StatusCode::CONFLICT,
            RefusalKind::WrongPassword | RefusalKind::NotSignedIn => StatusCode::UNAUTHORIZED,
            RefusalKind::Forbidden => StatusCode::FORBIDDEN,
            RefusalKind::TooOften => StatusCode::TOO_MANY_REQUESTS,
        };
        Rejection::new(status, r.code(), r.message())
    }
}

impl From<Error> for Rejection {
    fn from(e: Error) -> Self {
        match e {
            Error::Refused(r) => r.into(),
            e => {
                tracing::error!("a request failed: {e}");
                Rejection::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong in the appliance.")
            }
        }
    }
}

/// A request body that isn't what the operation takes.
impl From<JsonRejection> for Rejection {
    fn from(r: JsonRejection) -> Self {
        Rejection::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_request", r.body_text())
    }
}

impl From<PathRejection> for Rejection {
    fn from(r: PathRejection) -> Self {
        Rejection::new(StatusCode::BAD_REQUEST, "invalid_request", r.body_text())
    }
}

/// `axum::Json` and `axum::extract::Path`, but a bad request is answered with an [`ApiError`].
#[derive(axum::extract::FromRequest)]
#[from_request(via(axum::Json), rejection(Rejection))]
pub struct Json<T>(pub T);

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

#[derive(axum::extract::FromRequestParts)]
#[from_request(via(axum::extract::Path), rejection(Rejection))]
pub struct Path<T>(pub T);

impl From<QueryRejection> for Rejection {
    fn from(r: QueryRejection) -> Self {
        Rejection::new(StatusCode::BAD_REQUEST, "invalid_request", r.body_text())
    }
}

/// `axum::extract::Query`, but a bad query is answered with an [`ApiError`].
#[derive(axum::extract::FromRequestParts)]
#[from_request(via(axum::extract::Query), rejection(Rejection))]
pub struct Query<T>(pub T);
