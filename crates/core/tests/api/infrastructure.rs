//! `/api/v1/infrastructure` and its scan, and `/api/v1/jobs`: the scan reads whatever answers SNMP
//! in its range, here things on the computer's loopback.

use serde_json::{Value, json};

use crate::support::{Kind, TestCore};

/// The items of a collection, by their `spec.name`, sorted.
fn names(list: &Value) -> Vec<String> {
    let mut names: Vec<String> =
        list["items"].as_array().unwrap().iter().map(|i| i["spec"]["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    names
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
            "spec": { "kind": "switch", "name": "hall-switch" },
            "status": {
                "model": "Example GS-8",
                "hardware_address": "02:00:00:00:00:21",
                "ip_address": "127.0.5.2",
                "adoptable": false,
                "first_seen": switch["status"]["first_seen"],
                "last_seen": switch["status"]["last_seen"],
            }
        })
    );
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
    assert_eq!(core.get("/api/v1/infrastructure").await.1["items"], json!([]), "a printer lists only as a device");
    // Before Activate every device is black-holed, by its hardware address.
    assert_eq!(core.mock.reachability().unwrap().black_hole, vec!["02:00:00:00:00:31".to_string()]);
}

#[tokio::test]
async fn the_jobs_progress_and_what_it_finds_arrive_on_the_live_updates() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    let mut live = core.live().await;
    live.subscribe("jobs").await;
    assert_eq!(live.next().await, json!({ "topic": "jobs", "kind": "snapshot", "items": [] }));
    live.subscribe("infrastructure").await;
    assert_eq!(live.next().await, json!({ "topic": "infrastructure", "kind": "snapshot", "items": [] }));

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
    let found: Vec<&Value> = heard.iter().filter(|m| m["topic"] == "infrastructure").collect();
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
async fn a_switch_or_a_job_that_does_not_exist_is_not_found() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.get("/api/v1/infrastructure/9").await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_infrastructure")));
    let (status, refusal) = core.get("/api/v1/jobs/9").await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_job")));
}

#[tokio::test]
async fn once_the_password_exists_a_scan_needs_a_session() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.anonymous().post("/api/v1/infrastructure/scan", json!({})).await;

    assert_eq!((status, refusal["code"].as_str()), (401, Some("not_signed_in")));
    assert_eq!(core.get("/api/v1/jobs").await.1, json!({ "items": [] }));
}
