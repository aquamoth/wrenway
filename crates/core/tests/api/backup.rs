//! A configuration file with everything (#400): what it brings beside the settings (the traffic history, the
//! floor plans, and what each plugin keeps, such as its sign-in), onto a fresh box, onto a router in use once
//! that is confirmed, and onto the disk by way of the install stick.
//!
//! The example plugin keeps how many times it started, and says so: one that was saved once it had started
//! once says "Started 2 times." wherever it goes on, and one that lost what it kept "Started once.".

use std::path::Path;

use serde_json::{Value, json};
use wrenway_hal::{Disk, Transport, mock::Call};

use crate::{
    floor_plans::arranged,
    install::job_until,
    plugins::confirms,
    support::{PASSWORD, PluginBox, TestCore},
    usage::{TABLET, a_household_on, started_again, used},
};

const RESTORE: &str = "/api/v1/system/restore";
const EXAMPLE: &str = "/api/v1/plugins/example";
const FLOOR_PLANS: &str = "/api/v1/floor-plans";

/// Waits until the example says that it `started` so.
async fn example_says(core: &TestCore, started: &str) {
    let text = format!("Hello. Started {started}.");
    core.get_until(EXAMPLE, |p| p["status"]["says"]["text"] == text.as_str()).await;
}

async fn with_the_example(core: &mut TestCore, plugins: &PluginBox) {
    core.takes_plugins(plugins).await;
    core.post("/api/v1/plugins/check", json!({})).await;
    assert_eq!(core.post(&format!("{EXAMPLE}/install"), json!({})).await.0, 202);
    example_says(core, "once").await;
}

/// The file with everything of a household that used 1000 bytes down and 10 up, has a floor plan, and has
/// the example, which started once.
async fn everything_of_a_household() -> Vec<u8> {
    let (dir, plugins) = (tempfile::tempdir().unwrap(), PluginBox::new());
    let (mut core, mut the_box, ..) = a_household_on(dir.path()).await;
    with_the_example(&mut core, &plugins).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;
    let arrangement = arranged(&core).await;
    let (status, kept) = core.patch(FLOOR_PLANS, json!({ "spec": arrangement })).await;
    assert_eq!(status, 200, "{kept}");
    let (status, file, name) = core.client.download_everything(PASSWORD).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&file));
    assert_eq!(name.as_deref(), Some("attachment; filename=\"wrenway-everything-2030-01-01.age\""));
    example_says(&core, "once").await;
    assert_eq!(left_in(&dir.path().join("backup")), Vec::<String>::new(), "nothing of it stays on the router");
    file
}

fn left_in(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten();
    entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()
}

/// What the household's file brings back of everything but the plugin.
async fn has_the_households_past(core: &TestCore) {
    assert_eq!(used(core, "/api/v1").await, (1_000, 10));
    let (_, plans) = core.get(FLOOR_PLANS).await;
    assert_eq!(plans["spec"]["plans"].as_array().map(Vec::len), Some(1), "{plans}");
}

/// Whether the HAL was ever to run the example before it had put back what the example kept.
fn ran_before_it_was_back(core: &TestCore) -> bool {
    let calls = core.mock.calls();
    let back = calls.iter().position(|call| matches!(call, Call::RestorePluginData { .. })).expect("put back");
    calls[..back].iter().any(|call| matches!(call, Call::ApplyPlugins(area) if !area.run.is_empty()))
}

#[tokio::test]
async fn a_fresh_box_goes_on_as_the_router_that_was_saved_its_plugins_signed_in_as_before() {
    let file = everything_of_a_household().await;
    let (dir, plugins) = (tempfile::tempdir().unwrap(), PluginBox::new());
    let fresh = TestCore::start_on(&dir.path().join("store.sqlite")).await;

    assert_eq!(fresh.client.restore(RESTORE, &file, PASSWORD, None).await.0, 202);
    assert!(fresh.starts_again().await);
    drop(fresh);
    let the_box = crate::usage::Box::later();
    let mut core = started_again(dir.path(), &the_box).await;
    has_the_households_past(&core).await;
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404, "nothing to confirm");

    core.takes_plugins(&plugins).await;
    example_says(&core, "2 times").await;
    assert!(!ran_before_it_was_back(&core));
    assert!(!dir.path().join("plugin-data-example.tar").exists());
}

