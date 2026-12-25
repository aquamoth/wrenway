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
pub async fn until(core: &TestCore, path: &str, check: impl Fn(&Value) -> bool) -> Value {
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
pub async fn adopt(core: &TestCore, id: &str) -> Value {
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

    until(&core, &path, |i| i["status"]["adoption"]["guarded_uplink"] == 4).await;
    switch.set_running("firewall", "wrenway", "enabled", json!("0"));
    // Checked again, over its lease and the kept certificate, the plan's verdict over a fresh reading.
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!(switch.running("firewall", "wrenway", "enabled"), Some(json!("1")));
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("passed")), "{checked}");
}

#[tokio::test]
async fn one_on_a_release_its_driver_doesnt_list_is_offered_and_adopted_as_any_other() {
    let core = an_openwrt_made(|switch| switch.set_version("99.12.7")).await;
    let list = until(&core, "/api/v1/infrastructure", |l| {
        l["items"].as_array().unwrap().iter().any(|i| i["status"]["adoption"]["state"] == "offered")
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == OPENWRT).unwrap();
    assert_eq!(item["status"]["adoption"]["firmware"], "99.12.7 (r1-abc)");
    assert_eq!(item["status"]["adoption"]["untested"], Value::Null, "{item}");
    let job = adopt(&core, item["id"].as_str().unwrap()).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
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
pub(crate) async fn an_openwrt_made(made: impl FnOnce(&wrenway_fakes::openwrt::OpenWrt)) -> TestCore {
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
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done");
    assert_eq!(
        job["status"]["steps"].as_array().unwrap().len(),
        8,
        "OpenWrt has no SNMP step: {:?}",
        job["status"]["steps"]
    );
    until(&core, &path, |i| i["status"]["check"] == "passed").await;

    // Replaced, or reset and set up by someone else, at the same address.
    switch.new_certificate();
    // A reading that reached it before then may still sign in, under the key it had.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let before = switch.log().len();
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("failed")), "{checked}");
    assert_eq!(checked["status"]["check_failure"]["reason"], "pin");
    assert_eq!(
        checked["status"]["check_failure"]["why"],
        "It shows a different identity key than the device that was adopted: replaced or reset?"
    );

    // Read as one never adopted from then on (#314), with OpenWrt's first-boot password alone: set up
    // by someone, it is to be reset first.
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "needs_factory_reset").await;
    assert_eq!(item["status"]["adoption"]["why"], "It isn't at its first-boot settings: root has a password.");
    let after = &switch.log()[before..];
    assert!(!after.iter().any(|l| l == "login taken"), "the password kept for it never reached it: {after:?}");
}

/// An OpenWrt adopted, and checked: gives the core, the switch and its path.
pub async fn an_adopted_openwrt() -> (TestCore, wrenway_fakes::openwrt::OpenWrt, String) {
    let (core, switch, id) = an_openwrt().await;
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;
    (core, switch, path)
}

