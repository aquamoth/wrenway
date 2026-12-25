//! The configuration file: downloading it with the admin password, and restoring one, before the
//! admin password is saved, signed in, and from the recovery. On a router with History a restore is a
//! revision, pending in the confirm window as a rollback is. On one without, it writes its snapshot
//! next to the store, and a core started again on that store has it in place, kept at once: it never
//! reverts.

use std::path::Path;

use jiff::SignedDuration;
use serde_json::{Value, json};
use wrenway_core::configuration;
use wrenway_hal::{Heard, HeardAddress, Observation, mock::Call};

use crate::support::{PASSWORD, TestCore, eventually};

const RESTORE: &str = "/api/v1/system/restore";
const RESTORE_ALONE: &str = "/api/v1/system/recovery/restore";

/// Another box than the test cores': its HAL names it so.
const ANOTHER_BOX: &str = "fedcba9876543210fedcba9876543210";

/// An activated core whose store, and certificate, are in a directory of its own.
async fn activated_on(dir: &Path) -> TestCore {
    let mut core = TestCore::start_on(&dir.join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;
    let (status, _) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201);
    core
}

/// The configuration file of another router on the same box (a box can be set up afresh), activated
/// with `password`, with a device named `name`.
async fn file_of_another_router(password: &str, name: &str) -> Vec<u8> {
    file_made_on(wrenway_hal::mock::MOCK_BOX, password, name).await
}

/// The configuration file of a router on the box `box_id`, as [`file_of_another_router`].
async fn file_made_on(box_id: &str, password: &str, name: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on_box(&dir.path().join("store.sqlite"), box_id).await;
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

/// The names of the files in the tar inside the configuration file `file`, opened with age alone, as
/// `age -d FILE | tar t` lists them.
fn names_in(file: &[u8]) -> Vec<String> {
    let mut identity = age::scrypt::Identity::new(age::secrecy::SecretString::from(PASSWORD.to_owned()));
    // Under load, age's automatic calibration can pick a lower max work factor than the fixed one
    // the core encrypts with (18), rejecting its own file with ExcessiveWork.
    identity.set_max_work_factor(18);
    let tar = age::decrypt(&identity, file).unwrap();
    let mut archive = tar::Archive::new(tar.as_slice());
    archive.entries().unwrap().map(|entry| entry.unwrap().path().unwrap().to_string_lossy().into_owned()).collect()
}

fn names(devices: &Value) -> Vec<&str> {
    devices["items"].as_array().unwrap().iter().map(|d| d["spec"]["name"].as_str().unwrap()).collect()
}

/// The core started again on the same store, as its unit starts it on exit code 4, signed in with
/// `password`.
async fn started_again(core: TestCore, dir: &Path, password: &str) -> TestCore {
    drop(core);
    let mut core = TestCore::start_on(&dir.join("store.sqlite")).await;
    assert_eq!(core.client.sign_in(password).await.0, 204);
    core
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
    let imported = configuration::import(&file, PASSWORD).unwrap();
    assert_eq!(names_in(&file), ["manifest.json", "store.sqlite"], "no certificate and no key: they are the box's");
    let from = imported.from.unwrap();
    assert_eq!(
        (from.id.as_str(), from.model.as_str(), from.ports),
        (wrenway_hal::mock::MOCK_BOX, wrenway_hal::mock::MOCK_MODEL, vec![1, 2, 3, 4])
    );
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
    let code = serde_json::from_slice::<Value>(&refused).unwrap()["code"].clone();
    assert_eq!((status, code), (401, json!("not_signed_in")));
}

#[tokio::test]
async fn on_a_router_with_history_a_restore_is_a_revision_pending_until_it_is_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    core.patch(&path, json!({ "spec": { "name": "tablet", "group": "home" } })).await;
    let (_, file, _) = core.client.download(PASSWORD).await;
    // Changed since the download.
    core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;
    let (_, history) = core.get("/api/v1/revisions").await;
    let certificate = std::fs::read_to_string(dir.path().join("certificate.pem")).unwrap();

    let (status, window) = core.client.restore(RESTORE, &file, PASSWORD, None).await;

    assert_eq!(status, 201);
    let revisions = window["status"]["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 1);
    assert_eq!(revisions[0]["status"]["summary"], "Restored a configuration");
    assert_eq!(window["status"]["reverts_to"], history["items"][0]["id"]);
    assert!(!under_way(dir.path()), "no snapshot: the core goes on");
    assert!(!core.starts_again().await, "the core doesn't start again for it");
    let (_, devices) = core.get("/api/v1/devices").await;
    assert_eq!(names(&devices), ["tablet"]);
    assert_eq!(devices["items"][0]["spec"]["group"], "home");
    let (_, now) = core.get("/api/v1/revisions").await;
    assert_eq!(now["items"][0]["status"]["summary"], "Restored a configuration");
    // History is kept; the router is set up as at revision 2 again, as the file was saved then (#127).
    let mut kept = history["items"].clone();
    kept[0]["status"]["same_as_now"] = json!(false);
    kept[1]["status"]["same_as_now"] = json!(true);
    assert_eq!(now["items"].as_array().unwrap()[1..], kept.as_array().unwrap()[..], "History is kept");
    assert_eq!(std::fs::read_to_string(dir.path().join("certificate.pem")).unwrap(), certificate);
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 200, "signed in still: the session is kept");

    let confirmed = core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await;

    assert_eq!(confirmed.0, 204);
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
    let before_restore = history["items"][0]["id"].as_str().unwrap();
    let rolled_back = core.post(&format!("/api/v1/revisions/{before_restore}/rollback"), json!({})).await;
    assert_eq!(rolled_back.0, 201, "a restore rolls back as any revision");
    assert_eq!(names(&core.get("/api/v1/devices").await.1), ["Kitchen tablet"]);
}

