//! The anti-forgery header: every write carries `Wrenway-Anti-Forgery`. A page of another site can
//! make a browser send a form, but it can't add a header to it, so a write without one didn't come
//! from the appliance's own pages, or from a client that means to call the API.

use reqwest::Method;
use serde_json::json;

use crate::support::{PASSWORD, TestCore, set_cookie};

fn refused() -> serde_json::Value {
    json!({
        "code": "missing_anti_forgery_header",
        "message": "A write needs the Wrenway-Anti-Forgery header.",
    })
}

async fn answer(request: reqwest::RequestBuilder) -> (u16, serde_json::Value, Option<String>) {
    let response = request.send().await.unwrap();
    let cookie = set_cookie(&response);
    (response.status().as_u16(), response.json().await.unwrap_or_default(), cookie)
}

#[tokio::test]
async fn a_write_with_a_session_but_without_the_header_is_refused() {
    let core = TestCore::signed_in().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let rename = core.client.request(Method::PATCH, &path).json(&json!({ "spec": { "name": "Kitchen tablet" } }));

    assert_eq!(answer(rename).await, (403, refused(), None));
    assert_eq!(core.get(&path).await.1["spec"]["name"], "tablet", "nothing was renamed");
}

#[tokio::test]
async fn saving_the_password_without_the_header_is_refused_and_saves_nothing() {
    let core = TestCore::start().await;

    let save = core.client.request(Method::POST, "/api/v1/accounts").json(&json!({ "spec": { "password": PASSWORD } }));

    assert_eq!(answer(save).await, (403, refused(), None));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["password_saved"], false);
}

#[tokio::test]
async fn signing_in_without_the_header_is_refused() {
    let core = TestCore::signed_in().await;

    let sign_in =
        core.anonymous().request(Method::POST, "/api/v1/accounts/root/sessions").json(&json!({ "password": PASSWORD }));

    assert_eq!(answer(sign_in).await, (403, refused(), None));
}

#[tokio::test]
async fn a_read_needs_no_header() {
    let core = TestCore::signed_in().await;

    assert_eq!(core.client.request(Method::GET, "/api/v1/devices").send().await.unwrap().status(), 200);
}
