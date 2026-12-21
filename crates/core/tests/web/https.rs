//! HTTPS: the REST API, its live updates and the web UI, with the appliance's own certificate.
//! Every client here trusts only that certificate; none ignores a certificate error.

use futures_util::{SinkExt, StreamExt};
use reqwest::header::CONTENT_TYPE;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::support::{INDEX_HTML, TestWeb};

#[tokio::test]
async fn the_api_answers_over_https_at_router_local() {
    let web = TestWeb::start().await;

    let response = web.https_client(web.certificate()).get(web.https_url("/api/v1/devices")).send().await.unwrap();

    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap(), json!({ "items": [] }));
}

#[tokio::test]
async fn the_api_is_not_served_over_plain_http() {
    let web = TestWeb::start().await;

    let response = web.http_client().get(web.http_url("/api/v1/devices")).send().await.unwrap();

    assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    assert!(response.text().await.unwrap().contains("Set up your router"), "the doorway, not the API");
}

#[tokio::test]
async fn live_updates_are_served_over_https() {
    let web = TestWeb::start().await;
    let mut live = web.wss("/api/v1/events").await.unwrap();

    live.send(Message::text(json!({ "type": "subscribe", "topic": "devices" }).to_string())).await.unwrap();

    // The first message but the heartbeats, one of which comes as the socket opens.
    let first = loop {
        let Some(Ok(Message::Text(text))) = live.next().await else { panic!("a message") };
        let message = serde_json::from_str::<Value>(&text).unwrap();
        if message["topic"] != "heartbeat" {
            break message;
        }
    };
    assert_eq!(first, json!({ "topic": "devices", "kind": "snapshot", "items": [] }));
}

#[tokio::test]
async fn live_updates_are_not_served_over_plain_http() {
    let web = TestWeb::start().await;
    let url = web.http_url("/api/v1/events").replacen("http", "ws", 1);

    let refused = tokio_tungstenite::connect_async(url).await;

    assert!(refused.is_err(), "the WebSocket opened over plain HTTP");
}

#[tokio::test]
async fn a_browser_that_arrives_over_https_gets_the_web_ui_and_never_the_doorway() {
    let web = TestWeb::start().await;

    let response = web.https_client(web.certificate()).get(web.https_url("/")).send().await.unwrap();

    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), INDEX_HTML);
}

#[tokio::test]
async fn the_appliance_is_served_at_router_home_arpa_too_with_the_same_certificate() {
    let web = TestWeb::start().await;
    let client = web.https_client_as("router.home.arpa", web.certificate());
    let url = |path: &str| format!("https://router.home.arpa:{}{path}", web.https.port());

    let page = client.get(url("/")).send().await.expect("the certificate names router.home.arpa");
    let api = client.get(url("/api/v1/devices")).send().await.unwrap();

    assert_eq!(page.status(), 200);
    assert_eq!(page.text().await.unwrap(), INDEX_HTML);
    assert_eq!(api.json::<Value>().await.unwrap(), json!({ "items": [] }));
}

#[tokio::test]
async fn the_appliance_is_served_at_its_wrenway_names_too_with_the_same_certificate() {
    let web = TestWeb::start().await;

    for name in ["wrenway.local", "wrenway.home.arpa"] {
        let client = web.https_client_as(name, web.certificate());
        let page = client.get(format!("https://{name}:{}/", web.https.port())).send().await;

        let page = page.unwrap_or_else(|e| panic!("the certificate names {name}: {e:?}"));
        assert_eq!(page.status(), 200, "{name}");
        assert_eq!(page.text().await.unwrap(), INDEX_HTML, "{name}");
    }
}

#[tokio::test]
async fn a_restarted_core_serves_the_certificate_it_made_on_its_first_start() {
    let store_dir = tempfile::tempdir().unwrap();
    let first = TestWeb::start_in(store_dir.path()).await;
    let pinned = first.certificate().to_owned();
    drop(first);

    let restarted = TestWeb::start_in(store_dir.path()).await;
    let response = restarted.https_client(&pinned).get(restarted.https_url("/api/v1/devices")).send().await;

    assert_eq!(response.unwrap().status(), 200, "a client that pinned the first certificate still connects");
}

#[tokio::test]
async fn another_appliances_certificate_is_not_trusted_in_its_place() {
    let (web, other) = (TestWeb::start().await, TestWeb::start().await);

    let response = web.https_client(other.certificate()).get(web.https_url("/api/v1/devices")).send().await;

    assert!(response.is_err(), "the client accepted a certificate it hadn't pinned");
}

#[tokio::test]
async fn the_api_tells_which_device_a_request_comes_from_by_its_source_address() {
    let web = TestWeb::with_a_device_at("127.0.2.1").await;
    let url = web.https_url("/api/v1/devices");
    let marked = async |client: reqwest::Client| {
        let response = client.get(&url).send().await.unwrap();
        response.json::<Value>().await.unwrap()["items"][0]["status"]["this_device"].clone()
    };

    let from_the_tablet = marked(web.https_client_from(web.certificate(), "127.0.2.1".parse().unwrap())).await;
    let from_elsewhere = marked(web.https_client(web.certificate())).await;

    assert_eq!((from_the_tablet, from_elsewhere), (json!(true), json!(false)));
}