#[tokio::test]
async fn on_a_router_with_history_a_restore_nobody_confirms_in_time_reverts_as_any_change() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    core.patch(&path, json!({ "spec": { "name": "tablet" } })).await;
    let (_, file, _) = core.client.download(PASSWORD).await;
    core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;
    let (status, window) = core.client.restore(RESTORE, &file, PASSWORD, None).await;
    assert_eq!(status, 201);
    assert_eq!(names(&core.get("/api/v1/devices").await.1), ["tablet"]);

    core.mock.jump_to(window["status"]["deadline"].as_str().unwrap().parse().unwrap());

    core.get_until("/api/v1/devices", |devices| names(devices) == ["Kitchen tablet"]).await;
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
}

#[tokio::test]
async fn a_file_saved_before_activate_is_restored_activated() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let other = tempfile::tempdir().unwrap();
    let mut first_boot = TestCore::start_on(&other.path().join("store.sqlite")).await;
    first_boot.client.save_password(PASSWORD).await;
    let (status, file, _) = first_boot.client.download(PASSWORD).await;
    assert_eq!(status, 200);

    let (status, refused) = core.client.restore(RESTORE, &file, PASSWORD, None).await;

    assert_eq!(status, 201, "{refused}");
    let (_, setup) = core.get("/api/v1/setup").await;
    assert_eq!(setup["status"]["activated"], true, "every revision holds the router activated");
}

#[tokio::test]
async fn before_activate_a_restore_brings_back_the_whole_store_and_history_keeping_its_certificate_kept_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;
    let other = tempfile::tempdir().unwrap();
    let other_core = activated_on(other.path()).await;
    other_core.report_lease("02:00:00:00:00:09", "laptop").await;
    let (_, file, _) = other_core.client.download(PASSWORD).await;
    let (_, history) = other_core.get("/api/v1/revisions").await;
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    let (certificate, key) = (read("certificate.pem"), read("private-key.pem"));

    let answer = core.client.restore(RESTORE, &file, PASSWORD, None).await;

    assert_eq!(answer, (202, Value::Null));
    assert!(under_way(dir.path()), "the restore is under way, across a power cut too");
    assert!(core.starts_again().await);
    let core = started_again(core, dir.path(), PASSWORD).await;
    assert!(!under_way(dir.path()));
    assert_eq!((read("certificate.pem"), read("private-key.pem")), (certificate, key), "the box's own, byte for byte");
    assert_eq!(names(&core.get("/api/v1/devices").await.1), ["laptop"]);
    let (_, now) = core.get("/api/v1/revisions").await;
    assert_eq!(now["items"], history["items"], "the file's History, and no pending entry in it");
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404, "no confirm window: it is kept at once");
    let mut left: Vec<String> =
        std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into()).collect();
    left.sort();
    assert_eq!(
        left,
        [
            "certificate.pem",
            "private-key.pem",
            "store.sqlite",
            "store.sqlite-shm",
            "store.sqlite-wal",
            "traffic.sqlite",
            "traffic.sqlite-shm",
            "traffic.sqlite-wal"
        ],
        "nothing of what it had is kept: the restored store, and the box's own usage"
    );
}