#[tokio::test]
async fn only_the_settings_of_a_file_with_everything_are_restored_when_that_is_asked() {
    let file = everything_of_a_household().await;
    let dir = tempfile::tempdir().unwrap();
    let fresh = TestCore::start_on(&dir.path().join("store.sqlite")).await;

    assert_eq!(fresh.client.restore_settings_only(RESTORE, &file, PASSWORD).await.0, 202);
    drop(fresh);

    let core = started_again(dir.path(), &crate::usage::Box::later()).await;
    assert_eq!(used(&core, "/api/v1").await, (0, 0));
    assert!(!dir.path().join("plugin-data-example.tar").exists());
    let (_, devices) = core.get("/api/v1/devices").await;
    assert_eq!(devices["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_router_in_use_keeps_what_it_has_until_the_restore_is_confirmed_and_then_starts_again_on_it() {
    let file = everything_of_a_household().await;
    let (dir, plugins) = (tempfile::tempdir().unwrap(), PluginBox::new());
    let (mut core, mut the_box, ..) = a_household_on(dir.path()).await;
    core.takes_plugins(&plugins).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 7, 7)]).await;

    let (status, window) = core.client.restore(RESTORE, &file, PASSWORD, None).await;
    assert_eq!(status, 201, "{window}");
    let (status, refused) = core.client.restore(RESTORE, &file, PASSWORD, None).await;
    assert_eq!((status, refused["code"].as_str()), (409, Some("change_pending")));
    assert_eq!(used(&core, "/api/v1").await, (7, 7));
    // The plugin is installed by the restore, and would start as another one.
    core.get_until(EXAMPLE, |p| p["status"]["stage"] == "installing").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(plugins.host.states().plugins.iter().filter(|p| p.running.is_some()).count(), 0);

    confirms(&core).await;
    assert!(core.starts_again().await);
    core.stops();
    drop(core);
    let mut core = started_again(dir.path(), &the_box).await;
    has_the_households_past(&core).await;
    core.takes_plugins(&plugins).await;
    example_says(&core, "2 times").await;
    assert!(!ran_before_it_was_back(&core));
    assert!(!dir.path().join("restored").exists());
}

#[tokio::test]
async fn a_restore_nobody_confirms_leaves_everything_as_it_was() {
    let file = everything_of_a_household().await;
    let (dir, plugins) = (tempfile::tempdir().unwrap(), PluginBox::new());
    let (mut core, mut the_box, ..) = a_household_on(dir.path()).await;
    with_the_example(&mut core, &plugins).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 7, 7)]).await;

    // Its own plugin runs on meanwhile: an owner may be reaching the router through it.
    let (status, window) = core.client.restore(RESTORE, &file, PASSWORD, None).await;
    assert_eq!(status, 201, "{window}");
    assert!(dir.path().join("restored").join("complete").exists());
    the_box.carry(&core, 91, &[(TABLET, "home", 7, 7)]).await;
    core.mock.jump_to(window["status"]["deadline"].as_str().unwrap().parse().unwrap());
    core.get_until("/api/v1/revisions", |r| {
        r["items"][0]["status"]["summary"].as_str().is_some_and(|s| s.starts_with("Reverted"))
    })
    .await;

    assert!(!dir.path().join("restored").exists());
    assert!(!core.starts_again().await);
    assert_eq!(used(&core, "/api/v1").await, (7, 7));
    example_says(&core, "once").await;
    assert!(!core.mock.calls().iter().any(|call| matches!(call, Call::RestorePluginData { .. })));
}

