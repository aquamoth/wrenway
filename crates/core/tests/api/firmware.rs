//! Upgrades from a USB stick and going back: `GET /system/firmware` says what the HAL tells of the
//! box's slots and the files on its sticks, `POST /system/firmware/upgrade` is a job that follows the
//! percent the HAL has written, and `POST /system/firmware/back` answers once the HAL has started
//! going back. Only the root account may do either, and neither is a revision.

use serde_json::{Value, json};
use wrenway_hal::{
    FileRefusal, Firmware, OtherSlot, OtherState, UpgradeFile,
    mock::{Call, MockHal},
};

use crate::{install::job_until, support::TestCore};

/// A box with two slots, running 1.1.0, kept, 1.0.0 before it, and a stick with two files: 1.2.0,
/// which it takes, and one for another router.
fn kept() -> Firmware {
    Firmware {
        upgradeable: true,
        version: "1.1.0".into(),
        takes: "rpi5".into(),
        trial: false,
        other: Some(OtherSlot { version: "1.0.0".into(), state: OtherState::Previous }),
        files: vec![
            UpgradeFile {
                id: "1".into(),
                name: "wrenway-1.2.0-rpi5.img.zst".into(),
                version: "1.2.0".into(),
                refused: None,
            },
            UpgradeFile {
                id: "2".into(),
                name: "wrenway-1.2.0-x86-64.img.zst".into(),
                version: "1.2.0".into(),
                refused: Some(FileRefusal::AnotherPlatform),
            },
        ],
        withheld: vec![],
    }
}

async fn activated_with(firmware: Firmware) -> TestCore {
    let core = TestCore::activated().await;
    core.mock.set_firmware(firmware);
    core
}

fn asked(mock: &MockHal) -> Vec<Call> {
    mock.calls().into_iter().filter(|c| matches!(c, Call::Upgrade { .. } | Call::GoBack)).collect()
}

#[tokio::test]
async fn the_firmware_is_what_the_hal_tells_with_no_upgrade_running() {
    let core = activated_with(kept()).await;

    let (status, firmware) = core.get("/api/v1/system/firmware").await;

    assert_eq!(status, 200);
    assert_eq!(
        firmware,
        json!({ "spec": { "ring": "stable", "automatic": true }, "status": {
            "upgradeable": true,
            "version": "1.1.0",
            "trial": false,
            "other": { "version": "1.0.0", "state": "previous" },
            // This core was told of no releases (`updates.rs` has those).
            "releases": null,
            "files": [
                { "id": "1", "name": "wrenway-1.2.0-rpi5.img.zst", "version": "1.2.0", "refused": null },
                { "id": "2", "name": "wrenway-1.2.0-x86-64.img.zst", "version": "1.2.0", "refused": "another_platform" },
            ],
            "withheld": [],
            "upgrade": null,
        } })
    );
}