#[tokio::test]
async fn a_whole_store_restore_never_reverts_past_90_seconds_nor_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;
    core.report_lease("02:00:00:00:00:01", "tablet").await;
    let file = file_of_another_router(PASSWORD, "laptop").await;
    assert_eq!(core.client.restore(RESTORE, &file, PASSWORD, None).await.0, 202);
    let core = started_again(core, dir.path(), PASSWORD).await;

    core.mock.jump_to("2030-01-01T00:05:00Z".parse().unwrap());

    assert!(!core.starts_again().await, "nothing to revert");
    assert_eq!(names(&core.get("/api/v1/devices").await.1), ["laptop"]);
    // A power cut, say.
    let core = started_again(core, dir.path(), PASSWORD).await;
    assert_eq!(names(&core.get("/api/v1/devices").await.1), ["laptop"], "and it stays restored");
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
    assert_eq!(core.get("/api/v1/changesets/reverted").await.0, 404, "no revert notice");
}

#[tokio::test]
async fn signed_in_a_restore_takes_the_admin_password_and_the_files_own_only_when_that_doesnt_open_it() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let other = "cedar-lantern-violet-harbor-208";
    let file = file_of_another_router(other, "laptop").await;

    let wrong = core.client.restore(RESTORE, &file, other, None).await;
    assert_eq!(
        (wrong.0, wrong.1["code"].as_str(), wrong.1["message"].as_str()),
        (401, Some("wrong_password"), Some("Incorrect admin password.")),
        "the admin password comes first"
    );
    let needed = core.client.restore(RESTORE, &file, PASSWORD, None).await;
    assert_eq!((needed.0, needed.1["code"].as_str()), (422, Some("file_password_needed")));
    let wrong_file = core.client.restore(RESTORE, &file, PASSWORD, Some("not-the-files")).await;
    assert_eq!(
        (wrong_file.0, wrong_file.1["code"].as_str(), wrong_file.1["message"].as_str()),
        (401, Some("wrong_file_password"), Some("Incorrect file password."))
    );
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404, "nothing changed");
    assert_eq!(core.anonymous().restore(RESTORE, &file, PASSWORD, Some(other)).await.0, 401, "it needs a session");

    let answer = core.client.restore(RESTORE, &file, PASSWORD, Some(other)).await;

    assert_eq!(answer.0, 201);
    assert_eq!(core.anonymous().sign_in(other).await.0, 204, "the admin password is the file's now");
    assert_eq!(core.anonymous().sign_in(PASSWORD).await.0, 401);
}
#[tokio::test]
async fn a_file_from_another_box_is_refused_until_the_owner_says_to_go_on() {
    let dir = tempfile::tempdir().unwrap();
    let core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    let same = file_of_another_router(PASSWORD, "laptop").await;
    let other = file_made_on(ANOTHER_BOX, PASSWORD, "laptop").await;

    let (status, refused) = core.client.restore(RESTORE, &other, PASSWORD, None).await;

    assert_eq!((status, refused["code"].as_str()), (409, Some("another_box")));
    assert_eq!(
        refused["message"],
        "This configuration comes from another box (Example Box, 4 ports): ports and devices may not match.",
        "the box the file says"
    );
    assert!(!under_way(dir.path()), "nothing changed");
    assert_eq!(core.client.restore(RESTORE, &same, PASSWORD, None).await.0, 202, "a file from this box goes on");
    let answer = core.client.restore_from_another_box(RESTORE, &other, PASSWORD, None, true).await;
    assert_eq!(answer, (202, Value::Null));
}

#[tokio::test]
async fn what_takes_the_admin_password_again_is_slowed_as_signing_in_is_and_counts_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let reset =
        async |password: &str| core.client.post("/api/v1/system/factory-reset", json!({ "password": password })).await;

    assert_eq!(core.client.download("not-the-password").await.0, 401);
    assert_eq!(reset("not-the-password").await.0, 401);
    assert_eq!(core.client.restore(RESTORE, b"", "not-the-password", None).await.0, 401);
    assert_eq!(core.anonymous().sign_in("not-the-password").await.0, 401);
    // One without a password counts too, and answers at once, so the second the next ones wait isn't up.
    assert_eq!(core.client.post("/api/v1/system/factory-reset", json!({})).await.0, 422);

    // Not even the right one is looked at, on any of them.
    let mut browser = core.anonymous();
    let (download, reset, restore, sign_in) = tokio::join!(
        core.client.download(PASSWORD),
        reset(PASSWORD),
        core.client.restore(RESTORE, b"", PASSWORD, None),
        browser.sign_in(PASSWORD),
    );
    assert_eq!((download.0, restore.0, sign_in.0), (429, 429, 429));
    assert_eq!((reset.0, reset.1["code"].as_str()), (429, Some("too_many_passwords")));

    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(core.client.download(PASSWORD).await.0, 200);
    assert_eq!(core.client.download("not-the-password").await.0, 401, "counted afresh");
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
    let empty = core.client.restore(RESTORE, &file, "", None).await;
    assert_eq!(empty.0, 401, "an empty password opens nothing");

    let answer = core.client.restore(RESTORE, &file, PASSWORD, None).await;

    assert_eq!(answer, (202, Value::Null));
    let core = started_again(core, dir.path(), PASSWORD).await;
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["activated"], true);
    assert_eq!(names(&core.get("/api/v1/devices").await.1), ["laptop"]);
}

