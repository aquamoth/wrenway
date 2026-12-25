//! Newer firmware for adopted switches and access points (#416): told on their sheets, installed when
//! an owner says so, and at night by itself. The devices are fakes on the computer's loopback, their
//! makers' sites a folder (`wrenway-fakes`).

use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use wrenway_fakes::{makers::Makers, openwrt::Fault, releases::Published, zyxel_nwa};
use wrenway_hal::{Firmware, Observation, Presence, mock::Call};

use crate::{
    openwrt::{a_chain, adopt, an_adopted_openwrt, until},
    support::TestCore,
};

/// Long before the night below.
const LONG_AGO: &str = "2030-01-01T10:00:00Z";
const NIGHT: &str = "2030-01-08T03:30:00Z";

fn at(time: &str) -> SystemTime {
    time.parse::<jiff::Timestamp>().unwrap().into()
}

/// The makers' sites, and where the core fetches to.
struct Sites {
    makers: Makers,
    folder: tempfile::TempDir,
}

fn sites(core: &TestCore) -> Sites {
    let folder = tempfile::tempdir().unwrap();
    let makers = Makers::in_folder(&folder.path().join("makers")).unwrap();
    core.upgrades_devices(&makers, &folder.path().join("cache"));
    Sites { makers, folder }
}

impl Sites {
    fn cached(&self) -> usize {
        std::fs::read_dir(self.folder.path().join("cache")).map_or(0, |files| files.count())
    }
}

/// What the item at `path` shows of its firmware once it was looked up, as its sheet has it done.
async fn looked_up(core: &TestCore, path: &str) -> (Value, Value) {
    let (status, item) = core.post(&format!("{path}/firmware/check"), json!({})).await;
    assert_eq!(status, 200, "{item}");
    let adoption = &item["status"]["adoption"];
    (adoption["firmware"].clone(), adoption["upgrade"].clone())
}

/// Upgrades the item at `path` to `version`, and gives its job once it ended.
async fn upgrade(core: &TestCore, path: &str, version: &str) -> Value {
    let (status, job) = core.post(&format!("{path}/upgrade"), json!({ "version": version })).await;
    assert_eq!(status, 202, "{job}");
    let steps: Vec<_> = job["status"]["steps"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
    assert_eq!(steps, ["fetch", "install", "restart", "check"]);
    until(core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running").await
}

#[tokio::test]
async fn an_adopted_openwrt_is_told_of_a_newer_release_and_upgraded_with_its_settings_and_password_kept() {
    let (core, switch, path) = an_adopted_openwrt().await;
    let sites = sites(&core);
    let (firmware, upgrade_told) = looked_up(&core, &path).await;
    assert_eq!(firmware, "25.12.6");
    assert_eq!(upgrade_told, json!({ "newer": null, "unreachable": true }), "nothing is published yet");

    sites.makers.openwrt("25.12.7", at(LONG_AGO), &[]).unwrap();
    let (_, told) = looked_up(&core, &path).await;
    assert_eq!(told, json!({ "newer": { "version": "25.12.7", "installs": true } }));

    let (status, refused) = core.post(&format!("{path}/upgrade"), json!({ "version": "26.06.0" })).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("no_such_version")), "{refused}");

    let password = switch.password();
    let network = switch.running("network", "lan", "device");
    let job = upgrade(&core, &path, "25.12.7").await;
    assert_eq!((&job["status"]["state"], &job["status"]["version"]), (&json!("done"), &json!("25.12.7")), "{job}");
    assert_eq!(switch.version(), "25.12.7");
    assert_eq!((switch.password(), switch.running("network", "lan", "device")), (password, network));
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    let adoption = &item["status"]["adoption"];
    assert_eq!((&adoption["state"], &adoption["firmware"]), (&json!("adopted"), &json!("25.12.7")));
    assert_eq!(adoption["upgrade"], json!({ "newer": null, "job": job["id"] }));
    assert_eq!(sites.cached(), 0, "its file is deleted again");
}

