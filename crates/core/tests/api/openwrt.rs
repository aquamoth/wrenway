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
/// gives the core, the switch and its id.
async fn an_openwrt() -> (TestCore, wrenway_fakes::openwrt::OpenWrt, String) {
    let mut core = TestCore::signed_in().await;
    let switch = core.openwrt("127.0.5.42", OPENWRT, 2).await;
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
    let (core, switch, id) = an_openwrt().await;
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

/// An OpenWrt at 192.168.1.1 on the box's port 2, as `an_openwrt` plugs one in, made other than a
/// fresh switch by `made`, and probed and asked what it is: gives the core.
async fn an_openwrt_made(made: impl FnOnce(&wrenway_fakes::openwrt::OpenWrt)) -> TestCore {
    let mut core = TestCore::signed_in().await;
    let device = core.openwrt("127.0.5.42", OPENWRT, 2).await;
    made(&device);
    core.mock.report(heard(&[(OPENWRT, 2)]));
    core.mock.report(Observation::presence(Presence::online(OPENWRT, None)));
    for _ in 0..400 {
        if device.log().iter().any(|l| l.starts_with("login")) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(device.log().iter().any(|l| l.starts_with("login")), "asked what it is: {:?}", device.log());
    // Whatever recognising it leads to has happened by now.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    core
}

/// Whether the infrastructure lists the OpenWrt.
async fn listed(core: &TestCore) -> bool {
    let (_, list) = core.get("/api/v1/infrastructure").await;
    list["items"].as_array().unwrap().iter().any(|i| i["status"]["hardware_address"] == OPENWRT)
}

#[tokio::test]
async fn one_whose_root_has_a_password_is_not_recorded() {
    // Anyone's OpenWrt at its default address, set up since: no switch to trust (#219 reconsiders
    // telling one reset by hand apart).
    let core = an_openwrt_made(|device| device.set_root_password("set-by-someone")).await;
    assert!(!listed(&core).await);
}

#[tokio::test]
async fn one_laid_out_as_a_router_is_not_recorded() {
    // An access point or a travel router on OpenWrt, at its default address.
    let core = an_openwrt_made(|device| device.lay_out_as_a_router()).await;
    assert!(!listed(&core).await);
}

#[tokio::test]
async fn one_that_shows_another_certificate_after_its_adoption_fails_its_check_and_is_sent_no_password() {
    let (core, switch, id) = an_openwrt().await;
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

/// An OpenWrt adopted, and checked: gives the core, the switch and its path.
async fn an_adopted_openwrt() -> (TestCore, wrenway_fakes::openwrt::OpenWrt, String) {
    let (core, switch, id) = an_openwrt().await;
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;
    (core, switch, path)
}

#[tokio::test]
async fn a_device_at_the_factory_address_with_an_adopted_switchs_hardware_address_isnt_offered_in_its_place() {
    let (mut core, switch, path) = an_adopted_openwrt().await;
    let kept = switch.password();

    let impostor = core.impostor("127.0.5.43", OPENWRT, 3).await;
    // Heard on another port: probed, recognised and read again a second later.
    core.mock.report(heard(&[(OPENWRT, 3)]));
    for _ in 0..200 {
        if impostor.log().len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(!impostor.log().is_empty(), "found at the factory address");
    // A reading after it was recognised.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let (_, item) = core.get(&path).await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted", "{item}");
    assert_eq!(item["status"]["adoptable"], false);
    let (status, refused) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_adoptable")), "{refused}");
    assert_eq!(switch.password(), kept, "the switch keeps the router's password");
}

#[tokio::test]
async fn an_adopted_switch_reset_to_its_first_boot_is_offered_again() {
    let (core, switch, path) = an_adopted_openwrt().await;

    // Back at its factory address, its lease no longer answers with the certificate kept for it.
    switch.factory_reset();
    core.mock.report(heard(&[(OPENWRT, 3)]));
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(item["status"]["adoptable"], true);
}
