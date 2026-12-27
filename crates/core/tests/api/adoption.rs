//! `POST /api/v1/infrastructure/{id}/adopt` (#205): the router sets up a factory-fresh GS1900 itself,
//! here a fake one on the computer's loopback, over SNMP and its web UI.

use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use crate::{
    links::{THE_APPLIANCE, heard, switch_port},
    support::{INFRASTRUCTURE_VLAN, TestCore},
};

const GS1900: &str = "02:00:00:00:00:41";

/// A GS1900 at `127.0.5.41`, as it comes or (`set_up`) with another community too, on the box's port 4, its port 10 the uplink, heard and found: gives the
/// core, the switch and its id.
async fn a_gs1900(set_up: bool) -> (TestCore, wrenway_fakes::gs1900::Gs1900, String) {
    let mut core = TestCore::signed_in().await;
    let mut ports: Vec<_> = (1..=9).map(|_| switch_port(None, &[], None)).collect();
    ports.push(switch_port(Some(1000), &[THE_APPLIANCE], None));
    let switch = core.gs1900("127.0.5.41", GS1900, &ports).await;
    if set_up {
        let communities = [("public", wrenway_snmp::Access::ReadWrite), ("another", wrenway_snmp::Access::ReadOnly)];
        switch.agent().communities(communities);
    }
    core.mock.report(heard(&[(GS1900, 4)]));
    core.heard_answering().await;
    let (_, list) = core.get("/api/v1/infrastructure").await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == GS1900).unwrap();
    let id = item["id"].as_str().unwrap().to_string();
    (core, switch, id)
}

/// `GET path` again and again, for up to 20 seconds, until its answer passes `check`.
async fn until(core: &TestCore, path: &str, check: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..400 {
        let (_, answer) = core.get(path).await;
        if check(&answer) {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{path} never answered as expected: {}", core.get(path).await.1);
}

#[tokio::test]
async fn a_factory_gs1900_is_offered_adopted_by_a_job_and_then_passes_its_check() {
    let (core, switch, id) = a_gs1900(false).await;
    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(item["status"]["adoptable"], true);
    assert_eq!(item["status"]["adoption"]["firmware"], wrenway_fakes::gs1900::TESTED_FIRMWARE);

    let (status, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    assert_eq!((job["status"]["kind"].as_str(), job["status"]["item"].as_str()), (Some("adopt"), Some(id.as_str())));
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    assert_eq!(job["status"]["progress"], json!({ "done": 9, "total": 9 }));

    let saved = switch.saved();
    assert_eq!((saved.management_vlan, saved.dhcp), (INFRASTRUCTURE_VLAN, true));
    assert_eq!(saved.communities.len(), 1, "the router's community alone");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(item["status"]["adoption"]["guard_unavailable"], true);
    // Its admin password is in no status, only handed out alone, and never cached.
    assert_eq!(item["status"]["adoption"].get("admin_password"), None, "{item}");
    let response = core.client.request(Method::GET, &format!("{path}/admin-password")).send().await.unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body, json!({ "admin_password": saved.password }));
    assert_eq!(item["status"]["adoptable"], false);
}

#[tokio::test]
async fn a_gs1900_on_firmware_its_driver_doesnt_list_is_offered_and_adopted_as_any_other() {
    let (core, switch, id) = a_gs1900(false).await;
    let firmware = "V2.90(AAZI.99) | 01/02/2030";
    switch.agent().set_value(
        wrenway_snmp::Oid::new(wrenway_snmp::mib::ZYXEL_SYS_SW_VERSION_STRING),
        wrenway_snmp::Value::text(firmware),
    );
    let path = format!("/api/v1/infrastructure/{id}");
    // Trigger a fresh read by checking (or waiting for read_soon from check).
    let _ = core.post(&format!("{path}/check"), json!({})).await;
    let item = until(&core, &path, |i| i["status"]["adoption"]["firmware"] == firmware).await;
    assert_eq!(item["status"]["adoption"]["state"], "offered");
    assert_eq!(item["status"]["adoptable"], true);

    let (status, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
}

#[tokio::test]
async fn one_set_up_already_needs_a_factory_reset_and_adopting_it_is_refused() {
    let (core, switch, id) = a_gs1900(true).await;
    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "needs_factory_reset").await;
    assert!(item["status"]["adoption"]["why"].as_str().unwrap().contains("it has another SNMP community"), "{item}");

    let (status, refused) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_adoptable")), "{refused}");
    let (status, refused) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!((status, refused["code"].as_str()), (404, Some("not_adopted")), "no password kept for it: {refused}");
    let (status, refused) = core.patch(&path, json!({ "spec": { "adopted": false } })).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_adopted")), "nothing to un-adopt: {refused}");
    assert!(switch.log().is_empty(), "nothing tried on it: {:?}", switch.log());
}

#[tokio::test]
async fn a_switch_reset_to_its_factory_settings_is_offered_as_soon_as_it_asks_again_for_its_address() {
    let (core, switch, id) = a_gs1900(true).await;
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["state"] == "needs_factory_reset").await;

    // The owner resets it; it starts again and asks for its address, long before the next reading of
    // them all (`READ_EVERY`, two minutes): it is read at once (#211).
    switch.agent().communities([("public", wrenway_snmp::Access::ReadWrite)]);
    core.mock.report(wrenway_hal::Observation::lease(wrenway_hal::Lease {
        hardware_address: GS1900.into(),
        ip_address: "127.0.5.41".into(),
        hostname: None,
        granted: Some(wrenway_hal::Time("2030-01-07T12:00:00Z".parse().unwrap())),
        asked_again: true,
        client: None,
    }));
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] != "needs_factory_reset").await;
    assert_eq!(item["status"]["adoption"]["state"], "offered", "{item}");
}

