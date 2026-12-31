//! New versions of Wrenway online (`docs/design/upgrades.md`): the router follows the releases of one
//! ring, upgrades to the newest when the root account asks, and updates itself and its plugins at night
//! while it is let. The releases are a folder's (`wrenway-fakes`), with real, signed upgrade files that
//! hold nothing to write.

use std::time::Duration;

use serde_json::{Value, json};
use wrenway_fakes::{plugins::Listing, releases::Published};
use wrenway_hal::{Firmware, OtherSlot, OtherState, mock::Call};

use crate::{
    install::job_until,
    support::{PluginBox, TestCore},
};

const FIRMWARE: &str = "/api/v1/system/firmware";
const CHECK: &str = "/api/v1/system/firmware/check";
const UPGRADE: &str = "/api/v1/system/firmware/upgrade";
const TIME_ZONE: &str = "/api/v1/system/time-zone";

/// Days before the night below, in the order of time.
const LONG_AGO: &str = "2030-01-01T10:00:00Z";
const YESTERDAY: &str = "2030-01-07T10:00:00Z";
/// The night, by the clocks at home, which are on UTC here.
const NIGHT: &str = "2030-01-08T03:30:00Z";
const MORNING: &str = "2030-01-08T09:00:00Z";

/// An activated router on 1.1.0, kept, in the morning, and the releases it follows.
struct Router {
    core: TestCore,
    releases: Published,
    folder: tempfile::TempDir,
}

fn on(version: &str) -> Firmware {
    Firmware {
        upgradeable: true,
        version: version.into(),
        takes: Published::takes(),
        other: Some(OtherSlot { version: "1.0.0".into(), state: OtherState::Previous }),
        ..Firmware::default()
    }
}

impl Router {
    async fn new() -> Router {
        let folder = tempfile::tempdir().unwrap();
        let releases = Published::in_folder(&folder.path().join("releases")).unwrap();
        let mut core = TestCore::activated().await;
        core.mock.set_firmware(on("1.1.0"));
        core.mock.jump_to(MORNING.parse().unwrap());
        core.follows_releases(&releases, &folder.path().join("upgrade"));
        Router { core, releases, folder }
    }

    fn falls(&self, time: &str) {
        self.core.mock.jump_to(time.parse().unwrap());
    }

    async fn check(&self) -> Value {
        let (status, firmware) = self.core.post(CHECK, json!({})).await;
        assert_eq!(status, 200, "{firmware}");
        firmware["status"]["releases"].clone()
    }

    async fn set(&self, spec: Value) -> Value {
        let (status, firmware) = self.core.patch(FIRMWARE, json!({ "spec": spec })).await;
        assert_eq!(status, 200, "{firmware}");
        firmware
    }

    /// The upgrades the HAL was asked for, by the name of their file.
    fn written(&self) -> Vec<String> {
        let name = |call: Call| match call {
            Call::Upgrade { file } => Some(file.rsplit('/').next()?.to_owned()),
            _ => None,
        };
        self.core.mock.calls().into_iter().filter_map(name).collect()
    }

    /// The job of the last upgrade, once `check` says yes.
    async fn upgrade(&self, check: impl Fn(&Value) -> bool) -> Value {
        let last = |jobs: &Value| jobs["items"].as_array().and_then(|jobs| jobs.last().cloned());
        let jobs =
            self.core.get_until("/api/v1/jobs", |jobs| last(jobs).is_some_and(|job| check(&job["status"]))).await;
        last(&jobs).unwrap()["status"].clone()
    }

    /// Gives the router time to do what it shouldn't.
    async fn does_nothing(&self) {
        let done = async || (self.written(), self.core.get("/api/v1/jobs").await.1);
        let before = done().await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(done().await, before);
    }

    fn cached(&self) -> usize {
        std::fs::read_dir(self.folder.path().join("upgrade")).unwrap().count()
    }
}

fn ends(status: &Value) -> bool {
    status["state"] != "running"
}

