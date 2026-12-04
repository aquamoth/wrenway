//! `/api/v1/infrastructure` and its scan, and `/api/v1/jobs`: the scan reads whatever answers SNMP
//! in its range, here things on the computer's loopback.

use serde_json::{Value, json};

use wrenway_hal::{Observation, Presence};

use crate::support::{Kind, TestCore};

/// The names of the switches and access points a scan found in a list of infrastructure, in order of
/// name: the appliance and the inferred switches left out.
fn names(list: &Value) -> Vec<String> {
    let mut names: Vec<String> =
        scanned(list).iter().map(|i| i["spec"]["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    names
}

/// The switches and access points a scan found in a list of infrastructure: the appliance and the
/// inferred switches left out.
fn scanned(list: &Value) -> Vec<Value> {
    let set_up_by_hand = |item: &&Value| ["switch", "access_point"].contains(&item["spec"]["kind"].as_str().unwrap());
    list["items"].as_array().unwrap().iter().filter(set_up_by_hand).cloned().collect()
}

/// The hardware addresses the HAL was last handed in the setup group (none once it is gone).
fn in_setup(core: &TestCore) -> Vec<String> {
    let reachability = core.mock.reachability().unwrap();
    reachability.groups.into_iter().find(|g| g.id == "setup").map(|g| g.devices).unwrap_or_default()
}

#[tokio::test]
async fn a_scan_answers_202_with_a_job_and_lists_the_switches_and_access_points_that_answer() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;

    let (status, job) = core.post("/api/v1/infrastructure/scan", json!({})).await;

    assert_eq!(status, 202);
    assert_eq!(job["status"]["kind"], "scan");
    assert_eq!(job["status"]["state"], "running");
    assert_eq!(job["status"]["progress"], json!({ "done": 0, "total": 14 }));
    assert_eq!(job["status"]["started_by"], json!({ "account": "root", "via": "web" }));
    let path = format!("/api/v1/jobs/{}", job["id"].as_str().unwrap());
    let done = core.get_until(&path, |job| job["status"]["state"] != "running").await;
    assert_eq!(done["status"]["state"], "done");
    assert_eq!(done["status"]["progress"], json!({ "done": 14, "total": 14 }));
    assert_eq!(done["status"]["result"]["infrastructure"].as_array().unwrap().len(), 2);

    let (status, list) = core.get("/api/v1/infrastructure").await;
    assert_eq!(status, 200);
    let switch = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == "hall-switch").unwrap();
    assert_eq!(
        switch,
        &json!({
            "id": switch["id"],
            "spec": { "kind": "switch", "name": "hall-switch", "group": "untrusted", "trusted": false },
            "status": {
                "model": "Example GS-8",
                "hardware_address": "02:00:00:00:00:21",
                "ip_address": "127.0.5.2",
                "online": false,
                "adoptable": false,
                "check": "unchecked",
                "first_seen": switch["status"]["first_seen"],
                "last_seen": switch["status"]["last_seen"],
                "ports": [],
                "hand_setup": switch["status"]["hand_setup"],
            }
        })
    );
    // Not trusted yet, so its ports aren't read: every hand-setup step but its ports by role.
    let steps = &switch["status"]["hand_setup"];
    assert_eq!((&steps["trunks"], &steps["mab"], &steps["untagged"]), (&json!([]), &json!([]), &json!([])));
    assert_eq!((&steps["radius_port"], &steps["disconnect_port"]), (&json!(1812), &json!(3799)));
    let access_point = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == "attic-ap").unwrap();
    assert_eq!(access_point["spec"]["kind"], "access_point");
    let (status, read) = core.get(&format!("/api/v1/infrastructure/{}", switch["id"].as_str().unwrap())).await;
    assert_eq!((status, &read), (200, switch));
    assert_eq!(core.get("/api/v1/devices").await.1["items"], json!([]), "a switch is no device");
}

