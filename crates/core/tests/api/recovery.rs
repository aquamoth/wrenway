//! The recovery: a device alone with the box soon after it booted regains access, before sign-in.
//! Whether it is open to the device asking, the recovery sign-in that moves it into Home, and the
//! factory reset without the password.

use jiff::SignedDuration;
use serde_json::json;
use wrenway_hal::{Heard, HeardAddress, Observation, mock::Call};

use crate::support::{Client, PASSWORD, TestCore, eventually};

const TABLET: &str = "02:00:00:00:00:01";

/// The box booted 30 seconds ago, and its HAL has heard `addresses`, each on port 2. Resolves once
/// the core has heard so: it reads the HAL's clock then, to know since when the HAL has listened.
async fn heard(core: &TestCore, addresses: &[&str]) {
    core.mock.set_since_boot(SignedDuration::from_secs(30));
    let reads = || core.mock.calls().iter().filter(|c| **c == Call::Now).count();
    let before = reads();
    let addresses = addresses.iter().map(|a| HeardAddress { hardware_address: a.to_string(), port: 2 }).collect();
    core.mock.report(Observation::heard(Heard { addresses }));
    eventually("the core to read the HAL's clock for it", || reads() > before).await;
}

/// The tablet, with a lease at `127.0.2.1`, and a browser on it with no session.
async fn tablet(core: &TestCore) -> (serde_json::Value, Client) {
    let (device, _) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    (device, core.anonymous().from("127.0.2.1".parse().unwrap()))
}

async fn open(client: &Client) -> bool {
    let (status, recovery) = client.get("/api/v1/system/recovery").await;
    assert_eq!(status, 200, "{recovery}");
    recovery["status"]["open"].as_bool().unwrap()
}

#[tokio::test]
async fn the_recovery_answers_before_sign_in_and_is_open_only_to_the_device_alone_once_the_box_listened_a_minute() {
    let core = TestCore::activated().await;
    let (_, tablet) = tablet(&core).await;
    let (_, laptop) = core.device_browser("02:00:00:00:00:02", "laptop", "127.0.2.2").await;
    heard(&core, &[TABLET]).await;
    assert!(!open(&tablet).await, "not before a minute of listening");

    core.mock.set_since_boot(SignedDuration::from_secs(90));

    assert!(open(&tablet).await);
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
