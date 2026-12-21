use std::time::Duration;

use serde_json::json;
use wrenway_hal::{Lease, Observation};

use crate::support::{PASSWORD, TestCore, eventually};

fn setup(step: &str, password_saved: bool, furthest_step: &str) -> serde_json::Value {
    json!({
        "spec": { "step": step },
        "status": {
            "steps": ["welcome", "check", "password", "scan", "devices", "ready"],
            "password_saved": password_saved,
            "furthest_step": furthest_step,
            "activated": false,
            "driven_by": null,
            "driven_by_this_device": false
        }
    })
}

#[tokio::test]
async fn a_fresh_appliance_is_at_the_welcome_step_with_no_password() {
    let core = TestCore::start().await;

    assert_eq!(core.get("/api/v1/setup").await, (200, setup("welcome", false, "welcome")));
}

#[tokio::test]
async fn the_wizard_goes_from_the_welcome_to_the_check_and_the_password_before_any_password_exists() {
    let core = TestCore::start().await;

    let check = core.patch("/api/v1/setup", json!({ "spec": { "step": "check" } })).await;
    assert_eq!(check, (200, setup("check", false, "check")));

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
    assert_eq!(core.get("/api/v1/setup").await.1, setup("welcome", false, "welcome"));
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
            "summary": "Activated",
            "same_as_now": true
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
    eventually("the device in the setup group", || {
        core.mock
            .reachability()
            .is_some_and(|r| r.groups.iter().any(|g| g.id == "setup" && g.devices == ["02:00:00:00:00:01"]))
    })
    .await;

    core.post("/api/v1/setup/activate", json!({})).await;

    let reachability = core.mock.reachability().unwrap();
    assert_eq!(reachability.black_hole, Vec::<String>::new());
    assert_eq!(reachability.default_group, "untrusted");
    assert!(reachability.groups.iter().all(|g| g.id != "setup"), "the setup group is gone, in the same hand-over");
    let home = reachability.groups.iter().find(|g| g.id == "home").unwrap();
    assert_eq!(home.devices, ["02:00:00:00:00:01"], "in Home, where it was found during setup");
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
async fn the_scan_step_comes_after_the_password_and_needs_it() {
    let mut core = TestCore::start().await;
    let refused = core.patch("/api/v1/setup", json!({ "spec": { "step": "scan" } })).await;
    assert_eq!((refused.0, &refused.1["code"]), (422, &json!("needs_password")));

    core.client.save_password(PASSWORD).await;
    let on = core.patch("/api/v1/setup", json!({ "spec": { "step": "scan" } })).await;

    assert_eq!(on, (200, setup("scan", true, "scan")));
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

// ---- the claim: internet only for the device driving setup ----

const TABLET: &str = "02:00:00:00:00:01";
const LAPTOP: &str = "02:00:00:00:00:02";

/// The devices in each access group (the setup group too, before Activate), and the black-holed ones, as
/// the HAL was last handed.
fn routed(core: &TestCore) -> serde_json::Value {
    let reachability = core.mock.reachability().unwrap();
    let mut groups = serde_json::Map::new();
    for group in reachability.groups {
        groups.insert(group.id, json!(group.devices));
    }
    json!({ "groups": groups, "black_hole": reachability.black_hole })
}

/// Before Activate with nobody driving setup: every device in the setup group, nobody black-holed.
fn in_setup(setup: &[&str]) -> serde_json::Value {
    json!({ "groups": { "home": [], "visitors": [], "untrusted": [], "infrastructure": [], "setup": setup }, "black_hole": [] })
}

#[tokio::test]
async fn before_the_password_is_saved_every_device_is_in_the_setup_group_and_nobody_drives_setup() {
    let core = TestCore::start().await;
    core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    core.report_lease(LAPTOP, "laptop").await;
    eventually("both devices handed", || {
        core.mock.reachability().is_some_and(|r| r.groups.iter().any(|g| g.id == "setup" && g.devices.len() == 2))
    })
    .await;

    assert_eq!(routed(&core), in_setup(&[TABLET, LAPTOP]));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["driven_by"], json!(null));
}

#[tokio::test]
async fn the_device_that_saves_the_password_drives_setup_and_alone_gets_internet_in_home() {
    let core = TestCore::start().await;
    let (tablet, mut on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    let laptop = core.report_lease(LAPTOP, "laptop").await;

    assert_eq!(on_the_tablet.save_password(PASSWORD).await.0, 201);

    assert_eq!(
        routed(&core),
        json!({ "groups": { "home": [TABLET], "visitors": [], "untrusted": [], "infrastructure": [], "setup": [LAPTOP] }, "black_hole": [] })
    );
    let home = core.mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "home").unwrap();
    assert!(home.internet && home.management, "Home's access: the internet and the management");
    assert_eq!(on_the_tablet.get("/api/v1/setup").await.1["status"]["driven_by"], tablet["id"]);
    let tablet = on_the_tablet.get(&format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap())).await.1;
    let laptop = on_the_tablet.get(&format!("/api/v1/devices/{}", laptop["id"].as_str().unwrap())).await.1;
    assert_eq!((&tablet["spec"]["group"], &tablet["spec"]["name"]), (&json!("home"), &json!("tablet")));
    assert_eq!(laptop["spec"]["group"], "home", "found during setup, it is in Home too, without its access");
}