#[tokio::test]
async fn a_switch_heard_on_a_port_by_its_lldp_is_on_the_map_at_no_address_and_needs_a_factory_reset_once_heard_tagged()
{
    let core = TestCore::signed_in().await;
    core.mock.report(heard(&[(GS1900, 2)]));
    core.mock.report(wrenway_hal::Observation::lldp(wrenway_hal::LldpNeighbours {
        neighbours: vec![wrenway_hal::LldpNeighbour {
            port: 2,
            hardware_address: GS1900.into(),
            chassis_id: GS1900.into(),
            port_id: "10".into(),
            system_name: None,
            system_description: None,
            management_address: None,
            capabilities: None,
            med_endpoint: false,
        }],
    }));

    let list = core
        .get_until("/api/v1/infrastructure", |l| {
            l["items"].as_array().unwrap().iter().any(|i| i["status"]["hardware_address"] == GS1900)
        })
        .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == GS1900).unwrap();
    assert_eq!(item["spec"]["kind"], "switch");
    assert_eq!(item["spec"]["trusted"], true);
    assert_eq!(item["status"]["ip_address"], Value::Null);
    assert_eq!(item["status"]["online"], true);
    // By its LLDP alone it may be at its factory settings, with no lease yet: nothing said.
    assert_eq!(item["status"]["adoption"], Value::Null, "{item}");
    assert_eq!(item["status"]["adoptable"], false);
    let (_, links) = core.get("/api/v1/links").await;
    let ends: Vec<_> = links["items"].as_array().unwrap().iter().map(|l| l["status"]["ends"].clone()).collect();
    assert_eq!(
        ends,
        [json!([{ "item": "appliance", "port": 2 }, { "item": item["id"], "port": null }])],
        "the router's port 2 leads to it"
    );

    let (status, refused) =
        core.post(&format!("/api/v1/infrastructure/{}/adopt", item["id"].as_str().unwrap()), json!({})).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("not_adoptable")), "{refused}");

    // Tagged on a VLAN its port doesn't carry, as no switch at its factory settings sends: reset it.
    core.mock.report(wrenway_hal::Observation::dropped_vlans(wrenway_hal::DroppedVlans {
        dropped: vec![wrenway_hal::DroppedVlan { port: 2, vlan: 4000, hardware_address: GS1900.into() }],
    }));
    let path = format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap());
    until(&core, &path, |i| i["status"]["adoption"]["state"] == "needs_factory_reset").await;
}

const NETGEAR: &str = "02:00:00:00:00:48";

