//! The recovery: a device alone with the box soon after it booted regains access, before sign-in.
//! Whether it is open to the device asking, the recovery sign-in that moves it into Home, and the
//! factory reset without the password.

use jiff::SignedDuration;
use serde_json::json;
use wrenway_hal::{Heard, HeardAddress, Observation, PortSpeed, Upstream, mock::Call};

use crate::support::{Client, PASSWORD, TestCore, eventually};

const TABLET: &str = "02:00:00:00:00:01";

/// The box booted 30 seconds ago, and its HAL has heard `addresses`, each on port 2. Resolves once
/// the core has heard so: it reads the HAL's clock then, to know since when the HAL has listened.
async fn heard(core: &TestCore, addresses: &[&str]) {
    let addresses = addresses.iter().map(|a| HeardAddress::on_port(a.to_string(), 2)).collect();
    heard_these(core, addresses).await;
}

/// As [`heard`], with each of `addresses` on the box's own Wi-Fi.
async fn heard_on_wifi(core: &TestCore, addresses: &[&str]) {
    let addresses = addresses.iter().map(|a| HeardAddress::on_wifi(a.to_string())).collect();
    heard_these(core, addresses).await;
}

async fn heard_these(core: &TestCore, addresses: Vec<HeardAddress>) {
    core.mock.set_since_boot(SignedDuration::from_secs(30));
    let reads = || core.mock.calls().iter().filter(|c| **c == Call::Now).count();
    let before = reads();
    core.mock.report(Observation::heard(Heard { addresses, ..Heard::default() }));
    eventually("the core to read the HAL's clock for it", || reads() > before).await;
}

/// The tablet, with a lease at `127.0.2.1`, and a browser on it with no session.
async fn tablet(core: &TestCore) -> (serde_json::Value, Client) {
    let (device, _) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    (device, core.anonymous().from("127.0.2.1".parse().unwrap()))
}

async fn open(client: &Client) -> bool {
    recovery(client).await.0
}

/// Whether the recovery is open to the device `client` is on, and whether it says that device is on
/// the router's own Wi-Fi.
async fn recovery(client: &Client) -> (bool, bool) {
    let (status, recovery) = client.get("/api/v1/system/recovery").await;
    assert_eq!(status, 200, "{recovery}");
    (recovery["status"]["open"].as_bool().unwrap(), recovery["status"]["on_wifi"].as_bool().unwrap())
}

#[tokio::test]
async fn the_recovery_answers_before_sign_in_and_is_open_only_to_the_device_alone_once_the_box_listened_a_minute() {
    let core = TestCore::activated().await;
    let (_, tablet) = tablet(&core).await;
    let (_, laptop) = core.device_browser("02:00:00:00:00:02", "laptop", "127.0.2.2").await;
    heard(&core, &[TABLET]).await;
    assert!(!open(&tablet).await, "not before a minute of listening");

    core.mock.set_since_boot(SignedDuration::from_secs(90));

    assert_eq!(recovery(&tablet).await, (true, false), "open, to a device on a cable");
    assert!(!open(&core.anonymous().from("127.0.2.2".parse().unwrap())).await, "another device");
    assert!(!open(&laptop).await, "signed in or not");
    assert!(!open(&core.anonymous()).await, "a request from no device the appliance can tell");
    core.mock.set_since_boot(SignedDuration::from_secs(600));
    assert!(!open(&tablet).await, "ten minutes after boot");
}

#[tokio::test]
async fn signing_in_on_the_device_alone_moves_it_into_home_and_history_says_so() {
    let core = TestCore::activated().await;
    let (device, mut tablet) = tablet(&core).await;
    heard(&core, &[TABLET]).await;
    core.mock.set_since_boot(SignedDuration::from_secs(90));

    assert_eq!(tablet.sign_in(PASSWORD).await.0, 204);

    let (_, device) = core.get(&format!("/api/v1/devices/{}", device["id"].as_str().unwrap())).await;
    assert_eq!(device["spec"]["group"], "home");
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let newest = &revisions["items"][0]["status"];
    assert_eq!(newest["summary"], "Moved device \"tablet\" to Home, signing in on it alone with the router");
    assert_eq!(newest["made_by"]["account"], "root");
    assert_eq!(tablet.get("/api/v1/setup").await.0, 200, "it is signed in");
}

#[tokio::test]
async fn signing_in_on_a_device_that_is_not_alone_leaves_it_where_it_is() {
    let core = TestCore::activated().await;
    let (device, mut tablet) = tablet(&core).await;
    heard(&core, &[TABLET, "02:00:00:00:00:02"]).await;
    core.mock.set_since_boot(SignedDuration::from_secs(90));

    assert_eq!(tablet.sign_in(PASSWORD).await.0, 204);

    let (_, device) = core.get(&format!("/api/v1/devices/{}", device["id"].as_str().unwrap())).await;
    assert_eq!(device["spec"]["group"], "untrusted");
}

#[tokio::test]
async fn the_factory_reset_without_the_password_answers_before_sign_in_and_only_the_device_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;
    let (_, tablet) = tablet(&core).await;
    heard(&core, &[TABLET]).await;

    let (status, refused) = tablet.post("/api/v1/system/recovery/factory-reset", json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_alone")), "{refused}");
    assert!(!dir.path().join("factory-reset").exists(), "no factory reset is under way");

    core.mock.set_since_boot(SignedDuration::from_secs(90));
    let (status, _) = core.anonymous().post("/api/v1/system/recovery/factory-reset", json!({})).await;
    assert_eq!(status, 422, "from no device the appliance can tell");

    let answer = tablet.post("/api/v1/system/recovery/factory-reset", json!({})).await;
    assert_eq!(answer, (202, serde_json::Value::Null));
    assert!(dir.path().join("factory-reset").exists(), "the factory reset is under way, across a power cut too");
}