#[tokio::test]
async fn a_password_saved_from_an_address_before_the_core_heard_its_lease_waits_for_it_and_that_device_drives_setup() {
    let core = TestCore::start().await;
    let mut on_the_tablet = core.client.from("127.0.2.1".parse().unwrap());
    let lease = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        core.mock.report(Observation::lease(Lease {
            hardware_address: TABLET.into(),
            ip_address: "127.0.2.1".into(),
            hostname: Some("tablet".into()),
            granted: None,
            asked_again: false,
            client: None,
        }));
    };

    let ((saved, _), ()) = tokio::join!(on_the_tablet.save_password(PASSWORD), lease);

    assert_eq!(saved, 201);
    let setup = on_the_tablet.get("/api/v1/setup").await.1;
    assert_eq!(setup["status"]["driven_by_this_device"], true, "{setup}");
    assert_eq!(
        routed(&core),
        json!({ "groups": { "home": [TABLET], "visitors": [], "untrusted": [], "infrastructure": [], "setup": [] }, "black_hole": [] })
    );
}

#[tokio::test]
async fn a_password_saved_from_no_device_the_appliance_can_tell_gives_nobody_internet() {
    let mut core = TestCore::start().await;
    core.report_lease(TABLET, "tablet").await;

    core.client.save_password(PASSWORD).await;

    assert_eq!(routed(&core), in_setup(&[TABLET]));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["driven_by"], json!(null));
}

#[tokio::test]
async fn the_device_driving_setup_keeps_its_internet_across_a_restart_and_nothing_else_is_routed() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let core = TestCore::start_on(&db).await;
    let (tablet, mut on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    core.report_lease(LAPTOP, "laptop").await;
    on_the_tablet.save_password(PASSWORD).await;
    let session = on_the_tablet.session.clone();
    drop(core);

    let mut restarted = TestCore::start_on(&db).await;
    restarted.client.session = session;

    assert_eq!(
        routed(&restarted),
        json!({ "groups": { "home": [TABLET], "visitors": [], "untrusted": [], "infrastructure": [], "setup": [LAPTOP] }, "black_hole": [] })
    );
    assert_eq!(restarted.get("/api/v1/setup").await.1["status"]["driven_by"], tablet["id"]);
}