#[tokio::test]
async fn a_gs108t_sharing_a_port_with_an_unreadable_gs1900_waits_for_its_wiring() {
    use wrenway_hal::{Lease, LldpNeighbour, LldpNeighbours, Observation, Presence};

    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 2).await;
    // Let the relay win the race with LLDP. Discovery order must not decide
    // which of the switches is at the other end of the router's cable.
    until(&core, "/api/v1/infrastructure", |list| {
        list["items"].as_array().unwrap().iter().any(|i| i["status"]["hardware_address"] == NETGEAR)
    })
    .await;
    let desktop = crate::links::DESKTOP;
    core.mock.report(heard(&[(GS1900, 2), (NETGEAR, 2), (desktop, 2)]));
    core.mock.report(Observation::lldp(LldpNeighbours {
        neighbours: vec![LldpNeighbour {
            port: 2,
            hardware_address: "02:00:00:00:00:4b".into(),
            chassis_id: GS1900.into(),
            port_id: "10".into(),
            system_name: Some("GS1900".into()),
            system_description: Some("GS1900-10HP".into()),
            management_address: None,
            capabilities: None,
            med_endpoint: false,
        }],
    }));
    let at = "127.0.5.41";
    core.mock.report(Observation::lease(Lease {
        hardware_address: GS1900.into(),
        ip_address: at.into(),
        hostname: None,
        granted: None,
        asked_again: false,
        client: None,
    }));
    core.mock
        .report(Observation::presence(Presence::online(GS1900, Some(at.into())).on_vlan(Some(INFRASTRUCTURE_VLAN))));
    let device = core.report_lease(desktop, "desktop").await;
    let list = until(&core, "/api/v1/infrastructure", |list| {
        let items = list["items"].as_array().unwrap();
        items.iter().any(|i| i["status"]["hardware_address"] == NETGEAR)
            && items.iter().any(|i| i["status"]["adoption"]["state"] == "needs_factory_reset")
    })
    .await;
    let item =
        |mac: &str| list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == mac).unwrap();
    let (near, far) = (item(GS1900), item(NETGEAR));
    let (_, links) = core.get("/api/v1/links").await;
    assert_eq!(links["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        links["items"][0]["status"]["ends"],
        json!([
            { "item": "appliance", "port": 2 }, { "item": near["id"], "port": 10 }
        ])
    );
    assert_eq!(device["status"]["attachment_point"]["port"], Value::Null);
    assert_eq!(far["status"]["online"], true);
    assert_eq!(far["status"]["adoption"]["state"], "placing");
    let why = far["status"]["adoption"]["why"].as_str().unwrap();
    assert!(why.contains("GS1900") && why.contains("port 2"), "{why}");
    let path = format!("/api/v1/infrastructure/{}", far["id"].as_str().unwrap());
    let (status, error) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!((status, error["code"].as_str()), (422, Some("placing")));
    assert_eq!(switch.sign_ins(), 0);
    let (status, _) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201);
    let (_, after) = core.get(&path).await;
    assert_eq!(after["status"]["online"], true);
    assert_eq!(after["status"]["adoption"]["why"], why);

    // Once the owner restores read access the GS1900 can place the branch,
    // but only the Netgear's own table can give its two port numbers.
    let mut ports = vec![wrenway_snmp::Port::default(); 10];
    ports[9] = switch_port(Some(1000), &[THE_APPLIANCE], None);
    ports[5] = switch_port(Some(1000), &[NETGEAR, desktop], None);
    core.answering_wired(at, wrenway_snmp::Kind::Switch, GS1900, ("GS1900", "GS1900-10HP"), &ports).await;
    core.set_up_by_hand(at, near["status"]["hand_setup"]["snmp_community"].as_str().unwrap()).await;
    let check = format!("/api/v1/infrastructure/{}/check", near["id"].as_str().unwrap());
    let (_, checked) = core.post(&check, json!({})).await;
    assert_eq!(checked["status"]["check"], "passed");
    let mut ports = vec![wrenway_snmp::Port::default(); 8];
    ports[1] = switch_port(Some(1000), &[THE_APPLIANCE, GS1900], None);
    ports[7] = switch_port(Some(1000), &[desktop], None);
    switch.wire(&ports);
    let (_, result) = adopt_netgear(&core).await;
    assert_eq!(result["state"], "done", "{result}");
    let (_, links) = core.get("/api/v1/links").await;
    assert_eq!(
        links["items"][1]["status"]["ends"],
        json!([
            { "item": near["id"], "port": 6 }, { "item": far["id"], "port": 2 }
        ])
    );
    let (_, device) = core.get(&format!("/api/v1/devices/{}", device["id"].as_str().unwrap())).await;
    assert_eq!(device["status"]["attachment_point"], json!({ "item": far["id"], "port": 8 }));
}

#[tokio::test]
async fn a_gs108t_with_no_snmp_is_found_before_activate_without_trying_a_password() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 6).await;
    let list = until(&core, "/api/v1/infrastructure", |list| {
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["status"]["hardware_address"] == NETGEAR && i["status"]["adoptable"] == true)
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == NETGEAR).unwrap();
    assert_eq!(item["status"]["model"], "GS108T v1");
    assert_eq!(item["spec"]["name"], "GS108T v1 00:48");
    assert_eq!(item["status"]["online"], true);
    assert_eq!(item["status"]["ip_address"], Value::Null);
    assert_eq!(item["status"]["adoption"]["firmware"], Value::Null);
    assert_eq!(item["status"]["adoption"]["why"], Value::Null);
    assert_eq!(switch.sign_ins(), 0);

    // Another address heard on the port triggers a new probe. The switch
    // has gone, even though its address is still in the box's hearing.
    core.mock.remove_factory(&wrenway_driver_gs108t::FALLBACK_ADDRESS.to_string(), NETGEAR);
    core.mock.report(heard(&[(NETGEAR, 2), ("02:00:00:00:00:49", 2)]));
    let path = format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap());
    let gone = until(&core, &path, |i| i["status"]["online"] == false).await;
    assert_eq!(gone["status"]["adoptable"], false);
}