#[tokio::test]
async fn before_activate_a_file_whose_store_doesnt_open_is_refused_and_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    // A whole, encrypted file whose store is only the start of an SQLite database: the file opens,
    // but the core couldn't start on what it holds.
    let file = configuration::export(b"SQLite format 3\0", None, PASSWORD);

    let (status, refused) = core.client.restore(RESTORE, &file, PASSWORD, None).await;

    assert_eq!((status, refused["code"].as_str()), (422, Some("not_a_configuration")));
    assert!(!under_way(dir.path()), "nothing is put in place");
}

#[tokio::test]
async fn a_file_made_by_a_newer_wrenway_is_refused() {
    let core = TestCore::start_on(&tempfile::tempdir().unwrap().path().join("store.sqlite")).await;
    let file = file_of_another_router(PASSWORD, "laptop").await;
    let mut imported = configuration::import(&file, PASSWORD).unwrap();
    imported.store[60..64].copy_from_slice(&(wrenway_core::store::SCHEMA_VERSION as u32 + 1).to_be_bytes());
    let newer = configuration::export(&imported.store, imported.from.as_ref(), PASSWORD);

    let (status, refused) = core.client.restore(RESTORE, &newer, PASSWORD, None).await;

    assert_eq!((status, refused["code"].as_str()), (422, Some("too_new")));
    assert_eq!(refused["message"], "This file was made by a newer version of Wrenway: update this router first.");
}

#[tokio::test]
async fn the_recovery_refuses_a_device_not_alone_before_it_reads_the_upload() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    // A form a restore couldn't read: it has no password. Refused for who sends it, it is never read.
    let file = reqwest::multipart::Part::bytes(vec![0; 1024]).file_name("wrenway-configuration.age");
    let form = reqwest::multipart::Form::new().part("file", file);

    let answer = core.anonymous().write(reqwest::Method::POST, RESTORE_ALONE).multipart(form).send().await.unwrap();

    assert_eq!(answer.status(), 422);
    let refused: Value = answer.json().await.unwrap();
    assert_eq!(refused["code"], "not_alone");
}

#[tokio::test]
async fn the_recovery_restores_before_sign_in_with_the_files_password_only_on_the_device_alone() {
    let dir = tempfile::tempdir().unwrap();
    let core = activated_on(dir.path()).await;
    let other = "cedar-lantern-violet-harbor-208";
    let file = file_of_another_router(other, "laptop").await;
    core.report_lease_at("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let mut tablet = core.anonymous().from("127.0.2.1".parse().unwrap());
    core.mock.set_since_boot(SignedDuration::from_secs(30));
    let reads = || core.mock.calls().iter().filter(|c| **c == Call::Now).count();
    let before = reads();
    let heard = vec![HeardAddress::on_port("02:00:00:00:00:01", 2)];
    core.mock.report(Observation::heard(Heard { addresses: heard, ..Heard::default() }));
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
    assert_eq!(wrong.1["message"], "Incorrect file password.");
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404, "nothing changed");

    let (status, window) = tablet.restore(RESTORE_ALONE, &file, other, None).await;

    assert_eq!(status, 201, "the router has History: a revision");
    assert_eq!(window["status"]["revisions"][0]["status"]["summary"], "Restored a configuration");
    assert!(!under_way(dir.path()));
    assert_eq!(tablet.sign_in(other).await.0, 204, "the device signs in with the file's password");
    let (_, ready) = tablet.get("/api/v1/changesets/pending?for_probe=true").await;
    let revision = &ready["status"]["revisions"].as_array().unwrap().last().unwrap()["id"];
    let confirmed =
        tablet.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"], "revision": revision })).await;
    assert_eq!(confirmed.0, 204);
}
