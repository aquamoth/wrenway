//! The doorway: a plain-HTTP request for one of the appliance's own names lands on one page, which
//! moves the browser on to the appliance over HTTPS: by the appliance's name it came by
//! (`router.local`, `wrenway.local`, `wrenway.home.arpa`), and as `router.home.arpa` otherwise. Before Activate it is the way into setup and warns about
//! the certificate warning to come; from Activate on it is the way in to manage the router. A
//! request for any other host, a captive-portal probe among them, is redirected to it.

use reqwest::header::{CACHE_CONTROL, CONTENT_TYPE, HOST, LOCATION};
use wrenway_core::state::LanSubnet;

use crate::support::TestWeb;

const WARNING: &str = "On the next page your browser warns that the router's certificate isn't trusted.";

#[tokio::test]
async fn a_request_for_the_appliances_own_name_answers_with_the_doorway_whatever_its_path() {
    let web = TestWeb::with_lan(LanSubnet::slash_24(192, 168, 37)).await;
    let http = web.http_client();
    let requests = [
        (reqwest::Method::GET, "router.local", "/"),
        (reqwest::Method::GET, "router.home.arpa", "/hotspot-detect.html"),
        (reqwest::Method::GET, "192.168.37.1", "/api/v1/devices"),
        (reqwest::Method::POST, "router.local", "/login?next=%2F"),
        (reqwest::Method::GET, "wrenway.local", "/"),
        (reqwest::Method::GET, "wrenway.home.arpa", "/"),
    ];

    let mut pages = Vec::new();
    for (method, host, path) in requests {
        let response = http.request(method, web.http_url(path)).header(HOST, host).send().await.unwrap();
        assert_eq!(response.status(), 200, "{host}{path}");
        assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8", "{host}{path}");
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store", "{host}{path}");
        pages.push(response.text().await.unwrap());
    }

    let by_mdns = format!("href=\"https://router.local:{}/\"", web.https.port());
    let by_dns = format!("href=\"https://router.home.arpa:{}/\"", web.https.port());
    assert!(pages[0].contains("Set up your router"));
    assert!(pages[0].contains(&by_mdns), "on by the name it came by: {}", pages[0]);
    assert!(pages[1].contains(&by_dns), "on by the name the box's own DNS answers: {}", pages[1]);
    assert_eq!(pages[2], pages[1], "an address goes on by that name too, whatever its path");
    assert_eq!(pages[3], pages[0], "whatever its path or method");
    for (page, name) in [(&pages[4], "wrenway.local"), (&pages[5], "wrenway.home.arpa")] {
        let on = format!("href=\"https://{name}:{}/\"", web.https.port());
        assert!(page.contains(&on), "on by the name it came by: {page}");
    }
}

/// The captive-portal probes of Windows, Android, Apple's systems and Firefox, and a site.
const PROBES: [(&str, &str); 5] = [
    ("www.msftconnecttest.com", "/connecttest.txt"),
    ("connectivitycheck.gstatic.com", "/generate_204"),
    ("captive.apple.com", "/hotspot-detect.html"),
    ("firefox-portal-detection.com", "/generate_204"),
    ("www.example.com", "/"),
];

/// Every request for another host is redirected to the doorway by its name, and never cached.
async fn redirects_every_probe(web: &TestWeb) {
    let to = format!("http://router.home.arpa:{}/", web.http.port());
    let device = web.http_client_from([127, 0, 0, 2].into());
    for (host, path) in PROBES {
        let response = device.get(web.http_url(path)).header(HOST, host).send().await.unwrap();

        assert_eq!(response.status(), 302, "{host}{path}");
        assert_eq!(response.headers()[LOCATION], to.as_str(), "{host}{path}");
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store", "{host}{path}");
        let body = response.text().await.unwrap();
        assert!(body.contains(&to) && body.len() < 200, "a tiny body that links on: {body}");
    }
}

#[tokio::test]
async fn a_request_for_another_host_is_redirected_to_the_doorway_so_the_device_sees_a_captive_portal() {
    let web = TestWeb::with_lan(LanSubnet::slash_24(192, 168, 37)).await;

    redirects_every_probe(&web).await;
    let another_address = web.http_client().get(web.http_url("/")).header(HOST, "203.0.113.10").send().await.unwrap();
    assert_eq!(another_address.status(), 302, "an address that isn't the appliance's");
}

#[tokio::test]
async fn once_activated_a_request_for_another_host_is_still_redirected_to_the_doorway() {
    let web = TestWeb::activated().await;

    redirects_every_probe(&web).await;
}

#[tokio::test]
async fn a_browser_outside_the_home_which_a_plugin_connects_goes_on_by_the_name_it_came_by() {
    let web = TestWeb::activated().await;

    for host in ["wrenway", "wrenway.example.ts.net", "192.0.2.1", "router.home.arpa"] {
        // From the box's own address, as every connection a plugin opens.
        let response = web.http_client().get(web.http_url("/")).header(HOST, host).send().await.unwrap();

        assert_eq!(response.status(), 200, "{host}");
        let page = response.text().await.unwrap();
        let open = format!("<a href=\"https://{host}:{}/\">Open</a>", web.https.port());
        assert!(page.contains(&open), "{host}: {page}");
    }
}

#[tokio::test]
async fn the_doorway_warns_about_the_certificate_and_waits_before_it_moves_on_to_https() {
    let web = TestWeb::start().await;

    let response = web.http_client().get(web.http_url("/")).send().await.unwrap();

    assert_eq!(response.status(), 200);
    assert!(response.headers().get(LOCATION).is_none(), "no redirect before the warning is read");
    let page = response.text().await.unwrap();
    assert!(page.contains(WARNING), "{page}");
    assert!(page.contains("Can't accept it? Turn off your VPN."), "{page}");
    assert!(!page.contains("http-equiv=\"refresh\""), "it doesn't move on by itself");
    let continue_to = format!("href=\"https://router.home.arpa:{}/\"", web.https.port());
    assert!(page.contains(&continue_to), "Continue goes to the appliance over HTTPS: {page}");
}

#[tokio::test]
async fn once_activated_the_doorway_opens_the_router_and_warns_only_in_case() {
    let web = TestWeb::activated().await;

    let response = web.http_client().get(web.http_url("/")).header(HOST, "router.local").send().await.unwrap();

    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    let page = response.text().await.unwrap();
    assert!(page.contains("<h1>Open your router</h1>"), "{page}");
    assert!(page.contains("If your browser warns about the router's certificate, accept it to continue."), "{page}");
    assert!(!page.contains("Set up your router"), "{page}");
    assert!(!page.contains(WARNING), "no first visit assumed: {page}");
    let open = format!("<a href=\"https://router.local:{}/\">Open</a>", web.https.port());
    assert!(page.contains(&open), "Open goes to the appliance over HTTPS: {page}");
}