#[tokio::test]
async fn an_upgrade_that_fails_is_shown_and_the_device_keeps_the_routers_password() {
    let (core, switch, path) = an_adopted_openwrt().await;
    let sites = sites(&core);
    sites.makers.openwrt("25.12.7", at(LONG_AGO), &[]).unwrap();
    looked_up(&core, &path).await;
    let kept = core.get(&format!("{path}/admin-password")).await;

    for (fault, why) in [
        (Fault::RefusesImage, "refuses the image"),
        (Fault::KeepsOldFirmware, "it is back on 25.12.6"),
        (Fault::BrokenByUpgrade, "it didn't come back"),
    ] {
        switch.fail_at(fault);
        let job = upgrade(&core, &path, "25.12.7").await;
        switch.heal(fault);
        assert_eq!(job["status"]["state"], "failed", "{fault:?}: {job}");
        let error = job["status"]["error"].as_str().unwrap();
        assert!(error.starts_with("The upgrade to 25.12.7 failed: ") && error.contains(why), "{fault:?}: {error}");
        let (_, item) = core.get(&path).await;
        let adoption = &item["status"]["adoption"];
        assert_eq!((&adoption["state"], &adoption["upgrade"]["failure"]), (&json!("adopted"), &json!(error)));
        assert_eq!(core.get(&format!("{path}/admin-password")).await, kept, "{fault:?}");
    }
    assert_eq!(sites.cached(), 0);
}

#[tokio::test]
async fn a_file_that_cant_be_fetched_leaves_the_device_alone() {
    let (core, switch, path) = an_adopted_openwrt().await;
    let sites = sites(&core);
    sites.makers.openwrt("25.12.7", at(LONG_AGO), &[]).unwrap();
    looked_up(&core, &path).await;
    sites.makers.is_unreachable("sysupgrade.openwrt.org").unwrap();
    let job = upgrade(&core, &path, "25.12.7").await;
    assert_eq!(job["status"]["state"], "failed", "{job}");
    assert!(!switch.log().iter().any(|l| l.starts_with("sysupgrade")), "{:?}", switch.log());
}

#[tokio::test]
async fn while_one_is_upgraded_no_other_is_nor_the_router_itself() {
    let (core, switch, path) = an_adopted_openwrt().await;
    let sites = sites(&core);
    sites.makers.openwrt("25.12.7", at(LONG_AGO), &[]).unwrap();
    looked_up(&core, &path).await;
    switch.restarts_in(Duration::from_secs(1));
    let (status, job) = core.post(&format!("{path}/upgrade"), json!({ "version": "25.12.7" })).await;
    assert_eq!(status, 202, "{job}");
    let (status, refused) = core.post(&format!("{path}/upgrade"), json!({ "version": "25.12.7" })).await;
    assert_eq!((status, refused["code"].as_str()), (409, Some("upgrading")), "{refused}");
    let (status, refused) = core.post("/api/v1/system/firmware/upgrade", json!({ "file": "stick" })).await;
    assert_eq!((status, refused["code"].as_str()), (409, Some("upgrading")), "{refused}");
    // Its sheet may ask for its check meanwhile: nothing signs in to it, and it stays adopted.
    let (status, item) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &item["status"]["adoption"]["state"]), (200, &json!("adopted")), "{item}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
}

#[tokio::test]
async fn an_adopted_nwa_is_upgraded_to_zyxels_newest() {
    const NWA: &str = "02:00:00:00:00:61";
    let mut core = TestCore::signed_in().await;
    let unit = core.zyxel_nwa("127.0.5.61", NWA, 2, "label-password").await;
    let sites = sites(&core);
    let list = until(&core, "/api/v1/infrastructure", |l| {
        l["items"].as_array().unwrap().iter().any(|i| i["status"]["adoption"]["state"] == "offered")
    })
    .await;
    let items = list["items"].as_array().unwrap();
    let item = items.iter().find(|i| i["status"]["adoption"]["state"] == "offered").unwrap();
    let path = format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap());
    let (status, job) = core.post(&format!("{path}/adopt"), json!({ "label_password": "label-password" })).await;
    assert_eq!(status, 202, "{job}");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;

    sites.makers.zyxel("NWA50AX PRO", "V7.12(ACGE.1)", "October 22, 2026").unwrap();
    until(&core, &path, |i| i["status"]["adoption"]["firmware"] == "V7.10(ACGE.4)").await;
    let (_, told) = looked_up(&core, &path).await;
    assert_eq!(told["newer"], json!({ "version": "V7.12(ACGE.1)", "installs": true }));
    let password = unit.password();

    unit.fail_at(zyxel_nwa::Fault::RefusesImage);
    let job = upgrade(&core, &path, "V7.12(ACGE.1)").await;
    assert_eq!((&job["status"]["state"], unit.ftp_on()), (&json!("failed"), false), "{job}");
    unit.heal();
    let job = upgrade(&core, &path, "V7.12(ACGE.1)").await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    assert_eq!((unit.version().as_str(), unit.password()), ("V7.12(ACGE.1)", password));
}