#[tokio::test]
async fn a_device_with_a_fixed_address_that_only_the_scan_finds_is_listed_among_the_devices_in_untrusted() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.4", Kind::Printer, "02:00:00:00:00:31", "office-printer", "Example LP-1").await;

    let job = core.scanned().await;

    let (_, devices) = core.get("/api/v1/devices").await;
    let printer = &devices["items"][0];
    assert_eq!(printer["spec"], json!({ "name": "office-printer", "group": "untrusted", "paused": false }));
    assert_eq!(printer["status"]["hardware_addresses"], json!(["02:00:00:00:00:31"]));
    assert_eq!(printer["status"]["ip_address"], "127.0.5.4");
    assert_eq!(job["status"]["result"], json!({ "infrastructure": [], "devices": [printer["id"]] }));
    assert_eq!(
        scanned(&core.get("/api/v1/infrastructure").await.1),
        Vec::<Value>::new(),
        "a printer lists only as a device"
    );
    // Before Activate every device is in the setup group, by its hardware address.
    assert_eq!(in_setup(&core), ["02:00:00:00:00:31"]);
}

#[tokio::test]
async fn the_jobs_progress_and_what_it_finds_arrive_on_the_live_updates() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    let mut live = core.live().await;
    live.subscribe("jobs").await;
    assert_eq!(live.next().await, json!({ "topic": "jobs", "kind": "snapshot", "items": [] }));
    live.subscribe("infrastructure").await;
    let first = live.next().await;
    assert_eq!(first["kind"], "snapshot");
    assert_eq!(scanned(&first), Vec::<Value>::new(), "nothing found yet: only the router");

    let (_, job) = core.post("/api/v1/infrastructure/scan", json!({})).await;

    let mut heard = Vec::new();
    loop {
        let message = live.next().await;
        let ended = message["topic"] == "jobs" && message["item"]["status"]["state"] != "running";
        heard.push(message);
        if ended {
            break;
        }
    }
    let jobs: Vec<&Value> = heard.iter().filter(|m| m["topic"] == "jobs").collect();
    assert_eq!(jobs[0], &json!({ "topic": "jobs", "kind": "changed", "item": job }), "first as it started");
    assert!(jobs.len() > 2, "then as it went, and as it ended");
    assert_eq!(jobs.last().unwrap()["item"]["status"]["state"], "done");
    let found: Vec<&Value> =
        heard.iter().filter(|m| m["topic"] == "infrastructure" && m["item"]["spec"]["kind"] == "switch").collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["kind"], "changed");
    assert_eq!(found[0]["item"]["spec"]["name"], "hall-switch");
}

#[tokio::test]
async fn scanning_again_finds_what_was_connected_since_and_keeps_what_it_found_before() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    let first = core.scanned().await;

    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;
    let second = core.scanned().await;

    assert_ne!(second["id"], first["id"]);
    assert_eq!(names(&core.get("/api/v1/infrastructure").await.1), ["attic-ap", "hall-switch"]);
    let (_, jobs) = core.get("/api/v1/jobs").await;
    assert_eq!(jobs["items"], json!([first, second]), "both jobs, oldest first");
}

#[tokio::test]
async fn what_a_scan_found_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let (switch, printer) = {
        let mut core = TestCore::start_on(&db).await;
        core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
        core.answering("127.0.5.4", Kind::Printer, "02:00:00:00:00:31", "office-printer", "Example LP-1").await;
        core.scanned().await;
        (core.get("/api/v1/infrastructure").await.1, core.get("/api/v1/devices").await.1)
    };

    let core = TestCore::start_on(&db).await;

    assert_eq!(core.get("/api/v1/infrastructure").await.1, switch);
    assert_eq!(core.get("/api/v1/devices").await.1, printer);
    assert_eq!(core.get("/api/v1/jobs").await.1, json!({ "items": [] }), "jobs are kept only while it runs");
}

#[tokio::test]
async fn a_switch_or_access_point_that_does_not_exist_is_not_found() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.get("/api/v1/infrastructure/9").await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_infrastructure")));
}

