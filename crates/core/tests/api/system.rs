use serde_json::json;
use wrenway_hal::mock::Call;

use crate::support::{PASSWORD, TestCore};

#[tokio::test]
async fn the_system_names_the_installed_version_and_nothing_about_updates() {
    let core = TestCore::start().await;

    let expected = json!({ "status": { "version": env!("CARGO_PKG_VERSION"), "live": false, "disks": [], "card": null, "plugins": true, "wifi_unusable": false } });
    assert_eq!(core.get("/api/v1/system").await, (200, expected));
}

#[tokio::test]
async fn the_system_says_it_runs_live_when_its_hal_says_the_box_runs_from_the_install_stick() {
    let core = TestCore::running_live().await;

    let (status, system) = core.get("/api/v1/system").await;

    assert_eq!((status, &system["status"]["live"]), (200, &json!(true)));
}

#[tokio::test]
async fn the_system_says_when_its_wifi_card_cant_serve_a_wifi() {
    let core = TestCore::on_box(|hal| hal.set_radio_unusable(true)).await;

    assert_eq!(core.get("/api/v1/system").await.1["status"]["wifi_unusable"], json!(true));
}

#[tokio::test]
async fn the_system_says_whether_the_router_takes_plugins() {
    let small = TestCore::on_box(|hal| hal.set_plugins(false)).await;
    let live = TestCore::running_live().await;

    assert_eq!(small.get("/api/v1/system").await.1["status"]["plugins"], json!(false));
    assert_eq!(live.get("/api/v1/system").await.1["status"]["plugins"], json!(false));
}

#[tokio::test]
async fn the_system_says_why_the_card_couldnt_take_its_layout_and_that_it_isnt_live() {
    let core = TestCore::on_box(|hal| hal.set_card(Some(wrenway_hal::CardProblem::TooSmall))).await;

    let (status, system) = core.get("/api/v1/system").await;

    assert_eq!(status, 200);
    assert_eq!(system["status"]["card"], json!("too_small"));
    assert_eq!((&system["status"]["live"], &system["status"]["disks"]), (&json!(false), &json!([])));
}

#[tokio::test]
async fn a_restart_has_the_hal_reboot_the_box_and_is_no_revision() {
    let core = TestCore::activated().await;
    let (_, before) = core.get("/api/v1/revisions").await;

    let answer = core.post("/api/v1/system/restart", json!({})).await;

    assert_eq!(answer, (202, serde_json::Value::Null));
    assert_eq!(core.mock.calls().last(), Some(&Call::Reboot));
    assert_eq!(core.get("/api/v1/revisions").await, (200, before), "History doesn't list it");
}

#[tokio::test]
async fn a_restart_needs_a_session() {
    let core = TestCore::signed_in().await;

    let (status, refused) = core.anonymous().post("/api/v1/system/restart", json!({})).await;

    assert_eq!((status, refused["code"].as_str()), (401, Some("not_signed_in")));
    assert!(!core.mock.calls().contains(&Call::Reboot));
}

#[tokio::test]
async fn a_factory_reset_with_a_wrong_password_is_refused_and_nothing_happens() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;

    let (status, refused) = core.post("/api/v1/system/factory-reset", json!({ "password": "not-the-password" })).await;

    assert_eq!((status, refused["code"].as_str()), (401, Some("wrong_password")));
    assert!(!dir.path().join("factory-reset").exists(), "no factory reset is under way");
    assert_eq!(core.get("/api/v1/setup").await.0, 200, "the session is kept, and the core serves on");
}

#[tokio::test]
async fn a_factory_reset_before_the_admin_password_is_saved_is_refused() {
    let core = TestCore::start().await;

    let (status, refused) = core.post("/api/v1/system/factory-reset", json!({ "password": PASSWORD })).await;

    assert_eq!((status, refused["code"].as_str()), (401, Some("wrong_password")));
}

#[tokio::test]
async fn a_factory_reset_with_the_password_is_under_way_once_answered_and_the_hal_is_told_only_after_the_core_stops() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;

    let answer = core.post("/api/v1/system/factory-reset", json!({ "password": PASSWORD })).await;

    assert_eq!(answer, (202, serde_json::Value::Null));
    assert!(dir.path().join("factory-reset").exists(), "the factory reset is under way, across a power cut too");
    let calls = core.mock.calls();
    assert!(!calls.contains(&Call::FactoryReset) && !calls.contains(&Call::PowerOff), "{calls:?}");
}
