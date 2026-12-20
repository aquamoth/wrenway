//! Installing onto the box's disk from the install stick: `GET /system` names the disks an install may
//! use while the box runs live, and `POST /system/install` is a job that follows the HAL's phases up to
//! "remove the stick", carrying the router's snapshot onto the disk. A core started on the carried
//! snapshot, as the installed box's is, starts on the same setup and certificate.

use std::path::Path;

use serde_json::{Value, json};
use wrenway_hal::{Disk, Transport, mock::Call};

use crate::support::{PASSWORD, TestCore};

fn disk(id: &str, model: &str, bus_position: &str) -> Disk {
    Disk {
        id: id.into(),
        model: model.into(),
        size_bytes: 500_107_862_016,
        serial: format!("SN-{id}"),
        transport: Transport::Nvme,
        bus_position: bus_position.into(),
        device_path: format!("/dev/{id}"),
        removable: false,
        upgradeable: false,
        has_partitions: true,
        boot: false,
    }
}

/// The install stick the box runs from.
fn stick() -> Disk {
    Disk { transport: Transport::Usb, boot: true, size_bytes: 1_000_000_000, ..disk("sda", "Example Stick", "usb") }
}

/// The box's own disk.
fn nvme() -> Disk {
    disk("nvme0n1", "Example NVMe", "pci-0000:01:00.0-nvme-1")
}

/// An activated router running live from its stick, its store in `dir`, with the stick and one disk.
pub(crate) async fn live_and_activated(dir: &Path) -> TestCore {
    let mut core = TestCore::running_live_on(&dir.join("store.sqlite")).await;
    core.mock.set_disks(vec![stick(), nvme()]);
    core.client.save_password(PASSWORD).await;
    let (status, _) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201);
    core
}

pub(crate) async fn job_until(core: &TestCore, job: &Value, check: impl Fn(&Value) -> bool) -> Value {
    core.get_until(&format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), check).await
}

fn installs(core: &TestCore) -> Vec<Call> {
    core.mock.calls().into_iter().filter(|c| matches!(c, Call::Install { .. })).collect()
}

#[tokio::test]
async fn a_live_router_names_the_disks_it_may_be_installed_onto_and_never_the_stick() {
    let core = TestCore::running_live().await;
    core.mock.set_disks(vec![
        stick(),
        disk("nvme1n1", "Example NVMe", "pci-0000:02:00.0-nvme-1"),
        disk("nvme0n1", "Example NVMe", "pci-0000:01:00.0-nvme-1"),
    ]);

    let (status, system) = core.get("/api/v1/system").await;

    assert_eq!(status, 200);
    assert_eq!(
        system["status"]["disks"],
        json!([
            { "id": "nvme0n1", "name": "Example NVMe 500 GB, first slot", "technical": "/dev/nvme0n1 · pci-0000:01:00.0-nvme-1 · serial SN-nvme0n1" },
            { "id": "nvme1n1", "name": "Example NVMe 500 GB, second slot", "technical": "/dev/nvme1n1 · pci-0000:02:00.0-nvme-1 · serial SN-nvme1n1" },
        ])
    );
}

#[tokio::test]
async fn an_installed_router_names_no_disk_and_refuses_to_install() {
    let core = TestCore::activated().await;
    core.mock.set_disks(vec![nvme()]);

    let (_, system) = core.get("/api/v1/system").await;
    let (status, refused) = core.client.install("nvme0n1", PASSWORD).await;

    assert_eq!(system["status"]["disks"], json!([]));
    assert_eq!((status, refused["code"].as_str()), (409, Some("not_live")));
    assert_eq!(installs(&core), vec![]);
}