/// Has the owner trust the GS108T once it is found, which one found from Activate on waits for (#487).
async fn trust_netgear(core: &TestCore) {
    let netgear = |list: &Value| {
        let items = list["items"].as_array().unwrap().clone();
        items.into_iter().find(|i| i["status"]["hardware_address"] == NETGEAR)
    };
    let list = until(core, "/api/v1/infrastructure", |list| netgear(list).is_some()).await;
    let path = format!("/api/v1/infrastructure/{}", netgear(&list).unwrap()["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "trusted": true } })).await.0, 200);
}

async fn adopt_netgear(core: &TestCore) -> (String, Value) {
    let list = until(core, "/api/v1/infrastructure", |list| {
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["status"]["hardware_address"] == NETGEAR && i["status"]["adoptable"] == true)
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == NETGEAR).unwrap();
    let path = format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap());
    let (status, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    let job =
        until(core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    (path, job["status"].clone())
}

#[tokio::test]
async fn the_gs108t_is_adopted_from_its_fallback_address_or_a_lease_using_its_actual_uplink() {
    // From its fallback address it restarts to take a lease; at a lease it stays where it is.
    for (fallback, uplink, mask, at) in [(true, 8, "00000002", "127.0.5.49"), (false, 3, "00200000", "127.0.5.48")] {
        let mut core = TestCore::signed_in().await;
        let switch = core.gs108t(NETGEAR, fallback, uplink).await;
        let (path, status) = adopt_netgear(&core).await;
        assert_eq!(status["state"], "done", "{status}");
        switch.power_cycle();
        let settings = switch.settings();
        assert!(settings.dot1q);
        assert_eq!(settings.management, 0, "managed on the LAN, where it answers anyway (#257)");
        assert_eq!(settings.vlans[&1].1, "11111111");
        assert_eq!(settings.vlans[&99].1, mask);
        assert_eq!(settings.vlans[&10].1, mask);
        assert!(settings.station.is_some());
        assert_eq!(switch.sign_ins(), 2);
        let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
        assert_eq!(item["status"]["adoption"]["state"], "adopted");
        assert_eq!(item["status"]["adoption"]["guard_unavailable"], true);
        assert!(item["status"]["adoption"]["user"].is_null());
        assert_eq!(item["status"]["ip_address"], at);
        let (_, kept) = core.get(&format!("{path}/admin-password")).await;
        assert!(kept["admin_password"] == settings.password && settings.password.len() == 15);
        assert!(!item.to_string().contains(&settings.password));
    }
}

#[tokio::test]
async fn an_untested_gs108t_firmware_with_matching_pages_is_adopted_instead_of_aborting_on_version() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 8).await;
    switch.set_firmware("1.2.3.4");
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "done", "{status}");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
}

#[tokio::test]
async fn a_gs108t_that_ignores_a_membership_change_needs_a_factory_reset_not_a_restart() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 8).await;
    switch.ignore_membership();
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "failed", "{status}");
    let message = status["error"].as_str().unwrap();
    assert!(message.contains("Factory Defaults") && !message.contains("Nothing was saved"), "{status}");
    let (_, failed) = core.get(&path).await;
    assert_eq!(failed["status"]["adoption"]["why"], message);
    switch.power_cycle();
    let settings = switch.settings();
    assert!(settings.vlans.len() > 1 && settings.station.is_none() && settings.management == 0);
    assert_eq!(core.get(&format!("{path}/admin-password")).await.0, 404);
}

#[tokio::test]
async fn a_gs108t_is_managed_on_the_lan_where_it_answers_whatever_its_management_vlan() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, false, 2).await;
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "done", "{status}");
    let steps = status["steps"].as_array().unwrap();
    assert!(steps.iter().all(|s| s["id"] != "management"), "{status}");
    assert_eq!(switch.settings().management, 0);
    // It answers on the LAN untagged and on every VLAN of its uplink, as a real one does (#257).
    let heard = switch.heard_on();
    assert!(heard.contains(&None) && heard.contains(&Some(INFRASTRUCTURE_VLAN)), "{heard:?}");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(item["status"]["ip_address"], "127.0.5.48");
    let (_, anomalies) = core.get("/api/v1/anomalies").await;
    assert!(!anomalies.to_string().contains("management_vlan"), "{anomalies}");
}

#[tokio::test]
async fn a_gs108t_the_hal_reports_on_the_infrastructure_vlan_is_adopted_there() {
    // Served from the Infrastructure subnet, a real one answers there untagged and on VLAN 99, and
    // the HAL reports it on VLAN 99 (#358): the router took it for not there and gave up.
    let mut core = TestCore::signed_in().await;
    core.gs108t_reported_on(INFRASTRUCTURE_VLAN);
    let switch = core.gs108t(NETGEAR, true, 2).await;
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "done", "{status}");
    assert_eq!(switch.settings().management, 0);
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(item["status"]["ip_address"], "127.0.5.49");
    let (_, anomalies) = core.get("/api/v1/anomalies").await;
    assert!(!anomalies.to_string().contains("management_vlan"), "{anomalies}");
}

#[tokio::test]
async fn a_gs108t_that_saved_its_new_password_before_failure_can_still_be_managed() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 2).await;
    switch.ignore_station();
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "failed");
    let (_, item) = core.get(&path).await;
    let password = switch.settings().password;
    assert!(password.len() == 15 && !item.to_string().contains(&password) && !status.to_string().contains(&password));
    let (code, kept) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(code, 200);
    assert!(kept["admin_password"] == password);
    assert_eq!(item["status"]["adoption"]["recovery_password_available"], true);
    assert_ne!(item["status"]["adoption"]["state"], "adopted");
}