#[tokio::test]
async fn the_guard_follows_the_cable_when_both_ends_move() {
    let (core, switch, path) = an_adopted_openwrt().await;
    until(&core, &path, |i| i["status"]["adoption"]["guarded_uplink"] == 4).await;
    switch.set_uplink(Some(2));
    core.mock.report(heard(&[(OPENWRT, 3)]));
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!(status, 200, "{checked}");
    until(&core, &path, |i| i["status"]["adoption"]["guarded_uplink"] == 2).await;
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

/// The second switch of a chain, behind the first's lan2.
const SECOND: &str = "02:00:00:00:00:43";
const LAPTOP: &str = "02:00:00:00:00:01";
const DESKTOP: &str = "02:00:00:00:00:02";

/// Two OpenWrt switches at their first boot chained on the box's port 2 (#221), as the lab cables
/// them: the first's lan4 in the box, the second's lan4 in the first's lan2, a laptop in the first's
/// lan1 and a desktop in the second's lan1, each with a lease. Everything is heard on the box's port
/// 2 alone. Gives the core, both switches and their ids.
pub async fn a_chain() -> (TestCore, wrenway_fakes::openwrt::OpenWrt, wrenway_fakes::openwrt::OpenWrt, String, String) {
    let mut core = TestCore::signed_in().await;
    let first = core.openwrt("127.0.5.42", OPENWRT, 2).await;
    let second = core.openwrt("127.0.5.43", SECOND, 2).await;
    second.plug_into(&first, 2);
    // Its lease, once adopted, is behind the first's lan2 too.
    core.behind_openwrt("127.0.5.43", SECOND, &first, 2);
    core.behind_openwrt("192.0.2.11", LAPTOP, &first, 1);
    core.behind_openwrt("192.0.2.12", DESKTOP, &second, 1);
    core.report_lease_at(LAPTOP, "laptop", "192.0.2.11").await;
    core.report_lease_at(DESKTOP, "desktop", "192.0.2.12").await;
    core.mock.report(heard(&[(OPENWRT, 2), (SECOND, 2), (LAPTOP, 2), (DESKTOP, 2)]));
    for (mac, at) in [(OPENWRT, None), (SECOND, None), (LAPTOP, Some("192.0.2.11")), (DESKTOP, Some("192.0.2.12"))] {
        core.mock.report(Observation::presence(Presence::online(mac, at.map(String::from))));
    }
    let list = until(&core, "/api/v1/infrastructure", |l| {
        let items = l["items"].as_array().unwrap();
        [OPENWRT, SECOND].iter().all(|mac| items.iter().any(|i| i["status"]["hardware_address"] == *mac))
    })
    .await;
    let id = |mac: &str| {
        let items = list["items"].as_array().unwrap();
        items.iter().find(|i| i["status"]["hardware_address"] == mac).unwrap()["id"].as_str().unwrap().to_string()
    };
    let (first_id, second_id) = (id(OPENWRT), id(SECOND));
    (core, first, second, first_id, second_id)
}

/// Whether the map is as cabled: the first switch on the box's port 2 by its lan4, the second
/// behind its lan2 by its lan4, the laptop on the first's lan1, the desktop on the second's lan1.
fn as_cabled(links: &Value, devices: &Value, first: &str, second: &str) -> bool {
    let end = |item: &str, port: u32| json!({ "item": item, "port": port });
    let linked = |near: Value, far: Value| {
        links["items"].as_array().unwrap().iter().any(|l| l["status"]["ends"] == json!([near, far]))
    };
    let on =
        |mac: &str, item: &str, port: u32| {
            devices["items"].as_array().unwrap().iter().any(|d| {
                d["status"]["hardware_addresses"][0] == mac && d["status"]["attachment_point"] == end(item, port)
            })
        };
    linked(end("appliance", 2), end(first, 4))
        && linked(end(first, 2), end(second, 4))
        && on(LAPTOP, first, 1)
        && on(DESKTOP, second, 1)
}

/// The links and the devices, once the map is as cabled, within 20 seconds.
async fn until_as_cabled(core: &TestCore, first: &str, second: &str) {
    for _ in 0..400 {
        let ((_, links), (_, devices)) = (core.get("/api/v1/links").await, core.get("/api/v1/devices").await);
        if as_cabled(&links, &devices, first, second) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the map isn't as cabled: {}\n{}", core.get("/api/v1/links").await.1, core.get("/api/v1/devices").await.1);
}

#[tokio::test]
async fn a_chain_of_fresh_openwrt_switches_is_mapped_as_cabled_before_anything_is_adopted() {
    let (core, _first, _second, first, second) = a_chain().await;
    until_as_cabled(&core, &first, &second).await;
}

#[tokio::test]
async fn in_a_chain_the_switch_farther_out_is_refused_until_the_nearer_one_is_adopted() {
    let (core, first_switch, second_switch, first, second) = a_chain().await;
    until_as_cabled(&core, &first, &second).await;
    let first_path = format!("/api/v1/infrastructure/{first}");
    let second_path = format!("/api/v1/infrastructure/{second}");
    let item = until(&core, &first_path, |i| i["status"]["adoption"]["state"] == "offered").await;
    let name = item["spec"]["name"].as_str().unwrap().to_string();
    let (_, waiting) = core.get(&second_path).await;
    assert_eq!(waiting["status"]["adoption"]["state"], "after_another", "{waiting}");
    assert_eq!(waiting["status"]["adoption"]["why"], format!("Adopt {name} first."));
    assert_eq!(waiting["status"]["adoptable"], false);
    let (status, refused) = core.post(&format!("{second_path}/adopt"), json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("out_of_order")), "{refused}");
    assert_eq!(refused["message"], format!("Adopt {name} first."), "{refused}");
    assert_eq!(second_switch.password(), None, "nothing reached it");

    // The nearer first: the second is offered once it passed its check, and the map stays as cabled.
    assert_eq!(adopt(&core, &first).await["status"]["state"], "done");
    until(&core, &first_path, |i| i["status"]["check"] == "passed").await;
    let ports: Vec<_> =
        first_switch.running("network", "lan_vlan", "ports").map(|p| p.to_string()).into_iter().collect();
    assert!(ports.iter().any(|p| p.contains("lan2:u*")), "its lan2 carries the LAN untagged to the second: {ports:?}");
    let item = until(&core, &second_path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(item["status"]["adoptable"], true);
    until_as_cabled(&core, &first, &second).await;

    assert_eq!(adopt(&core, &second).await["status"]["state"], "done");
    until(&core, &second_path, |i| i["status"]["check"] == "passed").await;
    until_as_cabled(&core, &first, &second).await;
}

// ---- an adopted switch follows the plan (#259) ----

const ATTIC_AP: &str = "02:00:00:00:00:44";

#[tokio::test]
async fn an_access_point_plugged_in_behind_an_adopted_openwrt_gets_a_trunk_there_from_the_router_itself() {
    let (mut core, switch, path) = an_adopted_openwrt().await;
    let tagged = |port: &str| {
        let ports = switch.running("network", &format!("wrenway_vlan{INFRASTRUCTURE_VLAN}"), "ports");
        ports.is_some_and(|p| p.as_array().unwrap().iter().any(|p| p == &json!(format!("{port}:t"))))
    };
    assert!(!tagged("lan1"));

    // An access point on its lan1.
    core.answering("127.0.5.44", crate::support::Kind::AccessPoint, ATTIC_AP, "attic-ap", "Example AP-2").await;
    core.behind_openwrt("127.0.5.44", ATTIC_AP, &switch, 1);
    core.mock.report(heard(&[(OPENWRT, 2), (ATTIC_AP, 2)]));
    core.mock.report(Observation::presence(Presence::online(ATTIC_AP, Some("127.0.5.44".into()))));

    let item = until(&core, &path, |i| {
        let port = i["status"]["ports"].as_array().unwrap().iter().find(|p| p["port"] == 1).cloned();
        port.is_some_and(|p| p["role"] == "trunk") && i["status"]["adoption"]["ports"]["updating"] == false
    })
    .await;
    assert_eq!(item["status"]["adoption"]["ports"]["failure"], Value::Null, "{item}");
    assert!(tagged("lan1"), "{:?}", switch.running("network", "wrenway_vlan99", "ports"));
    assert!(!switch.pending(), "confirmed once it answered again");
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, checked["status"]["check"].as_str()), (200, Some("passed")), "{checked}");
}