#[tokio::test]
async fn what_the_box_fails_to_put_back_is_tried_again_and_the_plugin_waits_for_it() {
    let file = everything_of_a_household().await;
    let (dir, plugins) = (tempfile::tempdir().unwrap(), PluginBox::new());
    let fresh = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    assert_eq!(fresh.client.restore(RESTORE, &file, PASSWORD, None).await.0, 202);
    drop(fresh);

    // What came is unreadable for now.
    let waits = dir.path().join("plugin-data-example.tar");
    let mut core = started_again(dir.path(), &crate::usage::Box::later()).await;
    let data = std::fs::read(&waits).unwrap();
    std::fs::write(&waits, [0xff]).unwrap();
    core.takes_plugins(&plugins).await;
    core.get_until(EXAMPLE, |p| p["status"]["stage"] == "not_working").await;
    std::fs::write(&waits, data).unwrap();

    example_says(&core, "2 times").await;
    assert!(!ran_before_it_was_back(&core));
}

#[tokio::test]
async fn a_plugin_whose_data_cant_be_saved_fails_the_download_rather_than_be_left_out() {
    let (dir, plugins) = (tempfile::tempdir().unwrap(), PluginBox::new());
    let (mut core, ..) = a_household_on(dir.path()).await;
    with_the_example(&mut core, &plugins).await;
    core.mock.set_failing(true);

    let (status, refused, _) = core.client.download_everything(PASSWORD).await;

    let refused: Value = serde_json::from_slice(&refused).unwrap();
    assert_eq!((status, refused["code"].as_str()), (409, Some("plugin_not_saved")));
}

/// The install stick and the box's own disk.
fn disks() -> Vec<Disk> {
    let disk = |id: &str, boot| Disk {
        id: id.into(),
        model: "Example".into(),
        size_bytes: 500_107_862_016,
        serial: format!("SN-{id}"),
        transport: if boot { Transport::Usb } else { Transport::Nvme },
        bus_position: id.into(),
        device_path: format!("/dev/{id}"),
        removable: boot,
        upgradeable: false,
        has_partitions: true,
        boot,
    };
    vec![disk("sda", true), disk("nvme0n1", false)]
}

#[tokio::test]
async fn a_reinstall_that_brings_the_file_goes_on_as_the_router_that_was_saved() {
    let file = everything_of_a_household().await;
    // Brought to the install, or restored on the stick first, where no plugin runs.
    for restored_first in [false, true] {
        let (dir, plugins) = (tempfile::tempdir().unwrap(), PluginBox::new());
        let store = dir.path().join("store.sqlite");
        let mut live = TestCore::running_live_on(&store).await;
        let (status, job) = if restored_first {
            assert_eq!(live.client.restore(RESTORE, &file, PASSWORD, None).await.0, 202);
            drop(live);
            live = TestCore::running_live_on(&store).await;
            assert_eq!(live.client.sign_in(PASSWORD).await.0, 204);
            live.takes_plugins(&PluginBox::new()).await;
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            assert!(dir.path().join("plugin-data-example.tar").exists(), "it waits for a router that runs plugins");
            live.mock.set_disks(disks());
            live.client.install("nvme0n1", PASSWORD).await
        } else {
            live.mock.set_disks(disks());
            live.anonymous().install_bringing("nvme0n1", &file, PASSWORD, None).await
        };
        assert_eq!(status, 202, "{job}");
        job_until(&live, &job, |job| job["status"]["phase"] == "remove_stick").await;
        // The HAL copies what is carried onto the disk's empty /var.
        let disk = tempfile::tempdir().unwrap();
        std::fs::create_dir(disk.path().join("snapshot")).unwrap();
        for name in left_in(&dir.path().join("snapshot")) {
            std::fs::copy(dir.path().join("snapshot").join(&name), disk.path().join("snapshot").join(&name)).unwrap();
        }
        live.stops();

        let mut installed = started_again(disk.path(), &crate::usage::Box::later()).await;
        has_the_households_past(&installed).await;
        installed.takes_plugins(&plugins).await;
        example_says(&installed, "2 times").await;
        assert!(!ran_before_it_was_back(&installed), "restored on the stick first: {restored_first}");
    }
}