// ---- a box with one port, whose LAN is its own radio ----

const PHONE: &str = "02:00:00:00:00:05";

/// `port` runs at `speed_mbps` (`None`: it has no link), on a NIC that tells its speeds.
fn port_runs_at(port: u32, speed_mbps: Option<u32>) -> Observation {
    Observation::port_speed(PortSpeed { port, speed_mbps, advertised_mbps: vec![1000, 100, 10], partner_mbps: vec![] })
}

/// An activated appliance on a box with these `ports` and a radio that serves one network at a time,
/// as a bare Raspberry Pi's does, the modem in port 1, so that is the WAN: the household's Wi-Fi is
/// on its radio. The household Wi-Fi's name comes with it.
async fn activated_on_a_box_with_a_radio(ports: &[u32]) -> (TestCore, String) {
    let mut core = TestCore::on_box(|hal| {
        hal.set_ports(ports.to_vec());
        hal.set_radio(true, false);
    })
    .await;
    assert_eq!(core.client.save_password(PASSWORD).await.0, 201);
    core.report_upstream(1, true);
    core.get_until("/api/v1/wans/1", |wan| wan["spec"]["port"] == 1).await;
    let (status, revision) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201, "activating: {revision}");
    let name = core.get("/api/v1/wifi").await.1["spec"]["name"].as_str().unwrap().to_string();
    eventually("the household's Wi-Fi on the radio", || core.mock.wifi() == Some(Some(name.clone()))).await;
    (core, name)
}

/// The cable is out of port 1, which tells it has no link, and the box booted 30 seconds ago, as its
/// clock tells the core, with only the phone heard, on its own Wi-Fi: the phone's device, and a
/// browser on it with no session.
async fn phone_alone_with_nothing_in_port_1(core: &TestCore) -> (serde_json::Value, Client) {
    core.mock.set_since_boot(SignedDuration::from_secs(30));
    core.mock.jump_to("2030-01-01T00:00:30Z".parse().unwrap());
    core.mock.report(Observation::upstream(Upstream { port: 1, lease: None, listened: false }));
    core.mock.report(port_runs_at(1, None));
    heard_on_wifi(core, &[PHONE]).await;
    let (device, _) = core.device_browser(PHONE, "phone", "127.0.2.5").await;
    (device, core.anonymous().from("127.0.2.5".parse().unwrap()))
}

#[tokio::test]
async fn a_box_with_one_port_started_with_nothing_in_it_brings_its_setup_wifi_back_and_the_phone_alone_on_it_regains_access()
 {
    let (core, household) = activated_on_a_box_with_a_radio(&[1]).await;
    let (device, mut phone) = phone_alone_with_nothing_in_port_1(&core).await;
    eventually("the setup Wi-Fi in place of the household's", || core.mock.wifi() == Some(None)).await;
    assert_eq!(recovery(&phone).await, (false, false), "not before a minute of listening");

    core.mock.set_since_boot(SignedDuration::from_secs(90));

    assert_eq!(recovery(&phone).await, (true, true), "open, to a device on the Wi-Fi");
    assert_eq!(phone.sign_in(PASSWORD).await.0, 204);
    let (_, device) = core.get(&format!("/api/v1/devices/{}", device["id"].as_str().unwrap())).await;
    assert_eq!(device["spec"]["group"], "home");
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let newest = &revisions["items"][0]["status"]["summary"];
    assert_eq!(newest, "Moved device \"phone\" to Home, signing in on it alone with the router");

    // The internet cable goes back in: the household's Wi-Fi is back, and the recovery is closed.
    core.mock.report(port_runs_at(1, Some(1000)));
    eventually("the household's Wi-Fi back on the radio", || core.mock.wifi() == Some(Some(household.clone()))).await;
    assert!(!open(&phone).await);
    let (status, refused) = phone.post("/api/v1/system/recovery/factory-reset", json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_alone")), "{refused}");
}

#[tokio::test]
async fn the_phone_alone_on_the_setup_wifi_may_factory_reset_the_box_with_one_port_without_the_password() {
    let (core, _) = activated_on_a_box_with_a_radio(&[1]).await;
    let (_, phone) = phone_alone_with_nothing_in_port_1(&core).await;
    let (status, refused) = phone.post("/api/v1/system/recovery/factory-reset", json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_alone")), "not before a minute: {refused}");

    core.mock.set_since_boot(SignedDuration::from_secs(90));

    let answer = phone.post("/api/v1/system/recovery/factory-reset", json!({})).await;
    assert_eq!(answer, (202, serde_json::Value::Null));
}

#[tokio::test]
async fn a_box_with_several_ports_and_a_radio_admits_nobody_on_its_wifi_and_recovers_on_a_cable_as_before() {
    let (core, household) = activated_on_a_box_with_a_radio(&[1, 2, 3, 4]).await;
    for port in 1..=4 {
        core.mock.report(port_runs_at(port, None));
    }
    let (_, phone) = phone_alone_with_nothing_in_port_1(&core).await;
    core.mock.set_since_boot(SignedDuration::from_secs(90));

    assert!(!open(&phone).await, "alone, but on the Wi-Fi");
    assert_eq!(core.mock.wifi(), Some(Some(household)), "never the setup Wi-Fi again");

    // The same box heard one device alone on a cable instead: as before.
    let (core, _) = activated_on_a_box_with_a_radio(&[1, 2, 3, 4]).await;
    core.mock.report(Observation::upstream(Upstream { port: 1, lease: None, listened: false }));
    let (_, tablet) = tablet(&core).await;
    heard(&core, &[TABLET]).await;
    core.mock.set_since_boot(SignedDuration::from_secs(90));

    assert!(open(&tablet).await);
}