#[tokio::test]
async fn an_install_takes_the_admin_password_again_and_only_a_disk_that_is_offered() {
    let dir = tempfile::tempdir().unwrap();
    let core = live_and_activated(dir.path()).await;

    let wrong = core.client.install("nvme0n1", "not-the-password").await;
    let the_stick = core.client.install("sda", PASSWORD).await;
    let nothing = core.client.install("vdz", PASSWORD).await;
    let (status, refused) = core.anonymous().install("nvme0n1", PASSWORD).await;

    assert_eq!((wrong.0, wrong.1["code"].as_str()), (401, Some("wrong_password")));
    assert_eq!((the_stick.0, the_stick.1["code"].as_str()), (422, Some("no_such_disk")));
    assert_eq!((nothing.0, nothing.1["code"].as_str()), (422, Some("no_such_disk")));
    assert_eq!((status, refused["code"].as_str()), (401, Some("not_signed_in")));
    assert_eq!(installs(&core), vec![], "the HAL was asked nothing");
    assert!(!dir.path().join("snapshot").exists(), "nothing was written to carry");
}

#[tokio::test]
async fn an_install_is_a_job_that_follows_the_phases_to_remove_the_stick_and_carries_the_router_onto_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    let core = live_and_activated(dir.path()).await;
    core.report_lease("02:00:00:00:00:01", "tablet").await;
    let certificate = std::fs::read_to_string(dir.path().join("certificate.pem")).unwrap();

    let (status, job) = core.client.install("nvme0n1", PASSWORD).await;

    assert_eq!(status, 202, "{job}");
    assert_eq!(job["status"]["kind"], "install");
    assert_eq!(job["status"]["state"], "running");
    let carry = dir.path().join("snapshot");
    assert_eq!(
        installs(&core),
        vec![Call::Install { disk: "nvme0n1".into(), carry: Some(carry.to_string_lossy().into()) }]
    );
    let ready = job_until(&core, &job, |job| job["status"]["phase"] == "remove_stick").await;
    assert_eq!(ready["status"]["state"], "running", "until the stick is out");
    assert_eq!(ready["status"]["progress"], json!({ "done": 4, "total": 4 }));
    // What the HAL puts on the disk's /var, as it was when the install started.
    let disk = tempfile::tempdir().unwrap();
    std::fs::create_dir(disk.path().join("snapshot")).unwrap();
    for entry in std::fs::read_dir(&carry).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), disk.path().join("snapshot").join(entry.file_name())).unwrap();
    }

    core.mock.pull_media();

    let done = job_until(&core, &job, |job| job["status"]["state"] != "running").await;
    assert_eq!(done["status"]["state"], "done");
    drop(core);
    // The installed box's core starts on the carried snapshot, on an empty /var.
    let mut installed = TestCore::start_on(&disk.path().join("store.sqlite")).await;
    assert_eq!(installed.client.sign_in(PASSWORD).await.0, 204, "the same admin password");
    let (_, setup) = installed.get("/api/v1/setup").await;
    assert_eq!(setup["status"]["activated"], true);
    let (_, devices) = installed.get("/api/v1/devices").await;
    assert_eq!(devices["items"][0]["spec"]["name"], "tablet");
    assert_eq!(std::fs::read_to_string(disk.path().join("certificate.pem")).unwrap(), certificate);
    assert_eq!(
        installed.get("/api/v1/changesets/pending").await.0,
        404,
        "no restore to confirm: it is the owner's own setup"
    );
}

#[tokio::test]
async fn an_install_that_fails_fails_its_job_and_the_live_router_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let core = live_and_activated(dir.path()).await;
    core.mock.set_failing(true);

    let (status, job) = core.client.install("nvme0n1", PASSWORD).await;
    let failed = job_until(&core, &job, |job| job["status"]["state"] != "running").await;

    assert_eq!(status, 202);
    assert_eq!(failed["status"]["state"], "failed");
    assert!(failed["status"]["error"].as_str().unwrap().contains("The install failed"), "{failed}");
    assert!(!dir.path().join("snapshot").exists(), "nothing is left to be put in place at the next start");
    core.mock.set_failing(false);
    let (again, _) = core.client.install("nvme0n1", PASSWORD).await;
    assert_eq!(again, 202, "it may be tried again");
}

#[tokio::test]
async fn one_install_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let core = live_and_activated(dir.path()).await;
    let (first, _) = core.client.install("nvme0n1", PASSWORD).await;

    let (status, refused) = core.client.install("nvme0n1", PASSWORD).await;

    assert_eq!(first, 202);
    assert_eq!((status, refused["code"].as_str()), (409, Some("installing")));
}

