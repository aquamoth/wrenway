//! The doorway: the one page served over plain HTTP.
//!
//! A device that opens any web address on a fresh appliance lands here (the captive portal). The
//! page warns that the next page needs a certificate warning accepted, so the warning doesn't look
//! like an attack, and its Continue moves the browser to `https://router.local`. Every request
//! gets this page, whatever its host, path or method: the REST API and its live updates are never
//! served over plain HTTP.

use axum::{
    Router,
    http::header::{CACHE_CONTROL, CONTENT_TYPE},
};

/// The page, with `{{continue}}` where the HTTPS address goes. It is one self-contained file
/// (styles inline, no scripts, no images), because every other path on plain HTTP is this page too.
const PAGE: &str = include_str!("doorway.html");

/// Where Continue goes: the appliance by its name, over HTTPS.
fn https_address(port: u16) -> String {
    match port {
        443 => "https://router.local/".to_owned(),
        port => format!("https://router.local:{port}/"),
    }
}

/// The doorway, sending browsers to the HTTPS listener on `https_port`.
pub(super) fn router(https_port: u16) -> Router {
    let page = PAGE.replace("{{continue}}", &https_address(https_port));
    // Never cached: a browser must not keep showing the doorway for some other site's address.
    let headers = [(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-store")];
    Router::new().fallback(move || {
        let page = page.clone();
        async move { (headers, page) }
    })
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use tower::ServiceExt;

    use super::*;

    async fn page(https_port: u16) -> String {
        let response = router(https_port).oneshot(axum::http::Request::new(Body::empty())).await.unwrap();
        String::from_utf8(to_bytes(response.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
    }

    #[tokio::test]
    async fn continue_names_the_https_port_only_when_it_is_not_the_standard_one() {
        assert!(page(443).await.contains(r#"<a href="https://router.local/">Continue</a>"#));
        assert!(page(8443).await.contains(r#"<a href="https://router.local:8443/">Continue</a>"#));
    }
}