#[tokio::test]
async fn a_gs108t_with_a_changed_password_is_left_untouched() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 8).await;
    switch.change_password();
    let before = switch.settings();
    let (_, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(status["error"].as_str().unwrap().contains("refused the password"), "{status}");
    assert_eq!(switch.sign_ins(), 1);
    assert!(before == switch.settings());
}

#[tokio::test]
async fn a_gs108t_with_an_inconsistent_forwarding_table_stops_before_it_saves_anything() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 8).await;
    // The router appears on two different ports. Neither is safe to select as the uplink.
    let mut ports = vec![wrenway_snmp::Port::default(); 8];
    let up = crate::links::switch_port(Some(1000), &[crate::links::THE_APPLIANCE], None);
    ports[0] = up.clone();
    ports[7] = up;
    switch.wire(&ports);
    let before = switch.settings();
    let (_, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(status["error"].as_str().unwrap().contains("forwarding table"), "{status}");
    assert!(before == switch.settings());
}

#[tokio::test]
async fn existing_port_based_vlans_are_never_replaced_by_a_gs108t_mode_change() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 8).await;
    switch.add_port_based_vlan();
    let before = switch.settings();
    let (_, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "failed", "{status}");
    assert!(status["error"].as_str().unwrap().contains("extra VLANs"), "{status}");
    assert!(before == switch.settings());
}