// ---- its forwarding table (#214) ----

const TABLET: &str = "02:00:00:00:00:01";

/// Until the switch has OpenWrt's packages for its forwarding table and its guard installed,
/// checking it meanwhile so that it is read again: within 20 seconds.
async fn until_installed(core: &TestCore, switch: &wrenway_fakes::openwrt::OpenWrt, path: &str) {
    let wanted: std::collections::BTreeSet<String> = wrenway_driver_openwrt::table::READER
        .iter()
        .map(|(p, _)| p.to_string())
        .chain(["kmod-nft-bridge".into()])
        .collect();
    for _ in 0..40 {
        if switch.packages() == wanted {
            return;
        }
        core.post(&format!("{path}/check"), json!({})).await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("never installed: {:?}\n{:?}", switch.packages(), switch.log());
}

/// The tablet online at `127.0.5.50` on the box's port 2, behind the switch.
fn a_tablet_behind(core: &TestCore) {
    core.mock.report(heard(&[(OPENWRT, 2), (TABLET, 2)]));
    core.mock.report(Observation::presence(Presence::online(TABLET, Some("127.0.5.50".into()))));
}

/// Until the tablet hangs off `item`'s port `port`, checking the switch meanwhile: the tablet.
async fn until_tablet_on(core: &TestCore, path: &str, item: &str, port: u32) -> Value {
    for _ in 0..80 {
        let (_, devices) = core.get("/api/v1/devices").await;
        let tablet =
            devices["items"].as_array().unwrap().iter().find(|d| d["status"]["hardware_addresses"][0] == TABLET);
        if let Some(tablet) =
            tablet.filter(|t| t["status"]["attachment_point"] == json!({ "item": item, "port": port }))
        {
            return tablet.clone();
        }
        core.post(&format!("{path}/check"), json!({})).await;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("the tablet isn't on {item}'s port {port}: {}", core.get("/api/v1/devices").await.1);
}

#[tokio::test]
async fn an_adopted_openwrt_gets_its_forwarding_table_read_and_a_tablet_behind_it_is_placed_by_it_without_a_burst() {
    let (core, switch, path) = an_adopted_openwrt().await;
    let id = path.rsplit('/').next().unwrap().to_string();
    until_installed(&core, &switch, &path).await;
    assert!(switch.log().iter().any(|l| l == "package-manager-call update"), "{:?}", switch.log());

    // Learned on its lan1, where no burst toward it crosses the switch: `behind_openwrt` isn't told.
    switch.learn(TABLET, 1);
    a_tablet_behind(&core);
    until_tablet_on(&core, &path, &id, 1).await;
    assert!(switch.log().iter().any(|l| l == "luci command wrenway_fdb"), "{:?}", switch.log());
    assert_eq!(
        switch.running("luci", "wrenway_fdb", "command"),
        Some(json!(wrenway_driver_openwrt::table::LINE)),
        "kept for LuCI's Custom Commands"
    );

    // It moves to its lan3: the table tells it at the next reading.
    switch.learn(TABLET, 3);
    until_tablet_on(&core, &path, &id, 3).await;
}

#[tokio::test]
async fn a_firmware_upgrade_wipes_its_packages_and_the_next_reading_installs_them_again() {
    let (core, switch, path) = an_adopted_openwrt().await;
    until_installed(&core, &switch, &path).await;
    until(&core, &path, |i| i["status"]["adoption"]["guarded_uplink"] == 4).await;
    switch.upgrade_firmware();
    assert!(switch.packages().is_empty());
    until_installed(&core, &switch, &path).await;
}

#[tokio::test]
async fn with_no_feed_its_packages_arent_installed_and_bursts_still_place_a_tablet_behind_it() {
    let (core, switch, id) = an_openwrt().await;
    switch.fail_at(wrenway_fakes::openwrt::Fault::NoFeed);
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    core.behind_openwrt("127.0.5.50", TABLET, &switch, 1);
    a_tablet_behind(&core);
    until_tablet_on(&core, &path, &id, 1).await;
    assert!(switch.log().iter().any(|l| l == "package-manager-call update"), "tried: {:?}", switch.log());
    assert!(switch.packages().is_empty());
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, checked["status"]["check"].as_str()), (200, Some("passed")), "a missing reader fails nothing");
}

