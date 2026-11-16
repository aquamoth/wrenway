use serde_json::json;

use crate::support::{PASSWORD, TestCore};

fn setup(step: &str, password_saved: bool, furthest_step: &str) -> serde_json::Value {
    json!({ "spec": { "step": step }, "status": { "password_saved": password_saved, "furthest_step": furthest_step } })
}

#[tokio::test]
async fn a_fresh_appliance_is_at_the_check_step_with_no_password() {
    let core = TestCore::start().await;

    assert_eq!(core.get("/api/v1/setup").await, (200, setup("check", false, "check")));
}

#[tokio::test]
async fn the_wizard_goes_from_the_check_to_the_password_before_any_password_exists() {
    let core = TestCore::start().await;

    let answer = core.patch("/api/v1/setup", json!({ "spec": { "step": "password" } })).await;

    assert_eq!(answer, (200, setup("password", false, "password")));
    let back = core.patch("/api/v1/setup", json!({ "spec": { "step": "check" } })).await;
    assert_eq!(back, (200, setup("check", false, "password")));
}

#[tokio::test]
async fn the_wizard_can_not_go_past_the_password_before_it_is_saved() {
    let core = TestCore::start().await;

    let answer = core.patch("/api/v1/setup", json!({ "spec": { "step": "ready" } })).await;

    let expected = json!({ "code": "needs_password", "message": "The admin password comes first: save it to go on." });
    assert_eq!(answer, (422, expected));
    assert_eq!(core.get("/api/v1/setup").await.1, setup("check", false, "check"));
}

#[tokio::test]
async fn once_the_password_is_saved_the_wizard_moves_on_and_keeps_the_furthest_step() {
    let core = TestCore::signed_in().await;

    let on = core.patch("/api/v1/setup", json!({ "spec": { "step": "ready" } })).await;
    assert_eq!(on, (200, setup("ready", true, "ready")));

    let back = core.patch("/api/v1/setup", json!({ "spec": { "step": "password" } })).await;
    assert_eq!(back, (200, setup("password", true, "ready")), "Forward can go back up to ready");
    assert_eq!(core.get("/api/v1/setup").await, back);
}

#[tokio::test]
async fn a_step_the_wizard_does_not_have_is_refused() {
    let core = TestCore::start().await;

    let (status, error) = core.patch("/api/v1/setup", json!({ "spec": { "step": "nowhere" } })).await;

    assert_eq!(status, 422);
    assert_eq!(error["code"], "invalid_request");
}

#[tokio::test]
async fn after_a_restart_the_wizard_resumes_at_its_step_with_the_password_and_the_session_kept() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    core.client.save_password(PASSWORD).await;
    core.patch("/api/v1/setup", json!({ "spec": { "step": "ready" } })).await;
    let session = core.client.session.clone();
    drop(core);

    let mut restarted = TestCore::start_on(&db).await;
    restarted.client.session = session;

    assert_eq!(restarted.get("/api/v1/setup").await, (200, setup("ready", true, "ready")), "still signed in");
    assert_eq!(restarted.anonymous().get("/api/v1/setup").await.0, 401, "still needs a session");
    assert_eq!(restarted.anonymous().sign_in(PASSWORD).await.0, 204, "the password still signs in");
}

#[tokio::test]
async fn the_devices_step_comes_between_the_password_and_ready_and_needs_the_password() {
    let mut core = TestCore::start().await;
    let refused = core.patch("/api/v1/setup", json!({ "spec": { "step": "devices" } })).await;
    assert_eq!((refused.0, &refused.1["code"]), (422, &json!("needs_password")));

    core.client.save_password(PASSWORD).await;
    let on = core.patch("/api/v1/setup", json!({ "spec": { "step": "devices" } })).await;

    assert_eq!(on, (200, setup("devices", true, "devices")));
    let back = core.patch("/api/v1/setup", json!({ "spec": { "step": "password" } })).await;
    assert_eq!(back, (200, setup("password", true, "devices")), "Forward goes back up to the devices step");
}
