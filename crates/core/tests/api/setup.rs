use serde_json::json;

use crate::support::{PASSWORD, TestCore, eventually};

fn setup(step: &str, password_saved: bool, furthest_step: &str) -> serde_json::Value {
    json!({
        "spec": { "step": step },
        "status": { "password_saved": password_saved, "furthest_step": furthest_step, "activated": false }
    })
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

// ---- Activate ----

#[tokio::test]
async fn activate_is_refused_before_the_admin_password_exists_with_a_clear_error() {
    let core = TestCore::start().await;

    let answer = core.post("/api/v1/setup/activate", json!({})).await;

    let expected = json!({ "code": "needs_password", "message": "Activate needs the admin password: save it first." });
    assert_eq!(answer, (422, expected));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["activated"], false);
}

#[tokio::test]
async fn activate_with_no_wan_and_no_internet_makes_revision_1_with_when_who_and_a_summary() {
    let core = TestCore::signed_in().await;
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["activated"], false);

    let answer = core.post("/api/v1/setup/activate", json!({})).await;

    // The mock HAL's clock stands at 2030-01-01T00:00:00Z.
    let revision = json!({
        "id": "1",
        "status": {
            "made_at": "2030-01-01T00:00:00Z",
            "made_by": { "account": "root", "via": "web" },
            "summary": "Activated"
        }
    });
    assert_eq!(answer, (201, revision));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["activated"], true);
    assert_eq!(core.get("/api/v1/wans").await.1["items"][0]["spec"]["port"], json!(null));
}

#[tokio::test]
async fn after_activate_the_hal_routes_a_device_as_its_access_group_says() {
    let core = TestCore::signed_in().await;
    core.report_lease("02:00:00:00:00:01", "tablet").await;
    eventually("the device black-holed", || {
        core.mock.reachability().is_some_and(|r| r.black_hole == ["02:00:00:00:00:01"])
    })
    .await;

    core.post("/api/v1/setup/activate", json!({})).await;

    let reachability = core.mock.reachability().unwrap();
    assert_eq!(reachability.black_hole, Vec::<String>::new());
    let untrusted = reachability.groups.iter().find(|g| g.id == "untrusted").unwrap();
    assert_eq!(untrusted.devices, ["02:00:00:00:00:01"]);
}

#[tokio::test]
async fn activate_runs_once_and_the_wizard_does_not_move_after_it() {
    let core = TestCore::activated().await;

    let again = core.post("/api/v1/setup/activate", json!({})).await;
    let moved = core.patch("/api/v1/setup", json!({ "spec": { "step": "check" } })).await;

    let expected = json!({ "code": "activated", "message": "The appliance is activated already: Activate runs once." });
    assert_eq!(again, (409, expected));
    let expected = json!({ "code": "activated", "message": "The appliance is activated: first boot is over." });
    assert_eq!(moved, (422, expected));
}

#[tokio::test]
async fn activate_needs_a_session_once_the_password_is_saved() {
    let core = TestCore::signed_in().await;

    let (status, error) = core.anonymous().post("/api/v1/setup/activate", json!({})).await;

    assert_eq!((status, &error["code"]), (401, &json!("not_signed_in")));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["activated"], false);
}

#[tokio::test]
async fn after_a_restart_the_appliance_is_still_activated() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    core.client.save_password(PASSWORD).await;
    core.post("/api/v1/setup/activate", json!({})).await;
    let (session, handed) = (core.client.session.clone(), core.mock.reachability());
    drop(core);

    let mut restarted = TestCore::start_on(&db).await;
    restarted.client.session = session;

    assert_eq!(restarted.get("/api/v1/setup").await.1["status"]["activated"], true);
    assert_eq!(restarted.mock.reachability(), handed, "the same reachability, handed again");
    assert_eq!(restarted.post("/api/v1/setup/activate", json!({})).await.0, 409);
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
