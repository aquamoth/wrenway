//! The configuration file: downloading it with the admin password, and restoring one, before the
//! admin password is saved, signed in, and from the recovery. A restore writes its snapshot next to
//! the store, and a core started again on that store has it in place.

use std::path::Path;

use jiff::SignedDuration;
use serde_json::{Value, json};
use wrenway_core::{configuration, snapshot::Snapshot};
use wrenway_hal::{Heard, HeardAddress, Observation, mock::Call};

use crate::support::{PASSWORD, TestCore, eventually};

const RESTORE: &str = "/api/v1/system/restore";
const RESTORE_ALONE: &str = "/api/v1/system/recovery/restore";

/// An activated core whose store, and certificate, are in a directory of its own.
async fn activated_on(dir: &Path) -> TestCore {
    let mut core = TestCore::start_on(&dir.join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;
    let (status, _) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201);
    core
}

/// The configuration file of a core that activated with `password`, with a device named `name`.
async fn file_of_another_router(password: &str, name: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.save_password(password).await;
    core.post("/api/v1/setup/activate", json!({})).await;
    let device = core.report_lease("02:00:00:00:00:09", name).await;
    assert_eq!(device["spec"]["name"], name);
    let (status, file, _) = core.client.download(password).await;
    assert_eq!(status, 200);
    file
}

fn under_way(dir: &Path) -> bool {
    dir.join("snapshot").join("complete").exists()
}

fn names(devices: &Value) -> Vec<&str> {
    devices["items"].as_array().unwrap().iter().map(|d| d["spec"]["name"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn the_download_takes_the_admin_password_and_answers_the_file_named_for_the_day() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;

    let (status, refused, _) = core.client.download("not-the-password").await;
    assert_eq!(status, 401);
    assert_eq!(serde_json::from_slice::<Value>(&refused).unwrap()["code"], "wrong_password");

    let (status, file, disposition) = core.client.download(PASSWORD).await;

    assert_eq!(status, 200);
    // The mock HAL's clock stands at 2030-01-01 in UTC, the appliance's time zone here.
    assert_eq!(disposition.as_deref(), Some("attachment; filename=\"wrenway-configuration-2030-01-01.age\""));
    let snapshot = configuration::import(&file, PASSWORD).unwrap();
    assert_eq!(snapshot.certificate, std::fs::read_to_string(dir.path().join("certificate.pem")).unwrap());
    assert_eq!(snapshot.private_key, std::fs::read_to_string(dir.path().join("private-key.pem")).unwrap());
    assert!(!under_way(dir.path()), "a download changes nothing");
}

#[tokio::test]
async fn the_download_needs_a_session_and_the_admin_password_to_exist() {
    let dir = tempfile::tempdir().unwrap();
    let fresh = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    let (status, _, _) = fresh.client.download(PASSWORD).await;
    assert_eq!(status, 401, "no admin password yet: there is nothing to encrypt it with");

    let core = activated_on(tempfile::tempdir().unwrap().path()).await;
    let (status, refused, _) = core.anonymous().download(PASSWORD).await;
    assert_eq!(
        (status, serde_json::from_slice::<Value>(&refused).unwrap()["code"].clone()),
        (401, json!("not_signed_in"))
    );
}

#[tokio::test]
async fn a_restore_brings_back_the_store_history_and_certificate_once_the_core_starts_again_on_them() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let core = activated_on(dir.path()).await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    core.patch(&path, json!({ "spec": { "group": "home" } })).await;
    let (_, file, _) = core.client.download(PASSWORD).await;
    let (_, history) = core.get("/api/v1/revisions").await;
    // Changed since the download: a rename, and a new certificate.
    core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;
    let certificate = std::fs::read_to_string(dir.path().join("certificate.pem")).unwrap();
    std::fs::write(dir.path().join("certificate.pem"), "replaced").unwrap();

    let answer = core.client.restore(RESTORE, &file, PASSWORD, None).await;

    assert_eq!(answer, (202, Value::Null));
    assert!(under_way(dir.path()), "the restore is under way, across a power cut too");
    // The core starts again, as its unit starts it on exit code 4.
    let session = core.client.session.clone();
    drop(core);
    let mut core = TestCore::start_on(&db).await;
    core.client.session = session;
    assert!(!under_way(dir.path()));
    assert_eq!(std::fs::read_to_string(dir.path().join("certificate.pem")).unwrap(), certificate);
    assert_eq!(core.get("/api/v1/setup").await.0, 200, "the sessions came back with it");
    core.client.session = None;
    assert_eq!(core.client.sign_in(PASSWORD).await.0, 204);
    let (_, devices) = core.get("/api/v1/devices").await;
    assert_eq!(names(&devices), ["tablet"]);
    assert_eq!(devices["items"][0]["spec"]["group"], "home");
    assert_eq!(core.get("/api/v1/revisions").await.1, history, "History is the file's: a restore is no revision");
}

#[tokio::test]
async fn signed_in_a_restore_takes_the_admin_password_and_the_files_own_only_when_that_doesnt_open_it() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let other = "cedar-lantern-violet-harbor-208";
    let file = file_of_another_router(other, "laptop").await;

    let wrong = core.client.restore(RESTORE, &file, other, None).await;
    assert_eq!((wrong.0, wrong.1["code"].as_str()), (401, Some("wrong_password")), "the admin password comes first");
    let needed = core.client.restore(RESTORE, &file, PASSWORD, None).await;
    assert_eq!((needed.0, needed.1["code"].as_str()), (422, Some("file_password_needed")));
    let wrong_file = core.client.restore(RESTORE, &file, PASSWORD, Some("not-the-files")).await;
    assert_eq!((wrong_file.0, wrong_file.1["code"].as_str()), (401, Some("wrong_file_password")));
    assert!(!under_way(dir.path()));
    assert_eq!(core.anonymous().restore(RESTORE, &file, PASSWORD, Some(other)).await.0, 401, "it needs a session");

    let answer = core.client.restore(RESTORE, &file, PASSWORD, Some(other)).await;

    assert_eq!(answer, (202, Value::Null));
    drop(core);
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.session = None;
    assert_eq!(core.client.sign_in(other).await.0, 204, "the admin password is the file's now");
    assert_eq!(names(&core.get("/api/v1/devices").await.1), ["laptop"]);
}