#[tokio::test]
async fn once_the_password_exists_a_scan_needs_a_session() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.anonymous().post("/api/v1/infrastructure/scan", json!({})).await;

    assert_eq!((status, refusal["code"].as_str()), (401, Some("not_signed_in")));
    assert_eq!(core.get("/api/v1/jobs").await.1, json!({ "items": [] }));
}

/// The switch the scan found, as the API lists it, and its path.
async fn scanned_switch(core: &mut TestCore) -> (Value, String) {
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    core.scanned().await;
    let switch = core.get("/api/v1/infrastructure").await.1["items"][0].clone();
    let path = format!("/api/v1/infrastructure/{}", switch["id"].as_str().unwrap());
    (switch, path)
}

#[tokio::test]
async fn trust_is_refused_until_the_appliance_has_read_the_switch_over_snmp_and_then_makes_it_reported() {
    let mut core = TestCore::signed_in().await;
    let (switch, path) = scanned_switch(&mut core).await;

    let (status, refusal) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("not_checked")));
    assert_eq!(core.get(&path).await.1, switch, "nothing changed");

    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("passed")));
    assert_eq!(core.get(&path).await.1, checked);

    let (status, trusted) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!(status, 200);
    assert_eq!(
        trusted["spec"],
        json!({ "kind": "switch", "name": "hall-switch", "group": "untrusted", "trusted": true })
    );
}

#[tokio::test]
async fn a_switch_is_reachable_while_the_hal_sees_it_on_the_network_and_clients_hear_each_change() {
    let mut core = TestCore::signed_in().await;
    let (switch, path) = scanned_switch(&mut core).await;
    assert_eq!(switch["status"]["online"], false);
    let mut live = core.live().await;
    live.subscribe("infrastructure").await;
    assert_eq!(live.next().await["kind"], "snapshot");

    core.mock.report(Observation::presence(Presence { hardware_address: "02:00:00:00:00:21".into(), online: true }));

    let changed = live.next().await;
    assert_eq!((&changed["kind"], &changed["item"]["status"]["online"]), (&json!("changed"), &json!(true)));
    assert_eq!(core.get(&path).await.1, changed["item"]);
    core.mock.report(Observation::presence(Presence { hardware_address: "02:00:00:00:00:21".into(), online: false }));
    assert_eq!(live.next().await["item"]["status"]["online"], false);
}

#[tokio::test]
async fn the_check_of_a_switch_that_no_longer_answers_fails() {
    let mut core = TestCore::signed_in().await;
    let (_, path) = scanned_switch(&mut core).await;
    assert_eq!(core.post(&format!("{path}/check"), json!({})).await.1["status"]["check"], "passed");

    core.stop_answering();

    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("failed")));
    let (status, refusal) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("not_checked")), "the latest check counts");
    let (status, refusal) = core.post("/api/v1/infrastructure/9/check", json!({})).await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_infrastructure")));
}

