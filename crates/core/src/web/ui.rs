//! The built web UI, served as static files from its directory. No JavaScript runs on the
//! appliance: Vite builds the UI into plain files when the image is built, and this serves them.

use std::path::Path;

use axum::{
    Router,
    extract::Request,
    http::{
        HeaderValue,
        header::{CACHE_CONTROL, X_FRAME_OPTIONS},
    },
    middleware::{self, Next},
    response::Response,
};
use tower_http::services::ServeDir;

/// The web UI's files in `dir`; `/` is its `index.html`.
pub(super) fn router(dir: &Path) -> Router {
    Router::new().fallback_service(ServeDir::new(dir)).layer(middleware::from_fn(headers))
}

/// No page may show the web UI in a frame of its own: its visitor could be led to click what they don't
/// see.
///
/// How long a browser may keep each file: Vite names every file under `assets/` after a hash of
/// its content, so a file there never changes and is kept for a year. Everything else, the page
/// above all, is checked again on every load: after an update it names the new assets. Without
/// this, a browser may guess at keeping a file from its age, which on a read-only image can look
/// like years.
async fn headers(request: Request, next: Next) -> Response {
    let hashed = request.uri().path().starts_with("/assets/");
    let mut response = next.run(request).await;
    let value =
        if hashed && response.status().is_success() { "public, max-age=31536000, immutable" } else { "no-cache" };
    response.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static(value));
    response.headers_mut().insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}
