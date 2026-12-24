//! The doorway: the one page served over plain HTTP.
//!
//! A device that opens any web address on a fresh appliance lands here (the captive portal), and
//! so does anyone who types `http://router.home.arpa` or `http://router.local` later (or
//! `wrenway.home.arpa` or `wrenway.local`, #317). Its one button moves the browser on to the
//! appliance over HTTPS, by the name it came by: any of the appliance's names for a browser that
//! came by it, and `router.home.arpa` for every other, since the appliance's own DNS answers that
//! name on every system, where `.local` needs mDNS, which sandboxed browsers and Android may not
//! have (#202). What it says follows the appliance: until Activate it is the way
//! into setup, and warns that the next page needs a certificate warning accepted, so the warning
//! doesn't look like an attack; from Activate on it is the way in to manage the router, and
//! mentions the warning only in case the browser shows one.
//!
//! A request for one of the appliance's own names (its four names, its LAN address, an address it holds in another DHCP server's range (#318), or this computer's) gets the
//! page, whatever its path or method. A browser that came by an address held in another server's
//! range is on that server's network, whose DNS knows nothing of `router.home.arpa`: its button
//! stays on that address. A request for any other
//! host is a captive device's request for some other site, its system's captive-portal probe
//! among them: it gets `302 Found` to `http://router.home.arpa/`, and so lands on the page. Windows,
//! Android and Apple's systems report "sign in to this network" only when their probe is
//! redirected; a page in its place reads as no internet (`docs/design/first-boot.md`, Doorway).
//! Before Activate this is every web address of a captive device; from Activate on the HAL
//! redirects no one's plain HTTP here, so only the appliance's own names arrive, but the rule is
//! the same. The REST API and its live updates are never served over plain HTTP.
//!
//! **A browser outside the home** comes through a plugin, such as Tailscale's, whose connection is the
//! box's own. It gets the page for whatever name or address it asked for, and its button stays on that:
//! it resolves none of the appliance's names, and whoever answers `router.home.arpa` where it is may
//! be anyone.

use std::{
    net::{IpAddr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use axum::{
    Router,
    extract::{ConnectInfo, Request, connect_info::Connected},
    http::{
        StatusCode,
        header::{CACHE_CONTROL, CONTENT_TYPE, HOST, LOCATION},
        uri::Authority,
    },
    response::{IntoResponse, Response},
    serve::IncomingStream,
};
use tokio::net::TcpListener;

use super::certificate::{APPLIANCE_NAMES, NAME, NAMES};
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
    note: "On the next page your browser warns that the router's certificate isn't trusted. Accept it to continue. Can't accept it? Turn off your VPN.",
    action: "Continue",
};

/// From Activate on: the way in to manage the router, on a browser that may trust the certificate
/// already.
const MANAGE: Wording = Wording {
    title: "Open your router",
    note: "If your browser warns about the router's certificate, accept it to continue.",
    action: "Open",
};

/// Where the button goes: the appliance by `name`, over HTTPS.
fn https_address(name: &str, port: u16) -> String {
    match port {
        443 => format!("https://{name}/"),
        port => format!("https://{name}:{port}/"),
    }
}

/// The page for an appliance that is `activated` or not, sending browsers to `name` on
/// `https_port`.
fn page(activated: bool, name: &str, https_port: u16) -> String {
    let Wording { title, note, action } = if activated { MANAGE } else { SETUP };
    PAGE.replace("{{title}}", title)
        .replace("{{note}}", note)
        .replace("{{action}}", action)
        .replace("{{continue}}", &https_address(name, https_port))
}

/// Where a request for another host is sent: the doorway itself, by the name the appliance's own
/// DNS answers on every system, on the plain-HTTP listener. A captive device's DNS gets the
/// appliance for any name, but a system that resolves `.local` only over mDNS, or not at all, never
/// asks DNS for `router.local`.
fn doorway_address(port: u16) -> String {
    match port {
        80 => format!("http://{NAME}/"),
        port => format!("http://{NAME}:{port}/"),
    }
}

/// The name in `host` (a `Host` header: a name or address, maybe with a port), lowercase, without
/// a trailing dot or an IPv6 address's brackets. None for what isn't a host.
fn name_in(host: &str) -> Option<String> {
    let authority = host.parse::<Authority>().ok()?;
    let name = authority.host().trim_start_matches('[').trim_end_matches(']').trim_end_matches('.');
    Some(name.to_ascii_lowercase())
}

/// Whether `host` (a `Host` header) is one of the appliance's own names: one its certificate
/// covers, its address on the LAN (`lan`), or one it holds in another DHCP server's range (`held`,
/// #318). Case and a trailing dot don't matter.
fn is_own(host: &str, lan: Option<IpAddr>, held: &[IpAddr]) -> bool {
    let Some(name) = name_in(host) else { return false };
    let address = name.parse::<IpAddr>().ok();
    NAMES.contains(&name.as_str()) || address.is_some_and(|a| lan == Some(a) || held.contains(&a))
}

/// The name the button sends a browser that asked for `host` on to: the appliance's name it came
/// by (`router.local`, `wrenway.local`, `wrenway.home.arpa`), which it resolves then; an address
/// the appliance holds in another DHCP server's range (`held`) when it came by that address, since
/// its DNS is that server's (#318); `router.home.arpa` for any other, an address or none included,
/// since the appliance's own DNS answers it whatever the browser's system. The certificate covers
/// every name.
fn name_to_open(host: Option<&str>, held: &[IpAddr]) -> String {
    match host.and_then(name_in) {
        Some(name) if APPLIANCE_NAMES.contains(&name.as_str()) => name,
        Some(name) if name.parse::<IpAddr>().is_ok_and(|a| held.contains(&a)) => name,
        _ => NAME.into(),
    }
}

/// The name to stay on for a browser outside the home that asked for `host`: that name or address. None
/// for what isn't one.
fn name_outside(host: Option<&str>) -> Option<String> {
    let name = host.and_then(name_in)?;
    if name.parse::<Ipv6Addr>().is_ok() {
        return Some(format!("[{name}]"));
    }
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    plain.then_some(name)
}

/// Whether a connection was opened on the box itself, as every one a plugin opens for a device outside.
#[derive(Debug, Clone, Copy)]
pub(super) struct FromTheBox(bool);

impl Connected<IncomingStream<'_, TcpListener>> for FromTheBox {
    fn connect_info(stream: IncomingStream<'_, TcpListener>) -> Self {
        let from: SocketAddr = *stream.remote_addr();
        FromTheBox(stream.io().local_addr().is_ok_and(|to| to.ip() == from.ip()))
    }
}

