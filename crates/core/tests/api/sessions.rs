//! Sessions across the whole API: before the admin password exists nobody needs one; once it
//! exists, every request and every live subscription does.

use reqwest::Method;
use serde_json::json;

use crate::support::{PASSWORD, TestCore, session_cookie, set_cookie};

fn not_signed_in() -> serde_json::Value {
    json!({ "code": "not_signed_in", "message": "Sign in with the admin password first." })
}

#[tokio::test]
async fn before_the_password_exists_the_api_and_its_live_updates_need_no_session() {
    let core = TestCore::start().await;
    let browser = core.anonymous();

    assert_eq!(browser.get("/api/v1/devices").await.0, 200);
    let mut live = browser.live().await;
    live.subscribe("devices").await;
    assert_eq!(live.next().await["kind"], "snapshot");
}

#[tokio::test]
async fn once_the_password_exists_a_request_without_a_session_is_refused() {
    let core = TestCore::signed_in().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let browser = core.anonymous();

    for path in [
        "/api/v1/devices",
        "/api/v1/wans",
        "/api/v1/setup",
        "/api/v1/system",
        "/api/v1/accounts",
        "/api/v1/openapi.json",
    ] {
        assert_eq!(browser.get(path).await, (401, not_signed_in()), "GET {path}");
    }
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    assert_eq!(browser.patch(&path, json!({ "spec": { "name": "x" } })).await, (401, not_signed_in()));
    assert_eq!(core.get("/api/v1/devices").await.1["items"][0]["spec"]["name"], "tablet", "nothing was renamed");
}

#[tokio::test]
async fn once_the_password_exists_a_live_subscription_without_a_session_is_refused() {
    let core = TestCore::signed_in().await;

    assert_eq!(core.anonymous().try_live().await.err(), Some(401));
}

#[tokio::test]
async fn the_browser_that_saved_the_password_is_signed_in_for_requests_and_live_updates() {
    let core = TestCore::signed_in().await;

    assert_eq!(core.get("/api/v1/devices").await, (200, json!({ "items": [] })));
    let mut live = core.live().await;
    live.subscribe("devices").await;
    assert_eq!(live.next().await, json!({ "topic": "devices", "kind": "snapshot", "items": [] }));
}

#[tokio::test]
async fn a_session_cookie_the_appliance_never_gave_is_no_session() {
    let core = TestCore::signed_in().await;
    let mut stranger = core.anonymous();
    stranger.session = Some("0".repeat(64));

    assert_eq!(stranger.get("/api/v1/devices").await, (401, not_signed_in()));
}

#[tokio::test]
async fn a_browser_with_no_session_signs_in_with_the_password() {
    let core = TestCore::signed_in().await;
    let mut browser = core.anonymous();

    let (status, body) = browser.sign_in(PASSWORD).await;

    assert_eq!((status, body), (204, serde_json::Value::Null));
    let session = browser.session.clone().expect("a session cookie");
    assert_ne!(Some(session), core.client.session, "a session of its own");
    assert_eq!(browser.get("/api/v1/devices").await.0, 200);
    assert!(browser.try_live().await.is_ok());
}

#[tokio::test]
async fn a_sign_in_sets_the_same_kind_of_cookie_as_saving_the_password() {
    let core = TestCore::signed_in().await;

    let response = core
        .anonymous()
        .write(Method::POST, "/api/v1/accounts/root/sessions")
        .json(&json!({ "password": PASSWORD }))
        .send()
        .await
        .unwrap();

    let token = session_cookie(&response).unwrap();
    assert_eq!(
        set_cookie(&response).unwrap(),
        format!("__Host-wrenway-session={token}; Path=/; Max-Age=34560000; HttpOnly; Secure; SameSite=Strict")
    );
}

#[tokio::test]
async fn a_wrong_password_signs_nobody_in() {
    let core = TestCore::signed_in().await;
    let mut browser = core.anonymous();

    let answer = browser.sign_in("otter-maple-canyon-ember-418").await;

    assert_eq!(answer, (401, json!({ "code": "wrong_password", "message": "Incorrect admin password." })));
    assert_eq!(browser.session, None, "no cookie");
    assert_eq!(browser.get("/api/v1/devices").await.0, 401);
}

#[tokio::test]
async fn before_the_password_exists_there_is_no_account_to_sign_in_to() {
    let core = TestCore::start().await;

    let answer = core.anonymous().sign_in(PASSWORD).await;

    assert_eq!(answer, (404, json!({ "code": "no_such_account", "message": "There is no account root." })));
}

#[tokio::test]
async fn every_answer_to_a_signed_in_browser_renews_its_cookie_for_another_400_days() {
    let core = TestCore::signed_in().await;
    let session = core.client.session.clone().unwrap();

    let response = core.client.request(Method::GET, "/api/v1/devices").send().await.unwrap();

    // A browser keeps a cookie at most 400 days from when it was last set, so one in use is never
    // dropped and nobody types the password again.
    assert_eq!(
        set_cookie(&response).unwrap(),
        format!("__Host-wrenway-session={session}; Path=/; Max-Age=34560000; HttpOnly; Secure; SameSite=Strict")
    );
}

#[tokio::test]
async fn an_answer_to_a_browser_with_no_session_sets_no_cookie() {
    let core = TestCore::start().await;

    let response = core.client.request(Method::GET, "/api/v1/devices").send().await.unwrap();

    assert_eq!(set_cookie(&response), None);
}

#[tokio::test]
async fn a_live_subscription_opened_before_the_password_existed_is_closed_once_it_exists() {
    let mut core = TestCore::start().await;
    let mut early = core.anonymous().live().await;
    early.subscribe("devices").await;
    assert_eq!(early.next().await["kind"], "snapshot");

    core.client.save_password(PASSWORD).await;
    core.report_lease("02:00:00:00:00:01", "tablet").await;

    assert_eq!(early.closed().await, Some(1008), "closed instead of hearing the device");
}

#[tokio::test]
async fn a_live_subscription_with_a_session_stays_open_once_the_password_exists() {
    let core = TestCore::signed_in().await;
    let mut live = core.live().await;
    live.subscribe("devices").await;
    live.next().await;

    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;

    assert_eq!(live.next().await, json!({ "topic": "devices", "kind": "changed", "item": device }));
}

#[tokio::test]
async fn the_check_and_setting_the_wan_by_hand_need_no_session_before_the_password_and_one_after() {
    let mut core = TestCore::start().await;
    let browser = core.anonymous();

    // The check page comes before the password: anyone setting up may read the WAN and set it.
    assert_eq!(browser.get("/api/v1/wans").await.0, 200);
    let (status, wan) = browser.patch("/api/v1/wans/1", json!({ "spec": { "port": 2 } })).await;
    assert_eq!((status, &wan["spec"]["port"]), (200, &json!(2)));

    core.client.save_password(PASSWORD).await;

    assert_eq!(browser.patch("/api/v1/wans/1", json!({ "spec": { "port": 3 } })).await, (401, not_signed_in()));
    let (status, wan) = core.patch("/api/v1/wans/1", json!({ "spec": { "port": 3 } })).await;
    assert_eq!((status, &wan["spec"]["port"]), (200, &json!(3)), "the signed-in browser still can");
}