#[tokio::test]
async fn the_newest_release_of_the_ring_the_router_follows_is_offered() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    router.releases.publishes("1.3.4-nightly.20300107", YESTERDAY).unwrap();
    router.releases.publishes("1.0.9-canary", YESTERDAY).unwrap();
    router.releases.publishes("1.4.0-rc", YESTERDAY).unwrap();

    let (_, before) = router.core.get(FIRMWARE).await;
    assert_eq!(before["spec"], json!({ "ring": "stable", "automatic": true }), "until someone changes it");
    assert_eq!(before["status"]["releases"], json!({ "newest": null, "checked_at": null, "unreachable": false }));

    let stable = json!({
        "newest": {
            "id": "release:1.2.0", "version": "1.2.0", "published_at": LONG_AGO, "compared": "newer"
        },
        "checked_at": "2030-01-08T09:00:00+00:00",
        "unreachable": false
    });
    assert_eq!(router.check().await, stable);

    // The list holds every ring's, so another is there at once.
    let nightly = router.set(json!({ "ring": "nightly" })).await;
    assert_eq!(nightly["spec"], json!({ "ring": "nightly", "automatic": true }));
    assert_eq!(nightly["status"]["releases"]["newest"]["version"], "1.3.4-nightly.20300107");
    let canary = router.set(json!({ "ring": "canary" })).await;
    let newest = &canary["status"]["releases"]["newest"];
    assert_eq!((&newest["version"], &newest["compared"]), (&json!("1.0.9-canary"), &json!("older")));
    let (_, revisions) = router.core.get("/api/v1/revisions").await;
    let summary = &revisions["items"][0]["status"]["summary"];
    assert_eq!(summary, "Changed the releases the router follows to canary");
    let (status, refused) = router.core.post(UPGRADE, json!({ "file": "release:1.0.9-canary" })).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("no_such_file")), "the router goes to nothing older");

    router.releases.is_unreachable().unwrap();
    let unreachable = router.check().await;
    assert_eq!(unreachable["unreachable"], true);
    assert_eq!(unreachable["checked_at"], stable["checked_at"], "when it last got an answer");
}

#[tokio::test]
async fn a_box_that_takes_no_upgrades_follows_no_releases() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    router.core.mock.set_firmware(Firmware { upgradeable: false, ..on("1.1.0") });

    assert_eq!(router.check().await, Value::Null);
    router.falls(NIGHT);
    router.does_nothing().await;
}

#[tokio::test]
async fn a_release_is_fetched_then_written_as_one_job() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", YESTERDAY).unwrap();
    router.check().await;

    let (status, job) = router.core.post(UPGRADE, json!({ "file": "release:1.2.0" })).await;

    assert_eq!(status, 202, "{job}");
    assert_eq!((&job["status"]["kind"], &job["status"]["version"]), (&json!("upgrade"), &json!("1.2.0")));
    // The mock HAL has written 40 percent, after the half that fetching takes.
    let writing = job_until(&router.core, &job, |job| job["status"]["progress"]["done"] == 70).await;
    assert_eq!(writing["status"]["state"], "running");
    assert_eq!(router.written(), ["wrenway-1.2.0-sim.img.zst"]);
    let (status, again) = router.core.post(UPGRADE, json!({ "file": "release:1.2.0" })).await;
    assert_eq!((status, again["code"].as_str()), (409, Some("upgrading")));

    router.core.mock.finish_upgrade();

    let done = job_until(&router.core, &job, |job| ends(&job["status"])).await;
    assert_eq!((&done["status"]["state"], &done["status"]["progress"]["done"]), (&json!("done"), &json!(100)));
    router.core.get_until(FIRMWARE, |_| router.cached() == 0).await;
}

#[tokio::test]
async fn a_release_being_written_can_be_cancelled() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", YESTERDAY).unwrap();
    router.check().await;
    let (_, job) = router.core.post(UPGRADE, json!({ "file": "release:1.2.0" })).await;
    job_until(&router.core, &job, |job| job["status"]["progress"]["done"] == 70).await;

    assert_eq!(router.core.delete(UPGRADE).await.0, 202);

    let cancelled = job_until(&router.core, &job, |job| ends(&job["status"])).await;
    assert_eq!(cancelled["status"]["state"], "cancelled");
}

#[tokio::test]
async fn a_file_that_doesnt_come_or_isnt_what_it_should_be_leaves_the_router_as_it_was() {
    let router = Router::new().await;
    let fails = async |version: &str| {
        router.check().await;
        let (status, job) = router.core.post(UPGRADE, json!({ "file": format!("release:{version}") })).await;
        assert_eq!(status, 202, "{job}");
        let failed = job_until(&router.core, &job, |job| ends(&job["status"])).await;
        assert_eq!(failed["status"]["state"], "failed", "{failed}");
        failed["status"]["error"].clone()
    };

    router.releases.publishes("1.2.0", YESTERDAY).unwrap();
    router.releases.damages("1.2.0").unwrap();
    assert_eq!(fails("1.2.0").await, "The new version's file is damaged.");
    // Signed, and no older than the router, but not the version it says: an old one under a new name.
    router.releases.publishes_as("1.3.0", YESTERDAY, "1.1.5").unwrap();
    assert_eq!(fails("1.3.0").await, "The new version's file is damaged.");
    router.releases.publishes("1.4.0", YESTERDAY).unwrap();
    std::fs::remove_file(router.releases.folder().join("wrenway-1.4.0-sim.img.zst")).unwrap();
    assert_eq!(fails("1.4.0").await, "The new version couldn't be fetched from the internet.");

    assert_eq!(router.written(), [""; 0], "the HAL was asked nothing");
    assert_eq!(router.cached(), 0);
}