/// The ids of a job's steps, those Try again found done alone with `found_done`.
fn step_ids(job: &Value, found_done: bool) -> Vec<String> {
    let steps = job["status"]["steps"].as_array().unwrap().iter();
    steps.filter(|s| !found_done || s["found_done"] == true).map(|s| s["id"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_gs108t_that_failed_at_its_last_wait_is_tried_again_with_its_kept_password_and_adopted() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 2).await;
    // Slow to come up after its restart: the router's wait for it ends first.
    switch.hold_lease();
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!((status["state"].as_str(), status["step"].as_str()), (Some("failed"), Some("reached")), "{status}");
    assert!(
        status["error"]
            .as_str()
            .unwrap()
            .ends_with("Try again, or press the switch’s Factory Defaults button to start over."),
        "{status}"
    );
    let item = until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    // What the router saw of it while it waited: nothing, as it restarted from its fallback address.
    assert_eq!(item["status"]["adoption"]["last_seen"], "Not seen while the router waited.");
    let (password, sign_ins) = (switch.settings().password, switch.sign_ins());

    // It comes up there at last, and Try again picks the adoption up.
    switch.release_lease();
    until(&core, &path, |i| i["status"]["ip_address"] == "127.0.5.49").await;
    let (code, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(code, 202, "{job}");
    assert_eq!(
        step_ids(&job, false),
        ["way_up", "resume", "inspect", "vlans", "ports", "password", "snmp", "address", "reached", "save"]
    );
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    assert_eq!(step_ids(&job, true), ["inspect", "vlans", "ports", "password", "snmp", "address"]);
    assert_eq!(switch.sign_ins(), sign_ins + 1, "signed in once, with the password the router kept");
    let settings = switch.settings();
    assert_eq!((settings.password, settings.management), (password.clone(), 0));
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(item["status"]["adoption"].get("retry"), None);
    assert_eq!(core.get(&format!("{path}/admin-password")).await.1["admin_password"], password);
}

#[tokio::test]
async fn what_try_again_needs_outlives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    assert_eq!(core.client.save_password(crate::support::PASSWORD).await.0, 201);
    let switch = core.gs108t(NETGEAR, true, 2).await;
    switch.hold_lease();
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["step"], "reached", "{status}");
    let failed = until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    let password = switch.settings().password;
    drop(core);

    let stored = crate::support::store_on_disk(&db);
    assert!(stored.contains(&password), "kept in the store, as an adopted one's admin password is");

    // The core starts again on its store: the failure, and Try again, are still there.
    let mut core = TestCore::start_on(&db).await;
    assert_eq!(core.client.sign_in(crate::support::PASSWORD).await.0, 204);
    core.plug_gs108t(&switch, NETGEAR, true).await;
    let item = until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    assert_eq!(item["status"]["adoption"]["state"], "failed", "{item}");
    assert_eq!(item["status"]["adoption"]["why"], failed["status"]["adoption"]["why"]);
    assert_eq!(item["status"]["adoption"]["last_seen"], failed["status"]["adoption"]["last_seen"]);
    let sign_ins = switch.sign_ins();

    switch.release_lease();
    // Read again over SNMP, as the adoption left it: its ports' roles are known once more.
    let has_roles = |i: &Value| i["status"]["ports"].as_array().is_some_and(|p| p.iter().any(|p| p["role"] == "trunk"));
    until(&core, &path, |i| i["status"]["ip_address"] == "127.0.5.49" && has_roles(i)).await;
    let (code, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(code, 202, "{job}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    assert_eq!(step_ids(&job, true), ["inspect", "vlans", "ports", "password", "snmp", "address"]);
    assert_eq!(switch.sign_ins(), sign_ins + 1, "signed in once, with the password the store kept");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(core.get(&format!("{path}/admin-password")).await.1["admin_password"], password);
    drop(core);
    let stored = rusqlite_state(&db);
    assert!(stored.get("retries").is_none(), "gone once adopted: {stored}");
}

#[tokio::test]
async fn a_restore_keeps_what_try_again_needs_as_the_device_is_now() {
    use crate::support::PASSWORD;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    core.client.save_password(PASSWORD).await;
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    let (_, before_failure, _) = core.client.download(PASSWORD).await;
    let switch = core.gs108t(NETGEAR, true, 2).await;
    switch.hold_lease();
    trust_netgear(&core).await;
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["step"], "reached", "{status}");
    let failed = until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    let password = switch.settings().password;
    let (_, after_failure, _) = core.client.download(PASSWORD).await;

    // A file from before the failure keeps what the router knows of the device now.
    let (code, window) = core.client.restore("/api/v1/system/restore", &before_failure, PASSWORD, None).await;
    assert_eq!(code, 201, "{window}");
    assert_eq!(core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await.0, 204);
    let item = until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    assert_eq!(item["status"]["adoption"]["state"], failed["status"]["adoption"]["state"]);
    assert_eq!(item["status"]["adoption"]["why"], failed["status"]["adoption"]["why"]);
    assert_eq!(rusqlite_state(&db)["retries"][NETGEAR]["admin_password"], password);

    switch.release_lease();
    until(&core, &path, |i| i["status"]["ip_address"] == "127.0.5.49").await;
    let (_, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");

    // A file from while it waited for Try again brings none back: it is adopted now.
    let (code, window) = core.client.restore("/api/v1/system/restore", &after_failure, PASSWORD, None).await;
    assert_eq!(code, 201, "{window}");
    assert_eq!(core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await.0, 204);
    assert_eq!(rusqlite_state(&db).get("retries"), None);
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted", "{item}");
    assert_eq!(item["status"]["adoption"].get("retry"), None);
    assert_eq!(core.get(&format!("{path}/admin-password")).await.1["admin_password"], password);
}

#[tokio::test]
async fn a_factory_reset_of_the_router_erases_what_try_again_needs() {
    use crate::support::PASSWORD;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    core.client.save_password(PASSWORD).await;
    let switch = core.gs108t(NETGEAR, true, 2).await;
    switch.hold_lease();
    let (path, _) = adopt_netgear(&core).await;
    until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    let password = switch.settings().password;

    let answer = core.post("/api/v1/system/factory-reset", json!({ "password": PASSWORD })).await;
    assert_eq!(answer.0, 202, "{answer:?}");
    drop(core);
    // As the core finishes it once it stopped: the HAL erases its part, the core its files.
    let files = wrenway_core::factory_reset::Files::beside(&db);
    let hal = wrenway_hal::mock::MockHal::new();
    wrenway_core::factory_reset::finish(&files, hal.as_ref(), Duration::from_millis(10)).await.unwrap();

    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let file = std::fs::read(entry.unwrap().path()).unwrap_or_default();
        assert!(!String::from_utf8_lossy(&file).contains(&password), "its admin password is gone");
    }
    assert_eq!(rusqlite_state(&db).get("retries"), None);
}

/// The state document the store at `db` keeps.
fn rusqlite_state(db: &std::path::Path) -> Value {
    use wrenway_core::store::Store;
    let state = wrenway_core::store::SqliteStore::open(db).unwrap().state().unwrap();
    serde_json::to_value(state).unwrap()
}

#[tokio::test]
async fn a_gs108t_whose_networks_were_half_made_is_tried_again_only_up_to_them() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 8).await;
    switch.ignore_vlans();
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!((status["state"].as_str(), status["step"].as_str()), (Some("failed"), Some("vlans")), "{status}");
    until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    let before = switch.settings();

    // Its VLAN mode changed: changing it again would replace what it has, so Try again stops there.
    let (code, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(code, 202, "{job}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!((job["status"]["state"].as_str(), job["status"]["step"].as_str()), (Some("failed"), Some("vlans")));
    assert_eq!(step_ids(&job, true), ["inspect"]);
    assert_eq!(
        job["status"]["error"],
        "Configure networks failed: its networks are half made. Factory reset it to adopt it again."
    );
    assert!(before == switch.settings(), "nothing changed");
    let item = until(&core, &path, |i| i["status"]["adoption"]["why"] == job["status"]["error"]).await;
    assert_eq!(item["status"]["adoption"].get("retry"), None, "offered no more: {item}");
}

// ---- an adopted switch follows the plan (#259) ----

const ATTIC_AP: &str = "02:00:00:00:00:42";

/// Adopts the GS1900 of [`a_gs1900`], and waits for it to pass its check: gives the core, the
/// switch and its path.
async fn an_adopted_gs1900() -> (TestCore, wrenway_fakes::gs1900::Gs1900, String) {
    let (core, switch, id) = a_gs1900(false).await;
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    let (status, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;
    (core, switch, path)
}

#[tokio::test]
async fn an_access_point_plugged_in_behind_an_adopted_gs1900_gets_a_trunk_there_from_the_router_itself() {
    let (mut core, switch, path) = an_adopted_gs1900().await;
    let carries = |port: u32| {
        let vlans = switch.running().vlans.vlans;
        vlans.get(&INFRASTRUCTURE_VLAN).is_some_and(|v| wrenway_snmp::in_list(&v.egress, port))
    };
    assert!(!carries(3), "port 3 is an empty port's");
    let before = switch.log().len();

    // An access point on its port 3.
    core.answering("127.0.5.42", crate::support::Kind::AccessPoint, ATTIC_AP, "attic-ap", "Example AP-2").await;
    let mut ports: Vec<_> = (1..=9).map(|_| switch_port(None, &[], None)).collect();
    ports[2] = switch_port(Some(1000), &[ATTIC_AP], None);
    ports.push(switch_port(Some(1000), &[THE_APPLIANCE], None));
    switch.wire(crate::support::bytes(GS1900), "GS1900-10HP", &ports);
    core.mock.report(heard(&[(GS1900, 4), (ATTIC_AP, 4)]));
    let online = wrenway_hal::Presence::online(ATTIC_AP, Some("127.0.5.42".into()));
    core.mock.report(wrenway_hal::Observation::presence(online));

    let item = until(&core, &path, |i| {
        let port = i["status"]["ports"].as_array().unwrap().iter().find(|p| p["port"] == 3).cloned();
        port.is_some_and(|p| p["role"] == "trunk") && i["status"]["adoption"]["ports"]["updating"] == false
    })
    .await;
    assert!(carries(3), "set as a trunk: {:?}", switch.running().vlans);
    assert_eq!(item["status"]["adoption"]["ports"]["failure"], Value::Null);
    let log = switch.log()[before..].to_vec();
    assert!(log.contains(&"web: add community".to_string()), "through a community that writes: {log:?}");
    assert_eq!(switch.running().communities.len(), 1, "and only while it does: {:?}", switch.running().communities);
    let (_, anomalies) = core.get("/api/v1/anomalies").await;
    assert!(
        anomalies["items"].as_array().unwrap().iter().all(|a| a["status"]["kind"] != "vlan_settings"),
        "{anomalies}"
    );
    // Its check passes on it as set, with nothing done by hand.
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, checked["status"]["check"].as_str()), (200, Some("passed")), "{checked}");
}

