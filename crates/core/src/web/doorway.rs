//! The doorway: the one page served over plain HTTP.
//!
//! A device that opens any web address on a fresh appliance lands here (the captive portal), and
//! so does anyone who types `http://router.local` later. Its one button moves the browser to
//! `https://router.local`. What it says follows the appliance: until Activate it is the way into
//! setup, and warns that the next page needs a certificate warning accepted, so the warning doesn't
//! look like an attack; from Activate on it is the way in to manage the router, and mentions the
//! warning only in case the browser shows one. Every request gets this page, whatever its host,
//! path or method: the REST API and its live updates are never served over plain HTTP.

use std::sync::Arc;

use axum::{
    Router,
    http::header::{CACHE_CONTROL, CONTENT_TYPE},
};

use crate::engine::Engine;

/// The page, with `{{title}}`, `{{note}}`, `{{action}}` and `{{continue}}` (the HTTPS address) to
/// fill in. It is one self-contained file (styles inline, no scripts, no images), because every
/// other path on plain HTTP is this page too.
const PAGE: &str = include_str!("doorway.html");

/// What the page says.
struct Wording {
    title: &'static str,
    note: &'static str,
    action: &'static str,
}

/// Until Activate: the way into setup, on a browser that has most likely never seen the
/// appliance's certificate.
const SETUP: Wording = Wording {
    title: "Set up your router",
    note: "On the next page your browser warns that the router's certificate isn't trusted. Accept it to continue.",
    action: "Continue",
};

/// From Activate on: the way in to manage the router, on a browser that may trust the certificate
/// already.
const MANAGE: Wording = Wording {
    title: "Open your router",
    note: "If your browser warns about the router's certificate, accept it to continue.",
    action: "Open",
};

/// Where the button goes: the appliance by its name, over HTTPS.
fn https_address(port: u16) -> String {
    match port {
        443 => "https://router.local/".to_owned(),
        port => format!("https://router.local:{port}/"),
    }
}

/// The page for an appliance that is `activated` or not, sending browsers to `https_port`.
fn page(activated: bool, https_port: u16) -> String {
    let Wording { title, note, action } = if activated { MANAGE } else { SETUP };
    PAGE.replace("{{title}}", title)
        .replace("{{note}}", note)
        .replace("{{action}}", action)
        .replace("{{continue}}", &https_address(https_port))
}

/// The doorway, sending browsers to the HTTPS listener on `https_port`. Each request reads whether
/// the appliance is activated, so the page changes the moment it is.
pub(super) fn router(engine: Arc<Engine>, https_port: u16) -> Router {
    // Never cached: a browser must not keep showing the doorway for some other site's address, nor
    // the setup page after Activate.
    let headers = [(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-store")];
    Router::new().fallback(move || {
        // A store that can't be read leaves the setup page, whose button leads to HTTPS all the same.
        let activated = engine.activated().unwrap_or(false);
        async move { (headers, page(activated, https_port)) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_names_the_https_port_only_when_it_is_not_the_standard_one() {
        assert!(page(false, 443).contains(r#"<a href="https://router.local/">Continue</a>"#));
        assert!(page(false, 8443).contains(r#"<a href="https://router.local:8443/">Continue</a>"#));
        assert!(page(true, 443).contains(r#"<a href="https://router.local/">Open</a>"#));
        assert!(page(true, 8443).contains(r#"<a href="https://router.local:8443/">Open</a>"#));
    }

    #[test]
    fn before_activate_it_is_the_way_into_setup() {
        let page = page(false, 443);

        assert!(page.contains("<title>Set up your router</title>"), "{page}");
        assert!(page.contains("<h1>Set up your router</h1>"), "{page}");
        assert!(page.contains("On the next page your browser warns"), "{page}");
        assert!(!page.contains("{{"), "everything filled in: {page}");
    }

    #[test]
    fn once_activated_it_is_the_way_in_to_manage_the_router() {
        let page = page(true, 443);

        assert!(page.contains("<title>Open your router</title>"), "{page}");
        assert!(page.contains("<h1>Open your router</h1>"), "{page}");
        assert!(page.contains("If your browser warns about the router's certificate, accept it to continue."));
        assert!(!page.contains("Set up"), "{page}");
        assert!(!page.contains("{{"), "everything filled in: {page}");
    }
}