#[tokio::test]
async fn only_the_root_account_may_change_what_the_router_updates_to() {
    let router = Router::new().await;

    let set = json!({ "spec": { "automatic": false } });
    let (status, refused) = router.core.anonymous().patch(FIRMWARE, set).await;

    assert_eq!(status, 401, "{refused}");
    let bad = router.core.patch(FIRMWARE, json!({ "spec": { "ring": "beta" } })).await;
    assert_eq!(bad.0, 422, "{bad:?}");
}

#[tokio::test]
async fn the_router_upgrades_itself_at_night() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    router.check().await;
    router.does_nothing().await;

    router.falls(NIGHT);

    let job = router.upgrade(|job| job["progress"]["done"] == 70).await;
    assert_eq!((&job["version"], &job["started_by"]), (&json!("1.2.0"), &Value::Null));
    assert_eq!(router.written(), ["wrenway-1.2.0-sim.img.zst"]);
    router.core.mock.finish_upgrade();
    router.upgrade(ends).await;

    // On trial it waits, and there is nothing newer than what it runs then.
    router.releases.publishes("1.3.0", LONG_AGO).unwrap();
    router.core.mock.set_firmware(Firmware { trial: true, ..on("1.2.0") });
    router.falls(MORNING);
    router.falls("2030-01-09T03:30:00Z");
    router.does_nothing().await;
    router.releases.withdraws("1.3.0").unwrap();
    router.core.mock.set_firmware(on("1.2.0"));
    router.does_nothing().await;
}

#[tokio::test]
async fn updates_begin_at_the_time_of_day_the_owner_chose_past_midnight_too() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    let set = router.set(json!({ "time": "23:30" })).await;
    assert_eq!(set["spec"], json!({ "ring": "stable", "automatic": true, "time": "23:30" }));

    router.falls("2030-01-09T03:30:00Z");
    router.does_nothing().await;
    router.falls("2030-01-09T23:29:00Z");
    router.does_nothing().await;
    router.falls("2030-01-10T00:30:00Z");
    router.upgrade(|job| job["progress"]["done"] == 70).await;

    // Cancelled past midnight, it isn't tried again before the next evening.
    assert_eq!(router.core.delete(UPGRADE).await.0, 202);
    router.upgrade(|job| job["state"] == "cancelled").await;
    router.falls("2030-01-10T01:20:00Z");
    router.does_nothing().await;
    router.falls("2030-01-10T23:30:00Z");
    router.upgrade(|job| job["progress"]["done"] == 70).await;

    let (_, revisions) = router.core.get("/api/v1/revisions").await;
    assert_eq!(revisions["items"][0]["status"]["summary"], "Set automatic updates to 23:30");
    let (status, refused) = router.core.patch(FIRMWARE, json!({ "spec": { "time": "24:00" } })).await;
    assert_eq!(status, 422, "{refused}");
}

#[tokio::test]
async fn a_time_chosen_while_it_is_that_time_counts_from_the_next_day() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    router.does_nothing().await;

    // It is 09:00.
    router.set(json!({ "time": "08:45" })).await;
    router.does_nothing().await;
    // 08:45 in Paris is 07:45 on UTC: not now, and then 09:00 in Paris is, as the zone is chosen.
    router.core.patch(TIME_ZONE, json!({ "spec": { "name": "Europe/Paris" } })).await;
    router.does_nothing().await;

    router.falls("2030-01-09T07:44:00Z");
    router.does_nothing().await;
    router.falls("2030-01-09T07:46:00Z");
    router.upgrade(|job| job["progress"]["done"] == 70).await;
}