#[tokio::test]
async fn an_access_point_plugged_in_behind_an_adopted_gs108t_gets_a_trunk_there_from_the_router_itself() {
    let mut core = TestCore::signed_in().await;
    let switch = core.gs108t(NETGEAR, true, 8).await;
    let (path, status) = adopt_netgear(&core).await;
    assert_eq!(status["state"], "done", "{status}");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(switch.settings().vlans[&INFRASTRUCTURE_VLAN].1, "00000002");

    // An access point on its port 5.
    core.answering("127.0.5.43", crate::support::Kind::AccessPoint, ATTIC_AP, "attic-ap", "Example AP-2").await;
    let mut ports = vec![switch_port(None, &[], None); 8];
    ports[4] = switch_port(Some(1000), &[ATTIC_AP], None);
    ports[7] = switch_port(Some(1000), &[THE_APPLIANCE], None);
    switch.wire(&ports);
    core.mock.report(heard(&[(NETGEAR, 2), (ATTIC_AP, 2)]));
    let online = wrenway_hal::Presence::online(ATTIC_AP, Some("127.0.5.43".into()));
    core.mock.report(wrenway_hal::Observation::presence(online));

    let item = until(&core, &path, |i| {
        let port = i["status"]["ports"].as_array().unwrap().iter().find(|p| p["port"] == 5).cloned();
        port.is_some_and(|p| p["role"] == "trunk") && i["status"]["adoption"]["ports"]["updating"] == false
    })
    .await;
    assert_eq!(item["status"]["adoption"]["ports"]["failure"], Value::Null, "{item}");
    let settings = switch.settings();
    assert_eq!(settings.vlans[&INFRASTRUCTURE_VLAN].1, "00002002", "port 5 tagged too");
    assert_eq!(settings.vlans[&10].1, "00002002");
    assert_eq!(settings.vlans[&1].1, "11111111", "the LAN untagged everywhere, as adopted");
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, checked["status"]["check"].as_str()), (200, Some("passed")), "{checked}");
}

// ---- PoE per port on an adopted switch (#237) ----

