//! The doorway: every plain-HTTP request lands on one page, which warns about the certificate
//! warning to come and then moves the browser on to `https://router.local`.

use reqwest::header::{CACHE_CONTROL, CONTENT_TYPE, HOST, LOCATION};

use crate::support::TestWeb;

const WARNING: &str = "On the next page your browser warns that the router's certificate isn't trusted.";

#[tokio::test]
async fn a_plain_http_request_to_any_host_and_path_answers_with_the_doorway() {
    let web = TestWeb::start().await;
    let http = web.http_client();
    let requests = [
        (reqwest::Method::GET, "connectivitycheck.example.com", "/generate_204"),
        (reqwest::Method::GET, "captive.example.com", "/hotspot-detect.html"),
        (reqwest::Method::GET, "router.local", "/"),
        (reqwest::Method::GET, "192.0.2.1", "/api/v1/devices"),
        (reqwest::Method::POST, "example.com", "/login?next=%2F"),
    ];

    let mut pages = Vec::new();
    for (method, host, path) in requests {
        let response = http.request(method, web.http_url(path)).header(HOST, host).send().await.unwrap();
        assert_eq!(response.status(), 200, "{host}{path}");
        assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8", "{host}{path}");
        pages.push(response.text().await.unwrap());
    }

    assert!(pages[0].contains("Set up your router"));
    assert!(pages.iter().all(|page| *page == pages[0]), "every request gets the same page");
}

#[tokio::test]
async fn the_doorway_warns_about_the_certificate_and_waits_before_it_moves_on_to_https() {
    let web = TestWeb::start().await;

    let response = web.http_client().get(web.http_url("/")).send().await.unwrap();

    assert_eq!(response.status(), 200);
    assert!(response.headers().get(LOCATION).is_none(), "no redirect before the warning is read");
    let page = response.text().await.unwrap();
    assert!(page.contains(WARNING), "{page}");
    assert!(!page.contains("http-equiv=\"refresh\""), "it doesn't move on by itself");
    let continue_to = format!("href=\"https://router.local:{}/\"", web.https.port());
    assert!(page.contains(&continue_to), "Continue goes to the appliance over HTTPS: {page}");
}

#[tokio::test]
async fn the_doorway_is_never_kept_in_a_cache() {
    let web = TestWeb::start().await;

    let response = web.http_client().get(web.http_url("/")).header(HOST, "example.com").send().await.unwrap();

    // Otherwise a browser could show the doorway for example.com after setup, offline.
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
}