#[tokio::test]
async fn the_owner_chooses_the_time_zone_once_none_is_known() {
    let router = Router::new().await;
    let (status, unknown) = router.core.get(TIME_ZONE).await;
    assert_eq!((status, &unknown["spec"]), (200, &json!({ "name": null })));
    let zones = unknown["status"]["zones"].as_array().unwrap();
    assert!(zones.contains(&json!("America/New_York")));
    let nights = json!({ "days": ["tuesday"], "start": "21:00", "end": "07:00" });
    let bedtime = json!({ "spec": { "name": "Bedtime", "groups": ["home"], "blocks": [nights] } });
    assert_eq!(router.core.post("/api/v1/schedules", bedtime).await.0, 201);

    let chosen = json!({ "spec": { "name": "America/New_York" } });
    let (status, saved) = router.core.patch(TIME_ZONE, chosen.clone()).await;

    assert_eq!((status, &saved["spec"]), (200, &chosen["spec"]));
    assert_eq!(router.core.get(TIME_ZONE).await.1["spec"], chosen["spec"]);
    let (_, revisions) = router.core.get("/api/v1/revisions").await;
    assert_eq!(revisions["items"][0]["status"]["summary"], "Changed the time zone to America/New_York");
    let (_, schedule) = router.core.get("/api/v1/schedules/1").await;
    assert_eq!(schedule["status"]["next"]["start"], "2030-01-08T21:00:00-05:00");
    // 03:00 there is 08:00 on UTC.
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    router.falls("2030-01-09T03:30:00Z");
    router.does_nothing().await;
    router.falls("2030-01-09T08:00:00Z");
    router.upgrade(|job| job["progress"]["done"] == 70).await;
}

#[tokio::test]
async fn a_time_zone_there_is_none_of_or_from_nobody_signed_in_is_refused() {
    let router = Router::new().await;

    let lost = router.core.patch(TIME_ZONE, json!({ "spec": { "name": "Atlantis/Lost" } })).await;
    assert_eq!((lost.0, &lost.1["code"]), (422, &json!("unknown_time_zone")));
    let paris = json!({ "spec": { "name": "Europe/Paris" } });
    assert_eq!(router.core.anonymous().patch(TIME_ZONE, paris).await.0, 401);
    assert_eq!(router.core.get(TIME_ZONE).await.1["spec"], json!({ "name": null }));

    // In a changeset, as any other change.
    let operations = json!([{ "op": "update_time_zone", "spec": { "name": "Europe/Paris" } }]);
    let (status, preview) =
        router.core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;
    assert_eq!(status, 200, "{preview}");
    let changed = json!([{ "resource": "time_zone", "before": { "name": null }, "after": { "name": "Europe/Paris" } }]);
    assert_eq!(preview["status"]["diff"], changed);
}

#[tokio::test]
async fn a_rebuild_of_the_release_the_router_runs_is_taken_the_next_night() {
    let router = Router::new().await;
    router.releases.publishes("1.1.0", LONG_AGO).unwrap();
    router.falls(NIGHT);
    router.does_nothing().await;

    router.releases.rebuilds("1.1.0", "1.1.0.1").unwrap();
    router.falls(MORNING);
    let offered = router.check().await["newest"].clone();
    assert_eq!((&offered["version"], &offered["compared"]), (&json!("1.1.0.1"), &json!("newer")));
    router.falls("2030-01-09T03:30:00Z");

    router.upgrade(|job| job["version"] == "1.1.0.1" && job["progress"]["done"] == 70).await;
    assert_eq!(router.written(), ["wrenway-1.1.0.1-sim.img.zst"]);
    router.core.mock.finish_upgrade();
    router.upgrade(ends).await;

    // It failed its trial here. The release still runs, so the next rebuild is tried.
    router.core.mock.set_firmware(Firmware { withheld: vec!["1.1.0.1".into()], ..on("1.1.0") });
    router.falls("2030-01-10T03:30:00Z");
    router.does_nothing().await;
    router.releases.rebuilds("1.1.0", "1.1.0.2").unwrap();
    router.falls("2030-01-11T03:30:00Z");
    router.upgrade(|job| job["version"] == "1.1.0.2" && job["progress"]["done"] == 70).await;
}