/// Port `port` of the item `item` as the API shows it.
fn port_of(item: &Value, port: u32) -> Value {
    item["status"]["ports"].as_array().unwrap().iter().find(|p| p["port"] == port).cloned().unwrap_or_default()
}

#[tokio::test]
async fn the_owner_turns_poe_off_and_on_per_port_of_an_adopted_gs1900_and_the_router_keeps_it_so() {
    let (core, switch, path) = an_adopted_gs1900().await;
    switch.plug_powered(2, Some(3));
    core.post(&format!("{path}/check"), json!({})).await;
    let item = until(&core, &path, |i| port_of(i, 2)["poe"]["power"] == "delivering").await;
    assert_eq!(item["status"]["adoption"]["sets_poe"], true, "{item}");
    assert_eq!(item["spec"]["poe_off"], json!([]));
    assert_eq!(port_of(&item, 2)["poe"], json!({ "on": true, "power": "delivering", "class": 3 }));
    assert_eq!(port_of(&item, 3)["poe"], json!({ "on": true, "power": "searching", "class": null }));
    assert_eq!(port_of(&item, 9)["poe"], Value::Null, "ports 9 and 10 have no PoE");

    // Off on port 2: the switch follows, and says so when read back.
    let (status, changed) = core.patch(&path, json!({ "spec": { "poe": { "2": false } } })).await;
    assert_eq!((status, &changed["spec"]["poe_off"]), (200, &json!([2])), "{changed}");
    let item = until(&core, &path, |i| port_of(i, 2)["poe"]["on"] == false).await;
    assert_eq!(port_of(&item, 2)["poe"], json!({ "on": false, "power": "off", "class": null }));
    assert!(saved(&switch, |off| off.contains(&2)).await, "saved on it: {:?}", switch.log());
    until(&core, &path, |i| i["status"]["adoption"]["ports"]["updating"] == false).await;

    // Turned on again by hand on the switch: its check puts it back off.
    switch.turn_poe_by_hand(2, true);
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, checked["status"]["check"].as_str()), (200, Some("passed")), "{checked}");
    assert_eq!(switch.running().poe_off, [2].into(), "put back as the owner has it");

    // Back on.
    let (status, changed) = core.patch(&path, json!({ "spec": { "poe": { "2": true } } })).await;
    assert_eq!((status, &changed["spec"]["poe_off"]), (200, &json!([])), "{changed}");
    until(&core, &path, |i| port_of(i, 2)["poe"]["power"] == "delivering").await;
    assert!(saved(&switch, |off| off.is_empty()).await, "{:?}", switch.log());
}

/// Whether the ports whose PoE the switch saved off pass `check` within 10 seconds.
async fn saved(
    switch: &wrenway_fakes::gs1900::Gs1900,
    check: impl Fn(&std::collections::BTreeSet<u32>) -> bool,
) -> bool {
    for _ in 0..200 {
        if check(&switch.saved().poe_off) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

// ---- Each port's traffic, read every few seconds while a page watches (#340) ----

#[tokio::test]
async fn an_adopted_gs1900_watched_by_a_page_tells_each_ports_traffic_through_its_driver_and_changes_nothing_on_it() {
    let (core, switch, path) = an_adopted_gs1900().await;
    switch.traffic(2, 40_000_000, 4_000_000);
    let before = switch.log().len();

    let (status, _) = core.post(&format!("{path}/watch"), json!({})).await;
    assert_eq!(status, 204);
    // From the reading after the one before the traffic started.
    let near = |told: &Value, rate: u64| told.as_u64().is_some_and(|told| told.abs_diff(rate) <= rate / 20);
    let item = until(&core, &path, |i| {
        let traffic = &port_of(i, 2)["traffic"];
        near(&traffic["in_bps"], 40_000_000) && near(&traffic["out_bps"], 4_000_000)
    })
    .await;
    assert_eq!(port_of(&item, 3)["traffic"], json!({ "in_bps": 0, "out_bps": 0 }));
    assert_eq!(switch.log()[before..], [] as [String; 0], "read, never written");
}

#[tokio::test]
async fn poe_is_refused_on_a_port_without_it_and_on_a_switch_the_router_did_not_adopt() {
    let (core, _switch, path) = an_adopted_gs1900().await;
    let (status, refused) = core.patch(&path, json!({ "spec": { "poe": { "9": false } } })).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("no_poe")), "{refused}");
    assert_eq!(refused["message"], "Port 9 of \"GS1900\" has no PoE.");

    let (core, _switch, id) = a_gs1900(false).await;
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| port_of(i, 3)["poe"]["on"] == true).await;
    let (status, refused) = core.patch(&path, json!({ "spec": { "poe": { "3": false } } })).await;
    assert_eq!((status, refused["code"].as_str()), (422, Some("poe_not_set")), "{refused}");
    let (_, item) = core.get(&path).await;
    assert_eq!(item["status"]["adoption"].get("sets_poe"), None, "not offered: {item}");
}