#[tokio::test]
async fn a_wifi_router_is_named_and_its_five_ports_follow_the_plan_after_adoption() {
    let core = an_openwrt_made(|device| device.lay_out_as_wifi_router()).await;
    let list = until(&core, "/api/v1/infrastructure", |l| {
        l["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["status"]["hardware_address"] == OPENWRT && i["status"]["adoption"]["state"] == "offered")
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == OPENWRT).unwrap();
    assert_eq!(item["spec"]["name"], "Router 00:42");
    assert_eq!(item["status"]["model"], "OpenWrt router");
    let roles: Vec<_> = item["status"]["ports"].as_array().unwrap().iter().map(|p| p["role"].clone()).collect();
    assert_eq!(roles, ["untagged", "untagged", "untagged", "trunk", "untagged"]);
    let id = item["id"].as_str().unwrap();
    let mut live = core.live().await;
    live.subscribe("anomalies").await;
    let factory = live.next().await;
    let warning = format!("vlan_settings:{id}:5");
    assert!(factory["items"].as_array().unwrap().iter().any(|a| a["id"] == warning), "{factory}");
    let job = adopt(&core, id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    until(&core, &format!("/api/v1/infrastructure/{id}"), |i| i["status"]["adoption"]["guarded_uplink"] == 4).await;
    // The sheet stays open through adoption. Its live warnings must clear without reloading.
    while live.next().await["items"] != json!([]) {}
}