#[tokio::test]
async fn a_release_just_out_one_that_failed_here_and_one_the_owner_didnt_ask_for_wait() {
    let router = Router::new().await;
    router.releases.publishes("1.2.0", YESTERDAY).unwrap();
    router.falls(NIGHT);
    router.does_nothing().await;

    // Days later it is out for long enough, but the router fell back from it.
    router.core.mock.set_firmware(Firmware { withheld: vec!["1.2.0".into()], ..on("1.1.0") });
    router.falls("2030-01-12T03:30:00Z");
    router.does_nothing().await;
    // Its rebuild holds the same Wrenway.
    router.releases.rebuilds("1.2.0", "1.2.0.1").unwrap();
    router.falls("2030-01-12T04:30:00Z");
    router.does_nothing().await;

    router.set(json!({ "automatic": false })).await;
    router.releases.publishes("1.3.0", LONG_AGO).unwrap();
    router.falls(MORNING);
    router.falls("2030-01-13T03:30:00Z");
    router.does_nothing().await;

    router.set(json!({ "automatic": true })).await;
    let job = router.upgrade(|job| job["version"] == "1.3.0").await;
    assert_eq!(job["started_by"], Value::Null);
}

#[tokio::test]
async fn an_update_waits_while_the_home_is_on_a_phones_mobile_internet_and_comes_once_the_cable_works() {
    let router = Router::new().await;
    router.core.patch("/api/v1/wans/1", json!({ "spec": { "port": 1 } })).await;
    let (_, window) = router.core.get("/api/v1/changesets/pending").await;
    router.core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await;
    router.core.report_upstream(1, false);
    router.core.report_phone();
    let in_use = |wan: &Value| wan["status"]["mobile"][0]["in_use"] == true;
    router.core.get_until("/api/v1/wans/1", in_use).await;
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    router.falls(NIGHT);
    router.does_nothing().await;

    router.core.report_upstream(1, true);
    router.upgrade(|job| job["version"] == "1.2.0").await;
}

#[tokio::test]
async fn a_download_that_fails_at_night_is_tried_again_and_a_cancelled_one_isnt() {
    let router = Router::new().await;
    router.set(json!({ "ring": "nightly" })).await;
    router.releases.publishes("1.2.0-nightly.20300108", NIGHT).unwrap();
    let file = router.releases.folder().join("wrenway-1.2.0-nightly.20300108-sim.img.zst");
    let aside = router.releases.folder().join("aside");
    std::fs::rename(&file, &aside).unwrap();
    router.falls(NIGHT);
    router.upgrade(|job| job["state"] == "failed").await;

    std::fs::rename(&aside, &file).unwrap();
    router.upgrade(|job| job["progress"]["done"] == 70).await;
    assert_eq!(router.core.delete(UPGRADE).await.0, 202);
    router.upgrade(|job| job["state"] == "cancelled").await;

    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(router.written().len(), 1, "none more tonight");
    router.falls(MORNING);
    router.does_nothing().await;
    router.falls("2030-01-09T03:30:00Z");
    router.upgrade(|job| job["progress"]["done"] == 70).await;
}

#[tokio::test]
async fn the_plugins_update_themselves_first_and_one_that_failed_here_isnt_tried_again() {
    let plugins = PluginBox::new();
    let mut router = Router::new().await;
    router.core.takes_plugins(&plugins).await;
    router.core.post("/api/v1/plugins/check", json!({})).await;
    router.core.post("/api/v1/plugins/example/install", json!({})).await;
    let runs = async |version: &str| {
        let running = |p: &Value| p["status"]["stage"] == "running" && p["status"]["version"] == version;
        router.core.get_until("/api/v1/plugins/example", running).await["status"].clone()
    };
    runs("1.0.0").await;
    router.releases.publishes("1.2.0", LONG_AGO).unwrap();
    plugins.published.lists(&Listing::UpTo("1.1.0".into())).unwrap();

    router.falls(NIGHT);
    router.upgrade(|job| job["progress"]["done"] == 70).await;
    runs("1.1.0").await;
    router.core.mock.finish_upgrade();
    router.upgrade(ends).await;
    router.core.mock.set_firmware(on("1.2.0"));

    // 1.2.0 never works: its trial fails, once.
    plugins.published.lists(&Listing::UpTo("1.2.0".into())).unwrap();
    router.falls(MORNING);
    router.falls("2030-01-09T03:30:00Z");
    let failed = |p: &Value| p["status"]["failed"] == "1.2.0" && p["status"]["stage"] == "running";
    router.core.get_until("/api/v1/plugins/example", failed).await;
    router.falls(MORNING);
    router.falls("2030-01-10T03:30:00Z");
    for _ in 0..20 {
        let (_, plugin) = router.core.get("/api/v1/plugins/example").await;
        assert_eq!((&plugin["status"]["version"], &plugin["status"]["to"]), (&json!("1.1.0"), &Value::Null));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