#[tokio::test]
async fn a_switch_is_named_in_place_and_sent_to_the_black_hole_and_stays_in_the_setup_group_until_activate() {
    let mut core = TestCore::signed_in().await;
    let (_, path) = scanned_switch(&mut core).await;
    // In Untrusted, it is in the setup group at the HAL before Activate, as every device is.
    assert_eq!(in_setup(&core), ["02:00:00:00:00:21"]);

    let (status, named) = core.patch(&path, json!({ "spec": { "name": "Hall switch" } })).await;
    assert_eq!((status, &named["spec"]["name"]), (200, &json!("Hall switch")));
    let (status, holed) = core.patch(&path, json!({ "spec": { "group": "black_hole" } })).await;
    assert_eq!((status, &holed["spec"]["group"]), (200, &json!("black_hole")));

    // Nobody is black-holed before Activate: the Black hole takes effect then.
    assert_eq!(core.mock.reachability().unwrap().black_hole, Vec::<String>::new());
    assert_eq!(in_setup(&core), ["02:00:00:00:00:21"]);
    let (status, refusal) = core.patch(&path, json!({ "spec": { "kind": "access_point" } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_request")), "its kind is the scan's");
    let (status, refusal) = core.patch(&path, json!({ "spec": { "name": " " } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_name")));
}

#[tokio::test]
async fn names_trust_and_the_black_hole_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let (switch, access_point) = {
        let mut core = TestCore::start_on(&db).await;
        core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
        core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;
        core.scanned().await;
        let items = core.get("/api/v1/infrastructure").await.1["items"].clone();
        let path = |name: &str| {
            let item = items.as_array().unwrap().iter().find(|i| i["spec"]["name"] == name).unwrap();
            format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap())
        };
        let (switch, access_point) = (path("hall-switch"), path("attic-ap"));
        core.post(&format!("{access_point}/check"), json!({})).await;
        core.patch(&access_point, json!({ "spec": { "name": "Attic", "trusted": true } })).await;
        core.patch(&switch, json!({ "spec": { "group": "black_hole" } })).await;
        (core.get(&switch).await.1, core.get(&access_point).await.1)
    };

    let core = TestCore::start_on(&db).await;

    let path = |item: &Value| format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap());
    assert_eq!(core.get(&path(&switch)).await.1["spec"], switch["spec"]);
    assert_eq!(
        core.get(&path(&access_point)).await.1["spec"],
        json!({ "kind": "access_point", "name": "Attic", "group": "untrusted", "trusted": true })
    );
    assert_eq!(
        core.get(&path(&access_point)).await.1["status"]["check"],
        "unchecked",
        "checks are kept only while it runs"
    );
    assert_eq!(in_setup(&core), ["02:00:00:00:00:21", "02:00:00:00:00:22"], "both in the setup group until Activate");
}

#[tokio::test]
async fn after_activate_a_change_to_a_switch_is_a_revision_and_a_changeset_previews_and_makes_it() {
    let mut core = TestCore::activated().await;
    let (switch, path) = scanned_switch(&mut core).await;
    let id = switch["id"].as_str().unwrap();
    let operations = json!([{ "op": "update_infrastructure", "id": id, "spec": { "group": "black_hole" } }]);

    let (status, preview) =
        core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["status"]["summary"], "Moved switch \"hall-switch\" to Black hole");
    let diff = &preview["status"]["diff"];
    assert_eq!(diff.as_array().unwrap().len(), 1);
    assert_eq!((&diff[0]["resource"], &diff[0]["id"]), (&json!("infrastructure"), &json!(id)));
    assert_eq!(diff[0]["after"]["spec"]["group"], "black_hole");
    assert_eq!(core.get(&path).await.1, switch, "a preview changes nothing");

    let (status, applied) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;
    assert_eq!(status, 201, "{applied}");
    assert_eq!(core.get(&path).await.1["spec"]["group"], "black_hole");
    assert_eq!(core.mock.reachability().unwrap().black_hole, ["02:00:00:00:00:21"]);

    core.patch(&path, json!({ "spec": { "name": "Hall switch" } })).await;
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let summaries: Vec<&str> =
        revisions["items"].as_array().unwrap().iter().map(|r| r["status"]["summary"].as_str().unwrap()).collect();
    assert_eq!(
        summaries,
        [
            "Renamed switch \"hall-switch\" to \"Hall switch\"",
            "Moved switch \"hall-switch\" to Black hole",
            "Activated"
        ]
    );
}

#[tokio::test]
async fn an_access_point_that_asked_for_an_address_is_listed_only_as_infrastructure_once_a_scan_finds_it() {
    let mut core = TestCore::signed_in().await;
    core.report_lease("02:00:00:00:00:22", "attic-ap").await;
    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;

    core.scanned().await;

    assert_eq!(core.get("/api/v1/devices").await.1, json!({ "items": [] }));
    assert_eq!(names(&core.get("/api/v1/infrastructure").await.1), ["attic-ap"]);
    // At the HAL it is placed once, as infrastructure: in the setup group, until Activate.
    assert_eq!(in_setup(&core), ["02:00:00:00:00:22"]);
    assert_eq!(core.mock.reachability().unwrap().black_hole, Vec::<String>::new());
}