#[tokio::test]
async fn the_system_names_the_version_the_hal_tells_and_the_cores_own_while_it_tells_none() {
    let core = TestCore::start().await;
    let (_, before) = core.get("/api/v1/system").await;

    core.mock.set_firmware(kept());
    let (_, after) = core.get("/api/v1/system").await;

    assert_eq!(before["status"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(after["status"]["version"], "1.1.0");
}

#[tokio::test]
async fn an_upgrade_is_a_job_that_counts_the_percent_written_and_is_done_once_the_box_restarts_into_it() {
    let core = activated_with(kept()).await;
    let (_, revisions) = core.get("/api/v1/revisions").await;

    let (status, job) = core.post("/api/v1/system/firmware/upgrade", json!({ "file": "1" })).await;

    assert_eq!(status, 202, "{job}");
    assert_eq!(job["status"]["kind"], "upgrade");
    assert_eq!(job["status"]["version"], "1.2.0");
    assert_eq!(job["status"]["state"], "running");
    assert_eq!(asked(&core.mock), vec![Call::Upgrade { file: "1".into() }]);
    let writing = job_until(&core, &job, |job| job["status"]["progress"]["done"] == 40).await;
    assert_eq!(writing["status"]["progress"], json!({ "done": 40, "total": 100 }));
    let (_, firmware) = core.get("/api/v1/system/firmware").await;
    assert_eq!(firmware["status"]["upgrade"]["id"], job["id"], "the upgrade running");
    let (status, again) = core.post("/api/v1/system/firmware/upgrade", json!({ "file": "1" })).await;
    assert_eq!((status, again["code"].as_str()), (409, Some("upgrading")));
    let (status, back) = core.post("/api/v1/system/firmware/back", json!({})).await;
    assert_eq!((status, back["code"].as_str()), (409, Some("upgrading")));

    core.mock.finish_upgrade();

    let done = job_until(&core, &job, |job| job["status"]["state"] != "running").await;
    assert_eq!(done["status"]["state"], "done");
    assert_eq!(done["status"]["progress"], json!({ "done": 100, "total": 100 }));
    let (_, firmware) = core.get("/api/v1/system/firmware").await;
    assert_eq!(firmware["status"]["upgrade"], Value::Null);
    assert_eq!(core.get("/api/v1/revisions").await.1, revisions, "no revision");
}

#[tokio::test]
async fn a_cancelled_upgrade_ends_cancelled_and_another_may_start_but_nothing_is_cancelled_while_none_writes() {
    let core = activated_with(kept()).await;
    let (status, none) = core.delete("/api/v1/system/firmware/upgrade").await;
    assert_eq!((status, none["code"].as_str()), (409, Some("not_writing")));

    let (_, job) = core.post("/api/v1/system/firmware/upgrade", json!({ "file": "1" })).await;
    job_until(&core, &job, |job| job["status"]["progress"]["done"] == 40).await;
    let (status, _) = core.delete("/api/v1/system/firmware/upgrade").await;

    assert_eq!(status, 202);
    assert!(core.mock.calls().contains(&Call::CancelUpgrade));
    let cancelled = job_until(&core, &job, |job| job["status"]["state"] != "running").await;
    assert_eq!(cancelled["status"]["state"], "cancelled");
    assert_eq!(cancelled["status"]["error"], Value::Null, "no failure");
    let (status, again) = core.post("/api/v1/system/firmware/upgrade", json!({ "file": "1" })).await;
    assert_eq!(status, 202, "the cancelled one runs no more");
    core.mock.finish_upgrade();
    job_until(&core, &again, |job| job["status"]["state"] == "done").await;
    let (status, late) = core.delete("/api/v1/system/firmware/upgrade").await;
    assert_eq!((status, late["code"].as_str()), (409, Some("not_writing")), "written whole, it is too late");
}

#[tokio::test]
async fn an_upgrade_that_fails_fails_its_job_and_another_may_start() {
    let core = activated_with(kept()).await;
    core.mock.set_failing(true);

    let (_, job) = core.post("/api/v1/system/firmware/upgrade", json!({ "file": "1" })).await;
    let failed = job_until(&core, &job, |job| job["status"]["state"] != "running").await;
    core.mock.set_failing(false);
    let (status, _) = core.post("/api/v1/system/firmware/upgrade", json!({ "file": "1" })).await;

    assert_eq!(failed["status"]["state"], "failed");
    assert!(failed["status"]["error"].as_str().is_some_and(|e| e.starts_with("The upgrade failed")), "{failed}");
    assert_eq!(status, 202, "the failed one runs no more");
}

#[tokio::test]
async fn an_upgrade_is_refused_before_the_hal_is_asked_for_a_file_it_doesnt_take_or_while_on_trial() {
    let core = activated_with(kept()).await;
    let upgrade = |file: &'static str| core.post("/api/v1/system/firmware/upgrade", json!({ "file": file }));

    let another_router = upgrade("2").await;
    let no_such_file = upgrade("9").await;
    core.mock.set_firmware(Firmware { trial: true, ..kept() });
    let on_trial = upgrade("1").await;
    core.mock.set_firmware(Firmware { upgradeable: false, ..kept() });
    let not_upgradeable = upgrade("1").await;

    let code = |(status, refused): (u16, Value)| (status, refused["code"].as_str().unwrap_or_default().to_owned());
    assert_eq!(code(another_router.clone()), (422, "file_refused".into()));
    assert_eq!(another_router.1["message"], "wrenway-1.2.0-x86-64.img.zst is for another router.");
    assert_eq!(code(no_such_file), (422, "no_such_file".into()));
    assert_eq!(code(on_trial), (409, "on_trial".into()));
    assert_eq!(code(not_upgradeable), (409, "not_upgradeable".into()));
    assert_eq!(asked(&core.mock), vec![], "the HAL was asked nothing");
}

#[tokio::test]
async fn upgrading_and_going_back_need_the_root_account_signed_in() {
    let core = activated_with(kept()).await;

    let upgrade = core.anonymous().post("/api/v1/system/firmware/upgrade", json!({ "file": "1" })).await;
    let back = core.anonymous().post("/api/v1/system/firmware/back", json!({})).await;

    assert_eq!(upgrade.0, 401, "{upgrade:?}");
    assert_eq!(back.0, 401, "{back:?}");
    assert_eq!(asked(&core.mock), vec![]);
}

#[tokio::test]
async fn going_back_from_a_kept_version_asks_the_hal_and_is_no_revision() {
    let core = activated_with(kept()).await;
    let (_, revisions) = core.get("/api/v1/revisions").await;

    let (status, _) = core.post("/api/v1/system/firmware/back", json!({})).await;

    assert_eq!(status, 202);
    assert_eq!(asked(&core.mock), vec![Call::GoBack]);
    assert_eq!(core.get("/api/v1/revisions").await.1, revisions, "no revision");
}

#[tokio::test]
async fn going_back_on_trial_is_asked_too_and_refused_with_no_previous_version() {
    let core = activated_with(Firmware { trial: true, ..kept() }).await;
    let on_trial = core.post("/api/v1/system/firmware/back", json!({})).await;
    let failed = OtherSlot { version: "1.2.0".into(), state: OtherState::Failed };
    core.mock.set_firmware(Firmware { other: Some(failed), ..kept() });
    let fell_back = core.post("/api/v1/system/firmware/back", json!({})).await;
    core.mock.set_firmware(Firmware { other: None, ..kept() });
    let empty = core.post("/api/v1/system/firmware/back", json!({})).await;

    assert_eq!(on_trial.0, 202);
    assert_eq!((fell_back.0, fell_back.1["code"].as_str()), (409, Some("no_previous")));
    assert_eq!((empty.0, empty.1["code"].as_str()), (409, Some("no_previous")));
    assert_eq!(asked(&core.mock), vec![Call::GoBack], "only the one on trial reached the HAL");
}
