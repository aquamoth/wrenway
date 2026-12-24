//! Sessions across the whole API: before the admin password exists nobody needs one; once it
//! exists, every request and every live subscription does.

use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{Client, PASSWORD, TestCore, session_cookie, set_cookie};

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
async fn after_five_wrong_passwords_not_even_the_right_one_is_looked_at_until_a_wait_is_over() {
    let core = TestCore::signed_in().await;
    let mut browser = core.anonymous();
    for _ in 0..5 {
        assert_eq!(browser.sign_in("otter-maple-canyon-ember-418").await.0, 401);
    }

    let (status, refusal) = browser.sign_in(PASSWORD).await;

    assert_eq!((status, refusal["code"].as_str()), (429, Some("too_many_passwords")));
    assert_eq!(refusal["message"], "Too many wrong passwords. Try again in 1 second.");
    assert_eq!(core.get("/api/v1/devices").await.0, 200, "who is signed in goes on");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(browser.sign_in(PASSWORD).await.0, 204);
    assert_eq!(browser.sign_in("otter-maple-canyon-ember-418").await.0, 401, "counted afresh");
}

#[tokio::test]
async fn a_sign_in_far_larger_than_a_password_isnt_read() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.anonymous().sign_in(&"x".repeat(20_000)).await;

    assert_eq!((status, refusal["code"].as_str()), (413, Some("too_large")));
}

#[tokio::test]
async fn only_a_page_of_the_address_itself_may_open_live_updates_in_a_browser() {
    let core = TestCore::signed_in().await;
    let own = core.client.base.clone();

    assert!(core.client.try_live_from(Some(&own)).await.is_ok());
    // The browser sends the session's cookie from the second too: it counts the two as one site.
    for other in ["https://www.example.com", "https://laptop.example.ts.net", "null"] {
        assert_eq!(core.client.try_live_from(Some(other)).await.err(), Some(403), "{other}");
    }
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

/// Signs `browser` in with a sign-in handed over, keeping the session it gives.
async fn sign_in_handed(browser: &mut Client, token: &str) -> (u16, Value) {
    let response = browser
        .write(Method::POST, "/api/v1/accounts/root/sessions")
        .json(&json!({ "handoff": token }))
        .send()
        .await
        .unwrap();
    if let Some(session) = session_cookie(&response) {
        browser.session = Some(session);
    }
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn handoff_refused() -> Value {
    json!({
        "code": "handoff_refused",
        "message": "The router's address changed, and the sign-in can't be carried over. Sign in again."
    })
}

#[tokio::test]
async fn a_page_hands_a_sign_in_to_itself_at_its_devices_new_address_once() {
    let core = TestCore::signed_in().await;
    let (_, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;

    let (status, handoff) = on_the_tablet.post("/api/v1/accounts/root/handoffs", Value::Null).await;

    assert_eq!(status, 201, "{handoff}");
    assert_eq!(handoff["lasts_seconds"], 600);
    let token = handoff["token"].as_str().unwrap().to_string();
    // The tablet takes an address in another subnet, and its page opens there with no session.
    core.report_lease_at("02:00:00:00:00:01", "tablet", "127.0.2.3").await;
    let mut there = core.anonymous().from("127.0.2.3".parse().unwrap());
    assert_eq!(sign_in_handed(&mut there, &token).await, (204, Value::Null));
    assert_eq!(there.get("/api/v1/devices").await.0, 200, "signed in");
    assert_ne!(there.session, on_the_tablet.session, "a session of its own");

    let mut again = core.anonymous().from("127.0.2.3".parse().unwrap());
    assert_eq!(sign_in_handed(&mut again, &token).await, (401, handoff_refused()), "once only");
    assert_eq!(again.session, None);
}

#[tokio::test]
async fn a_handed_over_sign_in_that_reached_another_device_is_refused_there_and_used_up() {
    let core = TestCore::signed_in().await;
    let (_, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    core.report_lease_at("02:00:00:00:00:02", "laptop", "127.0.2.2").await;
    let token = on_the_tablet.post("/api/v1/accounts/root/handoffs", Value::Null).await.1["token"]
        .as_str()
        .unwrap()
        .to_string();

    let mut on_the_laptop = core.anonymous().from("127.0.2.2".parse().unwrap());
    assert_eq!(sign_in_handed(&mut on_the_laptop, &token).await, (401, handoff_refused()));
    assert_eq!(on_the_laptop.get("/api/v1/devices").await.0, 401);

    let mut tablet = core.anonymous().from("127.0.2.1".parse().unwrap());
    assert_eq!(sign_in_handed(&mut tablet, &token).await, (401, handoff_refused()), "used up");
    let mut nowhere = core.anonymous();
    assert_eq!(sign_in_handed(&mut nowhere, &"0".repeat(64)).await, (401, handoff_refused()), "never handed");
}

#[tokio::test]
async fn a_sign_in_is_handed_only_to_a_device_the_router_can_tell_and_only_when_signed_in() {
    let core = TestCore::signed_in().await;

    let (status, body) = core.post("/api/v1/accounts/root/handoffs", Value::Null).await;

    assert_eq!((status, body["code"].as_str()), (422, Some("unknown_device")), "{body}");
    assert_eq!(core.anonymous().post("/api/v1/accounts/root/handoffs", Value::Null).await, (401, not_signed_in()));
}

#[tokio::test]
async fn a_sign_in_takes_the_password_or_a_handoff_never_both_nor_neither() {
    let core = TestCore::signed_in().await;

    for body in [json!({}), json!({ "password": PASSWORD, "handoff": "0" })] {
        let response =
            core.anonymous().write(Method::POST, "/api/v1/accounts/root/sessions").json(&body).send().await.unwrap();
        assert_eq!(response.status().as_u16(), 422, "{body}");
        assert_eq!(response.json::<Value>().await.unwrap()["code"], "password_or_handoff");
    }
}