#[tokio::test]
async fn before_the_admin_password_anyone_may_install_with_none() {
    let dir = tempfile::tempdir().unwrap();
    let core = TestCore::running_live_on(&dir.path().join("store.sqlite")).await;
    core.mock.set_disks(vec![stick(), nvme()]);

    let (status, job) = core.anonymous().install("nvme0n1", "").await;

    assert_eq!(status, 202, "{job}");
    assert_eq!(job["status"]["started_by"], Value::Null);
}

#[tokio::test]
async fn an_install_from_the_first_page_carries_the_wizard_on_to_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let core = TestCore::running_live_on(&dir.path().join("store.sqlite")).await;
    core.mock.set_disks(vec![stick(), nvme()]);

    let (status, job) = core.anonymous().install("nvme0n1", "").await;
    job_until(&core, &job, |job| job["status"]["phase"] == "remove_stick").await;
    core.mock.pull_media();
    job_until(&core, &job, |job| job["status"]["state"] == "done").await;

    assert_eq!(status, 202, "{job}");
    let (_, live) = core.get("/api/v1/setup").await;
    assert_eq!(live["spec"]["step"], "welcome", "the live router is where it was");
    drop(core);
    let installed = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    let (_, setup) = installed.get("/api/v1/setup").await;
    assert_eq!(setup["spec"]["step"], "check", "the welcome's choice was made: installing");
}

#[tokio::test]
async fn once_the_install_is_done_the_core_starts_again_on_what_it_carried_as_the_installed_box_does() {
    let dir = tempfile::tempdir().unwrap();
    let core = live_and_activated(dir.path()).await;
    let (_, job) = core.client.install("nvme0n1", PASSWORD).await;
    job_until(&core, &job, |job| job["status"]["phase"] == "remove_stick").await;

    core.mock.pull_media();
    job_until(&core, &job, |job| job["status"]["state"] == "done").await;

    // On a box the reboot is under way already; the simulator's box keeps its core, which starts again.
    assert!(core.starts_again().await, "the core stops, to start again");
    assert!(dir.path().join("snapshot").exists(), "what was carried waits to be put in place");
}

/// A configuration file downloaded from an activated router with the admin password [`PASSWORD`] and
/// one device, "tablet".
async fn saved_configuration() -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut saved = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    saved.client.save_password(PASSWORD).await;
    let (status, _) = saved.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201);
    saved.report_lease("02:00:00:00:00:01", "tablet").await;
    let (status, file, _) = saved.client.download(PASSWORD).await;
    assert_eq!(status, 200);
    file
}

#[tokio::test]
async fn a_fresh_live_router_installs_a_saved_configuration_with_the_files_password_and_its_own_certificate() {
    let file = saved_configuration().await;
    let dir = tempfile::tempdir().unwrap();
    let core = TestCore::running_live_on(&dir.path().join("store.sqlite")).await;
    let read = |path: &Path| std::fs::read_to_string(path).unwrap();
    let certificate = read(&dir.path().join("certificate.pem"));
    core.mock.set_disks(vec![stick(), nvme()]);

    let wrong = core.anonymous().install_bringing("nvme0n1", &file, "not-the-password", None).await;
    assert_eq!((wrong.0, wrong.1["code"].as_str()), (401, Some("wrong_password")));
    assert_eq!(installs(&core), vec![], "the HAL was asked nothing");
    let (status, job) = core.anonymous().install_bringing("nvme0n1", &file, PASSWORD, None).await;
    assert_eq!(status, 202, "{job}");
    job_until(&core, &job, |job| job["status"]["phase"] == "remove_stick").await;
    core.mock.pull_media();
    job_until(&core, &job, |job| job["status"]["state"] == "done").await;
    let (_, live) = core.get("/api/v1/setup").await;
    assert_eq!(live["status"]["activated"], false, "the live router is as it was");
    assert_eq!(read(&dir.path().join("snapshot").join("certificate.pem")), certificate, "the live box's is carried");
    drop(core);

    let mut installed = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    assert_eq!(installed.client.sign_in(PASSWORD).await.0, 204, "the file's admin password");
    let (_, setup) = installed.get("/api/v1/setup").await;
    assert_eq!(setup["status"]["activated"], true);
    let (_, devices) = installed.get("/api/v1/devices").await;
    assert_eq!(devices["items"][0]["spec"]["name"], "tablet");
    assert_eq!(read(&dir.path().join("certificate.pem")), certificate, "the box's own, not the saved router's");
    assert_eq!(installed.get("/api/v1/changesets/pending").await.0, 404, "nothing to confirm: no restore");
}