#[tokio::test]
async fn from_activate_on_nobody_drives_setup_and_the_device_that_did_stays_in_home() {
    let core = TestCore::start().await;
    let (_, mut on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    core.report_lease(LAPTOP, "laptop").await;
    on_the_tablet.save_password(PASSWORD).await;

    assert_eq!(on_the_tablet.post("/api/v1/setup/activate", json!({})).await.0, 201);

    assert_eq!(on_the_tablet.get("/api/v1/setup").await.1["status"]["driven_by"], json!(null));
    assert_eq!(
        routed(&core),
        json!({ "groups": { "home": [TABLET, LAPTOP], "visitors": [], "untrusted": [], "infrastructure": [] }, "black_hole": [] })
    );
}

// ---- a takeover: one device drives setup at a time ----

/// The device's spec, as the API lists it.
async fn spec_of(client: &crate::support::Client, device: &serde_json::Value) -> serde_json::Value {
    client.get(&format!("/api/v1/devices/{}", device["id"].as_str().unwrap())).await.1["spec"].clone()
}

#[tokio::test]
async fn a_device_that_opens_setup_while_nobody_drives_it_takes_it_in_home_with_no_internet_yet() {
    let core = TestCore::start().await;
    let (tablet, on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    core.report_lease(LAPTOP, "laptop").await;

    let (status, setup) = on_the_tablet.post("/api/v1/setup/takeover", json!({})).await;

    assert_eq!(status, 200);
    assert_eq!(
        (&setup["status"]["driven_by"], &setup["status"]["driven_by_this_device"]),
        (&tablet["id"], &json!(true))
    );
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["driven_by_this_device"], false, "not from 127.0.0.1");
    assert_eq!(spec_of(&core.client, &tablet).await["group"], "home");
    assert_eq!(routed(&core), in_setup(&[TABLET, LAPTOP]), "no internet before the password");
}

#[tokio::test]
async fn before_the_password_a_second_device_takes_over_without_signing_in_and_the_first_hears_it_at_once() {
    let core = TestCore::start().await;
    let (tablet, on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    let (laptop, on_the_laptop) = core.device_browser(LAPTOP, "laptop", "127.0.2.2").await;
    on_the_tablet.post("/api/v1/setup/takeover", json!({})).await;
    let mut live = on_the_tablet.live().await;
    live.subscribe("setup").await;
    let first = live.next().await;
    assert_eq!(
        (&first["kind"], &first["items"][0]["status"]["driven_by_this_device"]),
        (&json!("snapshot"), &json!(true))
    );

    let (status, setup) = on_the_laptop.post("/api/v1/setup/takeover", json!({})).await;

    assert_eq!((status, &setup["status"]["driven_by"]), (200, &laptop["id"]));
    let heard = live.next().await;
    assert_eq!(heard["items"][0]["status"]["driven_by"], laptop["id"]);
    assert_eq!(heard["items"][0]["status"]["driven_by_this_device"], false, "the tablet no longer drives");
    assert_eq!(spec_of(&core.client, &tablet).await["group"], "home", "it keeps its group");
    assert_eq!(spec_of(&core.client, &laptop).await["group"], "home");
}

#[tokio::test]
async fn after_the_password_a_takeover_needs_it_and_the_first_device_loses_its_session_and_internet() {
    let mut core = TestCore::start().await;
    let (tablet, mut on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    let (laptop, mut on_the_laptop) = core.device_browser(LAPTOP, "laptop", "127.0.2.2").await;
    on_the_tablet.save_password(PASSWORD).await;
    on_the_tablet.patch("/api/v1/setup", json!({ "spec": { "step": "devices" } })).await;
    on_the_tablet
        .patch(
            &format!("/api/v1/devices/{}", laptop["id"].as_str().unwrap()),
            json!({ "spec": { "name": "Work laptop" } }),
        )
        .await;
    core.client.sign_in(PASSWORD).await;
    let mut live = on_the_tablet.live().await;
    live.subscribe("setup").await;
    live.next().await;

    assert_eq!(on_the_laptop.post("/api/v1/setup/takeover", json!({})).await.0, 401, "not signed in");
    on_the_laptop.sign_in(PASSWORD).await;
    let (status, setup) = on_the_laptop.post("/api/v1/setup/takeover", json!({})).await;

    assert_eq!(status, 200);
    assert_eq!(setup["status"]["driven_by"], laptop["id"]);
    assert_eq!(
        (&setup["spec"]["step"], &setup["status"]["furthest_step"]),
        (&json!("check"), &json!("devices")),
        "the wizard starts again"
    );
    assert_eq!(live.closed().await, Some(4001), "the tablet's live socket is closed: its session ended");
    assert_eq!(on_the_tablet.get("/api/v1/setup").await.0, 401, "the tablet is signed out");
    assert_eq!(
        routed(&core),
        json!({ "groups": { "home": [LAPTOP], "visitors": [], "untrusted": [], "infrastructure": [], "setup": [TABLET] }, "black_hole": [] })
    );
    assert_eq!(
        spec_of(&core.client, &tablet).await["group"],
        "home",
        "it keeps its group, without Home's access before Activate"
    );
    let laptop = spec_of(&core.client, &laptop).await;
    assert_eq!((&laptop["group"], &laptop["name"]), (&json!("home"), &json!("Work laptop")), "everything saved stays");
    assert_eq!(core.get("/api/v1/setup").await.0, 200, "a session started on no device stays signed in");
}

#[tokio::test]
async fn taking_setup_nobody_drives_keeps_the_wizard_where_it_is() {
    let mut core = TestCore::signed_in().await;
    core.patch("/api/v1/setup", json!({ "spec": { "step": "devices" } })).await;
    let (_, mut on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    on_the_tablet.session = None;
    on_the_tablet.sign_in(PASSWORD).await;

    let (status, setup) = on_the_tablet.post("/api/v1/setup/takeover", json!({})).await;

    assert_eq!((status, &setup["spec"]["step"]), (200, &json!("devices")));
    assert_eq!(core.client.sign_in(PASSWORD).await.0, 204);
}

#[tokio::test]
async fn once_the_appliance_is_activated_nobody_takes_setup_over() {
    let core = TestCore::activated().await;
    let (_, on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;

    let answer = on_the_tablet.post("/api/v1/setup/takeover", json!({})).await;

    let expected = json!({ "code": "activated", "message": "The appliance is activated: first boot is over." });
    assert_eq!(answer, (422, expected));
}