/// The host a request asks for: its `Host` header, or the host of an absolute URI. None for an
/// HTTP/1.0 request that names none.
fn asked_for(request: &Request) -> Option<String> {
    match request.headers().get(HOST) {
        Some(host) => Some(String::from_utf8_lossy(host.as_bytes()).into_owned()),
        None => request.uri().authority().map(|authority| authority.to_string()),
    }
}

/// The doorway, on the plain-HTTP listener on `http_port`, sending browsers to the HTTPS listener
/// on `https_port`. Each request reads whether the appliance is activated, so the page changes the
/// moment it is, and its LAN address, which may move.
pub(super) fn router(engine: Arc<Engine>, http_port: u16, https_port: u16) -> Router {
    // Never cached: a browser must not keep showing the doorway for some other site's address, nor
    // the setup page after Activate.
    let headers = [(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-store")];
    Router::new().fallback(move |ConnectInfo(FromTheBox(from_the_box)): ConnectInfo<FromTheBox>, request: Request| {
        let lan = engine.lan_address().ok().flatten().map(IpAddr::V4);
        let held: Vec<IpAddr> = engine.held_addresses().into_iter().map(IpAddr::V4).collect();
        let host = asked_for(&request);
        // A store that can't be read leaves the setup page, whose button leads to HTTPS all the same.
        let activated = engine.activated().unwrap_or(false);
        // Before Activate there are no plugins, and what the box itself asks for is a developer's.
        let outside = if activated && from_the_box { name_outside(host.as_deref()) } else { None };
        let response: Response = match host {
            _ if let Some(name) = &outside => (headers, page(activated, name, https_port)).into_response(),
            Some(host) if !is_own(&host, lan, &held) => {
                let to = doorway_address(http_port);
                let body = format!("<!doctype html><a href=\"{to}\">{to}</a>\n");
                (StatusCode::FOUND, [(LOCATION, to.clone())], headers, body).into_response()
            }
            host => (headers, page(activated, &name_to_open(host.as_deref(), &held), https_port)).into_response(),
        };
        async move { response }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_names_the_https_port_only_when_it_is_not_the_standard_one() {
        assert!(page(false, NAME, 443).contains(r#"<a href="https://router.home.arpa/">Continue</a>"#));
        assert!(page(false, NAME, 8443).contains(r#"<a href="https://router.home.arpa:8443/">Continue</a>"#));
        assert!(page(true, NAME, 443).contains(r#"<a href="https://router.home.arpa/">Open</a>"#));
        assert!(page(true, "router.local", 8443).contains(r#"<a href="https://router.local:8443/">Open</a>"#));
    }

    #[test]
    fn the_button_keeps_router_local_for_a_browser_that_came_by_it_and_names_router_home_arpa_for_any_other() {
        for host in ["router.local", "ROUTER.local:80", "router.local."] {
            assert_eq!(name_to_open(Some(host), &[]), "router.local", "{host}");
        }
        for host in [Some("router.home.arpa"), Some("192.168.37.1:8080"), Some("localhost"), Some("[::1]"), None] {
            assert_eq!(name_to_open(host, &[]), "router.home.arpa", "{host:?}");
        }
    }

    #[test]
    fn the_button_keeps_a_wrenway_name_for_a_browser_that_came_by_it() {
        for (host, name) in [
            ("wrenway.local", "wrenway.local"),
            ("WRENWAY.local.:80", "wrenway.local"),
            ("wrenway.home.arpa", "wrenway.home.arpa"),
            ("Wrenway.Home.Arpa:8080", "wrenway.home.arpa"),
        ] {
            assert_eq!(name_to_open(Some(host), &[]), name, "{host}");
        }
        assert_eq!(name_to_open(Some("wrenway.example.com"), &[]), "router.home.arpa");
    }

    #[test]
    fn a_browser_that_came_by_an_address_held_in_another_dhcp_servers_range_stays_on_it() {
        let held = ["192.168.1.152".parse().unwrap()];

        assert_eq!(name_to_open(Some("192.168.1.152"), &held), "192.168.1.152");
        assert_eq!(name_to_open(Some("192.168.1.152:8080"), &held), "192.168.1.152");
        assert_eq!(name_to_open(Some("192.168.1.153"), &held), "router.home.arpa");
        assert!(is_own("192.168.1.152", None, &held), "never sent to a name its DNS can't resolve");
        assert!(!is_own("192.168.1.1", None, &held), "the other server's own address isn't the appliance");
    }

    #[test]
    fn a_browser_outside_the_home_stays_on_the_name_or_address_it_came_by() {
        for (host, name) in [
            ("wrenway", Some("wrenway")),
            ("Wrenway-1.example.ts.net.:80", Some("wrenway-1.example.ts.net")),
            ("192.0.2.1", Some("192.0.2.1")),
            ("[2001:DB8::1]:80", Some("[2001:db8::1]")),
            ("a'b", None),
            ("not a host", None),
            ("", None),
        ] {
            assert_eq!(name_outside(Some(host)).as_deref(), name, "{host:?}");
        }
        assert_eq!(name_outside(None), None);
    }

    #[test]
    fn the_appliances_own_names_are_its_certificates_and_its_lan_address() {
        let lan = Some("192.168.37.1".parse().unwrap());
        let own = [
            "router.local",
            "ROUTER.local:80",
            "router.local.",
            "router.home.arpa",
            "wrenway.local",
            "WRENWAY.home.arpa.:80",
            "192.168.37.1",
            "192.168.37.1:8080",
            "localhost:8080",
            "127.0.0.1",
            "[::1]:8080",
        ];
        let foreign = [
            "www.msftconnecttest.com",
            "connectivitycheck.gstatic.com",
            "captive.apple.com",
            "router.local.example.com",
            "wrenway.local.example.com",
            "192.168.37.2",
            "203.0.113.10:80",
            "[2001:db8::1]",
            "not a host",
            "",
        ];

        for host in own {
            assert!(is_own(host, lan, &[]), "{host} is the appliance");
        }
        for host in foreign {
            assert!(!is_own(host, lan, &[]), "{host} is some other host");
        }
        assert!(!is_own("192.168.37.1", None, &[]), "no LAN address before a LAN subnet is picked");
    }

    #[test]
    fn a_request_for_another_host_is_sent_to_the_doorway_by_name_on_its_own_port() {
        assert_eq!(doorway_address(80), "http://router.home.arpa/");
        assert_eq!(doorway_address(8080), "http://router.home.arpa:8080/");
    }

    #[test]
    fn before_activate_it_is_the_way_into_setup() {
        let page = page(false, NAME, 443);

        assert!(page.contains("<title>Set up your router</title>"), "{page}");
        assert!(page.contains("<h1>Set up your router</h1>"), "{page}");
        assert!(page.contains("On the next page your browser warns"), "{page}");
        assert!(!page.contains("{{"), "everything filled in: {page}");
    }

    #[test]
    fn once_activated_it_is_the_way_in_to_manage_the_router() {
        let page = page(true, NAME, 443);

        assert!(page.contains("<title>Open your router</title>"), "{page}");
        assert!(page.contains("<h1>Open your router</h1>"), "{page}");
        assert!(page.contains("If your browser warns about the router's certificate, accept it to continue."));
        assert!(!page.contains("Set up"), "{page}");
        assert!(!page.contains("{{"), "everything filled in: {page}");
    }
}