#[tokio::test]
async fn once_the_admin_password_exists_an_install_bringing_a_file_takes_it_and_the_files_own_only_when_needed() {
    let file = saved_configuration().await;
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::running_live_on(&dir.path().join("store.sqlite")).await;
    core.mock.set_disks(vec![stick(), nvme()]);
    let admin = "heron-willow-basalt-quartz-208";
    core.client.save_password(admin).await;

    let not_signed_in = core.anonymous().install_bringing("nvme0n1", &file, admin, None).await;
    let wrong = core.client.install_bringing("nvme0n1", &file, PASSWORD, None).await;
    let needed = core.client.install_bringing("nvme0n1", &file, admin, None).await;
    let wrong_file = core.client.install_bringing("nvme0n1", &file, admin, Some("not-the-password")).await;
    let (status, job) = core.client.install_bringing("nvme0n1", &file, admin, Some(PASSWORD)).await;

    assert_eq!((not_signed_in.0, not_signed_in.1["code"].as_str()), (401, Some("not_signed_in")));
    assert_eq!((wrong.0, wrong.1["code"].as_str()), (401, Some("wrong_password")));
    assert_eq!((needed.0, needed.1["code"].as_str()), (422, Some("file_password_needed")));
    assert_eq!((wrong_file.0, wrong_file.1["code"].as_str()), (401, Some("wrong_file_password")));
    assert_eq!(status, 202, "{job}");
}

#[tokio::test]
async fn the_install_job_starts_at_a_fresh_reading_of_the_hals_clock() {
    let dir = tempfile::tempdir().unwrap();
    let core = live_and_activated(dir.path()).await;
    // Minutes on, and nothing told the core: its last reading is from Activate.
    core.mock.set_time("2030-01-01T00:08:00Z".parse().unwrap());

    let (status, job) = core.client.install("nvme0n1", PASSWORD).await;

    assert_eq!(status, 202, "{job}");
    assert_eq!(job["status"]["started_at"], "2030-01-01T00:08:00Z");
}

#[tokio::test]
async fn an_install_refuses_a_file_whose_store_doesnt_open_and_installs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let core = TestCore::running_live_on(&dir.path().join("store.sqlite")).await;
    core.mock.set_disks(vec![stick(), nvme()]);
    // A whole, encrypted file whose store is only the start of an SQLite database: the installed
    // router couldn't start on it.
    let file = wrenway_core::configuration::export(b"SQLite format 3\0", None, PASSWORD);

    let (status, refused) = core.anonymous().install_bringing("nvme0n1", &file, PASSWORD, None).await;

    assert_eq!((status, refused["code"].as_str()), (422, Some("not_a_configuration")));
    assert_eq!(installs(&core), vec![], "the HAL was asked nothing");
}

#[tokio::test]
async fn upgrade_requires_an_installation_and_never_carries_the_sticks_setup() {
    let core = TestCore::running_live().await;
    core.mock.set_disks(vec![stick(), nvme()]);
    let upgrade = "/api/v1/system/upgrade";
    let (status, error) = core.post(upgrade, json!({"disk":"nvme0n1"})).await;
    assert_eq!((status, error["code"].as_str()), (422, Some("not_upgradeable")));
    assert!(installs(&core).is_empty());
    core.mock.set_disks(vec![stick(), Disk { upgradeable: true, ..nvme() }]);
    let (status, job) = core.post(upgrade, json!({"disk":"nvme0n1"})).await;
    assert_eq!(status, 202);
    job_until(&core, &job, |job| job["status"]["phase"] == "remove_stick").await;
    assert_eq!(installs(&core), vec![Call::Install { disk: "nvme0n1".into(), carry: None }]);
}
