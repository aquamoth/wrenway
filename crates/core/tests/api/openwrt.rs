//! An OpenWrt switch at its first boot (#213, #214): found at its factory address through the HAL,
//! offered, adopted by `POST /api/v1/infrastructure/{id}/adopt`, and checked over ubus, here a fake
//! one on the computer's loopback, which the mock HAL relays to.

use serde_json::{Value, json};
use wrenway_hal::{Observation, Presence};

use crate::{
    links::heard,
    support::{INFRASTRUCTURE_VLAN, TestCore},
};

const OPENWRT: &str = "02:00:00:00:00:42";

/// An OpenWrt switch at its first boot on the box's port 2, its lan4 the uplink, served at
/// `127.0.5.42`, heard there (it sends nothing of its own, but answers the HAL's probe) and found:
/// gives the core, the switch and its id. `password`: its root has one already.
async fn an_openwrt(password: Option<&str>) -> (TestCore, wrenway_fakes::openwrt::OpenWrt, String) {
    let mut core = TestCore::signed_in().await;
    let switch = core.openwrt("127.0.5.42", OPENWRT, 2).await;
    if let Some(password) = password {
        switch.set_root_password(password);
    }
    core.mock.report(heard(&[(OPENWRT, 2)]));
    core.mock.report(Observation::presence(Presence::online(OPENWRT, None)));
    let list = core
        .get_until("/api/v1/infrastructure", |l| {
            l["items"].as_array().unwrap().iter().any(|i| i["status"]["hardware_address"] == OPENWRT)
        })
        .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == OPENWRT).unwrap();
    (core, switch, item["id"].as_str().unwrap().to_string())
}

/// `GET path` again and again, for up to 20 seconds, until its answer passes `check`.
async fn until(core: &TestCore, path: &str, check: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..400 {
        let (_, answer) = core.get(path).await;
        if check(&answer) {
            return answer;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{path} never answered as expected: {}", core.get(path).await.1);
}

/// Adopts `id` and waits for its job's end: the job.
async fn adopt(core: &TestCore, id: &str) -> Value {
    let (status, job) = core.post(&format!("/api/v1/infrastructure/{id}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    until(core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running").await
}

#[tokio::test]
async fn a_fresh_openwrt_is_found_at_its_factory_address_offered_adopted_and_then_passes_its_check() {
    let (core, switch, id) = an_openwrt(None).await;
    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(item["spec"]["kind"], "switch");
    assert_eq!(item["spec"]["trusted"], true, "by its cable");
    assert_eq!(item["status"]["model"], "OpenWrt");
    assert_eq!(item["status"]["ip_address"], Value::Null, "at no LAN address");
    assert_eq!(item["status"]["adoptable"], true);
    assert_eq!(item["status"]["adoption"]["firmware"], "25.12.6 (r33311-981c978eff)");
    assert_eq!(item["status"]["adoption"]["user"], "root");
    let roles: Vec<_> = item["status"]["ports"].as_array().unwrap().iter().map(|p| p["role"].clone()).collect();
    assert_eq!(roles, ["untagged", "untagged", "untagged", "trunk"], "lan4 by the burst: {item}");

    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    assert_eq!(switch.running("network", "lan", "device"), Some(json!(format!("switch.{INFRASTRUCTURE_VLAN}"))));
    assert!(!switch.pending(), "saved");

    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(item["status"]["ip_address"], "127.0.5.42", "at its lease");
    let (_, kept) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(Some(kept["admin_password"].clone()), switch.password().map(Value::from), "root's, kept");

    // Checked again, over its lease and the kept certificate, the plan's verdict over a fresh reading.
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("passed")), "{checked}");
}

#[tokio::test]
async fn one_heard_by_its_frames_alone_is_found_at_once_not_at_the_next_reading() {
    // As the Debian HAL hears one just plugged in: by its frames on the port, never online, since
    // it asks for no address. The engine probed already as it started, and next probes in minutes.
    let mut core = TestCore::signed_in().await;
    core.openwrt("127.0.5.42", OPENWRT, 2).await;
    core.mock.report(heard(&[(OPENWRT, 2)]));
    let list = until(&core, "/api/v1/infrastructure", |l| {
        l["items"].as_array().unwrap().iter().any(|i| i["status"]["hardware_address"] == OPENWRT)
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == OPENWRT).unwrap();
    assert_eq!(item["status"]["model"], "OpenWrt");
}

#[tokio::test]
async fn one_whose_root_has_a_password_is_found_and_needs_a_factory_reset() {
    let (core, switch, id) = an_openwrt(Some("set-by-someone")).await;
    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "needs_factory_reset").await;
    assert_eq!(item["status"]["model"], "OpenWrt");
    assert_eq!(item["status"]["adoptable"], false);

    let (status, refused) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_adoptable")), "{refused}");
    assert_eq!(switch.password().as_deref(), Some("set-by-someone"), "nothing changed on it");
}

#[tokio::test]
async fn one_that_shows_another_certificate_after_its_adoption_fails_its_check_and_is_sent_no_password() {
    let (core, switch, id) = an_openwrt(None).await;
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;

    // Replaced, or reset and set up by someone else, at the same address.
    switch.new_certificate();
    // A reading that reached it before then may still sign in, under the certificate it had.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let before = switch.log();
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("failed")), "{checked}");
    assert_eq!(checked["status"]["check_failure"]["reason"], "certificate");
    assert_eq!(
        checked["status"]["check_failure"]["why"],
        "It shows another certificate than the switch that was adopted: replaced or reset?"
    );
    assert_eq!(switch.log(), before, "no sign-in reached it");
}