#[tokio::test]
async fn before_the_admin_password_anyone_restores_with_the_files_password() {
    let dir = tempfile::tempdir().unwrap();
    let core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    let file = file_of_another_router(PASSWORD, "laptop").await;

    let wrong = core.client.restore(RESTORE, &file, "not-the-password", None).await;
    assert_eq!((wrong.0, wrong.1["code"].as_str()), (401, Some("wrong_password")));
    let not_one = core.client.restore(RESTORE, b"a photo of the cat", PASSWORD, None).await;
    assert_eq!((not_one.0, not_one.1["code"].as_str()), (422, Some("not_a_configuration")));
    let missing = core.client.restore(RESTORE, &file, "", None).await;
    assert_eq!(missing.0, 401, "an empty password opens nothing");

    let answer = core.client.restore(RESTORE, &file, PASSWORD, None).await;

    assert_eq!(answer, (202, Value::Null));
    drop(core);
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    assert_eq!(core.client.sign_in(PASSWORD).await.0, 204);
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["activated"], true);
}

#[tokio::test]
async fn a_file_made_by_a_newer_wrenway_is_refused() {
    let core = TestCore::start_on(&tempfile::tempdir().unwrap().path().join("store.sqlite")).await;
    let file = file_of_another_router(PASSWORD, "laptop").await;
    let mut snapshot: Snapshot = configuration::import(&file, PASSWORD).unwrap();
    snapshot.store[60..64].copy_from_slice(&(wrenway_core::store::SCHEMA_VERSION as u32 + 1).to_be_bytes());

    let (status, refused) =
        core.client.restore(RESTORE, &configuration::export(&snapshot, PASSWORD), PASSWORD, None).await;

    assert_eq!((status, refused["code"].as_str()), (422, Some("too_new")));
    assert_eq!(refused["message"], "This file was made by a newer version of Wrenway: update this router first.");
}

#[tokio::test]
async fn the_recovery_restores_before_sign_in_with_the_files_password_only_on_the_device_alone() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let other = "cedar-lantern-violet-harbor-208";
    let file = file_of_another_router(other, "laptop").await;
    core.report_lease_at("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let tablet = core.anonymous().from("127.0.2.1".parse().unwrap());
    core.mock.set_since_boot(SignedDuration::from_secs(30));
    let reads = || core.mock.calls().iter().filter(|c| **c == Call::Now).count();
    let before = reads();
    let heard = vec![HeardAddress { hardware_address: "02:00:00:00:00:01".into(), port: 2 }];
    core.mock.report(Observation::heard(Heard { addresses: heard }));
    eventually("the core to read the HAL's clock for it", || reads() > before).await;

    let (status, refused) = tablet.restore(RESTORE_ALONE, &file, other, None).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_alone")), "not before a minute of listening");
    core.mock.set_since_boot(SignedDuration::from_secs(90));
    assert_eq!(core.anonymous().restore(RESTORE_ALONE, &file, other, None).await.0, 422, "from no device it can tell");
    let wrong = tablet.restore(RESTORE_ALONE, &file, PASSWORD, None).await;
    assert_eq!(
        (wrong.0, wrong.1["code"].as_str()),
        (401, Some("wrong_password")),
        "the router's password isn't the file's"
    );
    assert!(!under_way(dir.path()));

    let answer = tablet.restore(RESTORE_ALONE, &file, other, None).await;

    assert_eq!(answer, (202, Value::Null));
    assert!(under_way(dir.path()));
}