// ---- at night ----

/// An activated router with `core`'s devices, which updates itself at night, and follows no release.
fn updates_itself(core: &mut TestCore, sites: &Sites) -> Published {
    let releases = Published::in_folder(&sites.folder.path().join("releases")).unwrap();
    core.mock.set_firmware(Firmware {
        upgradeable: true,
        version: "1.1.0".into(),
        takes: Published::takes(),
        ..Firmware::default()
    });
    core.follows_releases(&releases, &sites.folder.path().join("upgrade"));
    releases
}

async fn activate(core: &TestCore) {
    let (status, revision) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201, "activating: {revision}");
    let (status, answer) = core.post("/api/v1/setup/activate/confirm", json!({})).await;
    assert!(status < 500, "{answer}");
}

#[tokio::test]
async fn at_night_each_device_is_upgraded_the_farthest_first_then_the_router_itself() {
    let (mut core, first, second, first_id, second_id) = a_chain().await;
    for id in [&first_id, &second_id] {
        let path = format!("/api/v1/infrastructure/{id}");
        until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
        assert_eq!(adopt(&core, id).await["status"]["state"], "done");
        until(&core, &path, |i| i["status"]["check"] == "passed").await;
    }
    let sites = sites(&core);
    sites.makers.openwrt("25.12.7", at(LONG_AGO), &[]).unwrap();
    let releases = updates_itself(&mut core, &sites);
    releases.publishes("1.2.0", LONG_AGO).unwrap();
    activate(&core).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((first.version(), second.version()), ("25.12.6".into(), "25.12.6".into()), "by day");

    core.mock.jump_to(NIGHT.parse().unwrap());
    let written = |core: &TestCore| core.mock.calls().iter().any(|call| matches!(call, Call::Upgrade { .. }));
    for _ in 0..600 {
        if written(&core) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(written(&core), "the router itself last: {}", core.get("/api/v1/jobs").await.1);
    assert_eq!((first.version(), second.version()), ("25.12.7".into(), "25.12.7".into()));
    let (_, jobs) = core.get("/api/v1/jobs").await;
    let upgraded: Vec<_> =
        jobs["items"].as_array().unwrap().iter().filter(|j| j["status"]["kind"] != "adopt").collect();
    let items: Vec<_> = upgraded.iter().map(|j| j["status"]["item"].clone()).collect();
    assert_eq!(items, [json!(second_id), json!(first_id), Value::Null], "{jobs}");
    assert_eq!(upgraded[0]["status"]["started_by"], Value::Null, "by itself");
}

#[tokio::test]
async fn at_night_a_version_that_failed_is_not_installed_again_and_the_router_goes_on() {
    let (mut core, first, second, first_id, second_id) = a_chain().await;
    for id in [&first_id, &second_id] {
        let path = format!("/api/v1/infrastructure/{id}");
        until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
        assert_eq!(adopt(&core, id).await["status"]["state"], "done");
        until(&core, &path, |i| i["status"]["check"] == "passed").await;
    }
    let sites = sites(&core);
    sites.makers.openwrt("25.12.7", at(LONG_AGO), &[]).unwrap();
    second.fail_at(Fault::KeepsOldFirmware);
    let _releases = updates_itself(&mut core, &sites);
    activate(&core).await;
    let upgrades = async |core: &TestCore| {
        let (_, jobs) = core.get("/api/v1/jobs").await;
        jobs["items"].as_array().unwrap().iter().filter(|j| j["status"]["kind"] == "upgrade_device").count()
    };
    for night in ["2030-01-08T03:30:00Z", "2030-01-09T03:30:00Z"] {
        core.mock.jump_to(night.parse().unwrap());
        core.mock.report(Observation::presence(Presence::online("02:00:00:00:00:43", Some("127.0.5.43".into()))));
        until(&core, &format!("/api/v1/infrastructure/{second_id}"), |i| {
            i["status"]["adoption"]["upgrade"]["failure"].is_string()
        })
        .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(upgrades(&core).await, 1, "once, on one device alone, {night}");
    }
    assert_eq!((first.version(), second.version()), ("25.12.6".into(), "25.12.6".into()));
}
