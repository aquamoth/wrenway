//! `/api/v1/infrastructure`: the switches and access points the appliance finds by itself, as the HAL
//! hears them on the network and the core asks each over SNMP what it is (here things on the
//! computer's loopback), and the check, trust and access group of each.

use serde_json::{Value, json};

use wrenway_hal::{Observation, Presence};
use wrenway_snmp::{Agent, Vlans};

use crate::{
    links::{HALL_SWITCH, THE_APPLIANCE, heard, reported, switch_port},
    support::{Kind, Port, TestCore, bytes},
};

/// The names of the switches and access points found in a list of infrastructure, in order of
/// name: the appliance and the inferred switches left out.
fn names(list: &Value) -> Vec<String> {
    let mut names: Vec<String> = found(list).iter().map(|i| i["spec"]["name"].as_str().unwrap().to_string()).collect();
    names.sort();
    names
}

/// The switches and access points found in a list of infrastructure: the appliance and the inferred
/// switches left out.
fn found(list: &Value) -> Vec<Value> {
    let set_up_by_hand = |item: &&Value| ["switch", "access_point"].contains(&item["spec"]["kind"].as_str().unwrap());
    list["items"].as_array().unwrap().iter().filter(set_up_by_hand).cloned().collect()
}

/// The hardware addresses the HAL was last handed in the setup group (none once it is gone).
fn in_setup(core: &TestCore) -> Vec<String> {
    in_group(core, "setup")
}

/// The hardware addresses the HAL was last handed in group `id` (none while it has no such group).
fn in_group(core: &TestCore, id: &str) -> Vec<String> {
    let reachability = core.mock.reachability().unwrap();
    reachability.groups.into_iter().find(|g| g.id == id).map(|g| g.devices).unwrap_or_default()
}

#[tokio::test]
async fn a_switch_and_an_access_point_heard_on_the_network_are_listed_as_they_answered_trusted_by_cable() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;

    core.heard_answering().await;

    let (status, list) = core.get("/api/v1/infrastructure").await;
    assert_eq!(status, 200);
    let switch = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == "hall-switch").unwrap();
    assert_eq!(
        switch,
        &json!({
            "id": switch["id"],
            "spec": { "kind": "switch", "name": "hall-switch", "black_hole": false, "trusted": true, "poe_off": [] },
            "status": {
                "model": "Example GS-8",
                "hardware_address": "02:00:00:00:00:21",
                "ip_address": "127.0.5.2",
                "online": true,
                "dhcp_server": false,
                "shown": true,
                "waits_for": null,
                "needs_trust": false,
                "over_wifi": false,
                "adoptable": false,
                "adoption": null,
                "check": "unchecked",
                "check_failure": null,
                "first_seen": switch["status"]["first_seen"],
                "last_seen": switch["status"]["last_seen"],
                "ports": switch["status"]["ports"],
                "hand_setup": switch["status"]["hand_setup"],
            }
        })
    );
    // Reached by cable, it is trusted from the moment it is found (#203), with its hand-setup steps at
    // once: every one but its ports by role, which aren't read yet.
    assert!(switch["status"]["ports"].as_array().unwrap().iter().all(|p| p["role"].is_null()));
    let steps = &switch["status"]["hand_setup"];
    assert_eq!((&steps["radius_port"], &steps["trunks"]), (&json!(1812), &json!([])));
    let access_point = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == "attic-ap").unwrap();
    assert_eq!(access_point["spec"]["kind"], "access_point");
    let (status, read) = core.get(&format!("/api/v1/infrastructure/{}", switch["id"].as_str().unwrap())).await;
    assert_eq!((status, &read), (200, switch));
    assert_eq!(core.get("/api/v1/devices").await.1["items"], json!([]), "a switch is no device");
}

#[tokio::test]
async fn a_device_with_a_fixed_address_heard_on_the_network_is_listed_among_the_devices_in_home_before_activate() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.4", Kind::Printer, "02:00:00:00:00:31", "office-printer", "Example LP-1").await;

    core.heard_answering().await;

    let (_, devices) = core.get("/api/v1/devices").await;
    let printer = &devices["items"][0];
    assert_eq!(printer["spec"], json!({ "name": "office-printer", "group": "home", "paused": false }));
    assert_eq!(printer["status"]["hardware_addresses"], json!(["02:00:00:00:00:31"]));
    assert_eq!(printer["status"]["ip_address"], "127.0.5.4");
    assert_eq!(
        found(&core.get("/api/v1/infrastructure").await.1),
        Vec::<Value>::new(),
        "a printer lists only as a device"
    );
    // Before Activate every device is in the setup group, by its hardware address.
    assert_eq!(in_setup(&core), ["02:00:00:00:00:31"]);
}

#[tokio::test]
async fn a_device_that_answers_no_snmp_is_listed_among_the_devices_at_the_address_it_was_heard_at() {
    let core = TestCore::signed_in().await;

    core.mock.report(Observation::presence(Presence::online("02:00:00:00:00:32", Some("127.0.5.5".into()))));

    let devices = core.get_until("/api/v1/devices", |list| list["items"].as_array().unwrap().len() == 1).await;
    let device = &devices["items"][0];
    assert_eq!(device["spec"], json!({ "name": "Device 00:32", "group": "home", "paused": false }));
    assert_eq!((&device["status"]["ip_address"], &device["status"]["online"]), (&json!("127.0.5.5"), &json!(true)));
}

#[tokio::test]
async fn a_switch_heard_arrives_on_the_live_updates() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    let mut live = core.live().await;
    live.subscribe("infrastructure").await;
    let first = live.next().await;
    assert_eq!(first["kind"], "snapshot");
    assert_eq!(found(&first), Vec::<Value>::new(), "nothing found yet: only the router");

    core.heard_answering().await;

    loop {
        let message = live.next().await;
        if message["item"]["spec"]["kind"] == "switch" {
            assert_eq!(
                (&message["kind"], &message["item"]["spec"]["name"]),
                (&json!("changed"), &json!("hall-switch"))
            );
            break;
        }
    }
}

#[tokio::test]
async fn one_plugged_in_later_is_found_too_and_what_was_found_before_stays() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    core.heard_answering().await;

    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;
    core.heard_answering().await;

    assert_eq!(names(&core.get("/api/v1/infrastructure").await.1), ["attic-ap", "hall-switch"]);
}

#[tokio::test]
async fn what_was_found_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let (switch, printer) = {
        let mut core = TestCore::start_on(&db).await;
        core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
        core.answering("127.0.5.4", Kind::Printer, "02:00:00:00:00:31", "office-printer", "Example LP-1").await;
        core.heard_answering().await;
        (core.get("/api/v1/infrastructure").await.1, core.get("/api/v1/devices").await.1)
    };

    let core = TestCore::start_on(&db).await;

    // Nobody is online until the HAL says so again.
    let offline = |list: Value| {
        let mut list = list;
        for item in list["items"].as_array_mut().unwrap() {
            if item["spec"]["kind"] != "appliance" {
                item["status"]["online"] = json!(false);
            }
        }
        list
    };
    assert_eq!(core.get("/api/v1/infrastructure").await.1, offline(switch));
    assert_eq!(core.get("/api/v1/devices").await.1, offline(printer));
}

#[tokio::test]
async fn a_switch_or_access_point_that_does_not_exist_is_not_found() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.get("/api/v1/infrastructure/9").await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_infrastructure")));
}

/// The switch the appliance found when it heard it, as the API lists it, and its path. It has left
/// the network again.
async fn found_switch(core: &mut TestCore) -> (Value, String) {
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    core.heard_answering().await;
    core.mock.report(Observation::presence(Presence::offline("02:00:00:00:00:21")));
    let switch = core.get_until("/api/v1/infrastructure", |list| found(list)[0]["status"]["online"] == false).await;
    let switch = found(&switch)[0].clone();
    let path = format!("/api/v1/infrastructure/{}", switch["id"].as_str().unwrap());
    (switch, path)
}

#[tokio::test]
async fn a_switch_found_by_cable_is_trusted_and_checked_with_no_trust_first() {
    let mut core = TestCore::signed_in().await;
    let (switch, path) = found_switch(&mut core).await;
    assert_eq!(
        switch["spec"],
        json!({ "kind": "switch", "name": "hall-switch", "black_hole": false, "trusted": true, "poe_off": [] }),
        "trusted from the moment it is found (#203)"
    );
    assert_eq!(switch["status"]["check"], "unchecked");
    // It has its hand-setup steps at once, every one but its ports by role until it is read.
    let steps = &switch["status"]["hand_setup"];
    assert_eq!((&steps["radius_port"], &steps["disconnect_port"]), (&json!(1812), &json!(3799)));

    let (status, same) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!((status, &same), (200, &switch), "trusted already");

    // As it came, it answers public, read-write: the check fails, saying why (#194).
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("failed")));
    assert_eq!(checked["status"]["check_failure"]["reason"], "public");
    assert_eq!(
        checked["status"]["check_failure"]["why"],
        "It answers the SNMP community public, which can change its settings, not the router's. Set the router's community, read-only, as the steps say, and turn public off."
    );
    // Set up by hand with the community its steps show, read-only, it passes.
    let community = checked["status"]["hand_setup"]["snmp_community"].as_str().unwrap().to_string();
    assert_eq!(community.len(), 16);
    core.set_up_by_hand("127.0.5.2", &community).await;

    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("passed")));
    assert_eq!(checked["status"]["check_failure"], Value::Null);
    assert_eq!(core.get(&path).await.1, checked);
}

/// Has the owner trust the item at `path`, which one found from Activate on waits for (#487).
async fn trust(core: &TestCore, path: &str) {
    let (status, trusted) = core.patch(path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!((status, &trusted["spec"]["trusted"]), (200, &json!(true)), "{trusted}");
}

/// Sets the switch at `127.0.5.2` up by hand with the community its steps at `path` show.
async fn set_up_by_its_steps(core: &TestCore, path: &str) {
    let steps = core.get(path).await.1["status"]["hand_setup"].clone();
    core.set_up_by_hand("127.0.5.2", steps["snmp_community"].as_str().unwrap()).await;
}

#[tokio::test]
async fn a_switch_is_served_from_the_infrastructure_network_once_trusted_which_home_reaches() {
    let mut core = TestCore::activated().await;
    let (_, path) = found_switch(&mut core).await;
    trust(&core, &path).await;
    let switch = vec!["02:00:00:00:00:21".to_string()];
    let group = |id: &str| core.mock.reachability().unwrap().groups.into_iter().find(|g| g.id == id).unwrap();

    let infrastructure = group("infrastructure");
    assert_eq!(infrastructure.devices, switch);
    assert!(infrastructure.internet && !infrastructure.management, "{infrastructure:?}");
    assert_eq!(infrastructure.reaches, Vec::<String>::new(), "it reaches none of the household's devices");
    assert!(group("home").reaches.contains(&"infrastructure".to_string()), "Home has management access");
    assert!(!group("visitors").reaches.contains(&"infrastructure".to_string()));
    assert!(!group("untrusted").devices.contains(&switch[0]));
    let served = core.mock.dhcp().unwrap().groups.into_iter().find(|g| g.id == "infrastructure").unwrap();
    assert_eq!(served.devices, switch, "its address comes from the Infrastructure subnet");
    let networks = core.mock.networks().unwrap();
    let network = networks.groups.iter().find(|g| g.id == "infrastructure").unwrap();
    assert_eq!(network.vlan, Some(99));
    let steps = &core.get(&path).await.1["status"]["hand_setup"];
    let subnet = format!("{}.0/{}", network.address.rsplit_once('.').unwrap().0, network.prefix);
    assert_eq!((&steps["infrastructure_vlan"], &steps["infrastructure_subnet"]), (&json!(99), &json!(subnet)));
}

#[tokio::test]
async fn a_switch_is_reachable_while_the_hal_sees_it_on_the_network_and_clients_hear_each_change() {
    let mut core = TestCore::signed_in().await;
    let (switch, path) = found_switch(&mut core).await;
    assert_eq!(switch["status"]["online"], false);
    let mut live = core.live().await;
    live.subscribe("infrastructure").await;
    assert_eq!(live.next().await["kind"], "snapshot");

    core.mock.report(Observation::presence(Presence::online("02:00:00:00:00:21", Some("127.0.5.2".into()))));

    let changed = live.next().await;
    assert_eq!((&changed["kind"], &changed["item"]["status"]["online"]), (&json!("changed"), &json!(true)));
    assert_eq!(core.get(&path).await.1, changed["item"]);
    core.mock.report(Observation::presence(Presence::offline("02:00:00:00:00:21")));
    assert_eq!(live.next().await["item"]["status"]["online"], false);
}

#[tokio::test]
async fn the_check_of_a_switch_that_no_longer_answers_fails() {
    let mut core = TestCore::signed_in().await;
    let (_, path) = found_switch(&mut core).await;
    assert_eq!(core.patch(&path, json!({ "spec": { "trusted": true } })).await.0, 200);
    set_up_by_its_steps(&core, &path).await;
    assert_eq!(core.post(&format!("{path}/check"), json!({})).await.1["status"]["check"], "passed");

    core.stop_answering();

    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("failed")));
    assert_eq!(checked["status"]["check_failure"]["why"], "Nothing answers SNMP at 127.0.5.2.");
    assert_eq!(checked["spec"]["trusted"], true, "it stays trusted");
    let (status, refusal) = core.post("/api/v1/infrastructure/9/check", json!({})).await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_infrastructure")));
}

#[tokio::test]
async fn the_check_fails_while_the_management_of_a_trusted_switch_is_on_the_lan_untagged_and_passes_once_on_the_vlan() {
    let mut core = TestCore::activated().await;
    let (_, path) = found_switch(&mut core).await;
    trust(&core, &path).await;
    let id = path.rsplit('/').next().unwrap().to_string();
    let anomaly = format!("management_vlan:{id}");
    let listed = |list: &Value| list["items"].as_array().unwrap().iter().any(|a| a["id"] == anomaly.as_str());
    assert!(!listed(&core.get("/api/v1/anomalies").await.1), "no fault while it is offline");
    // Online, it answers the box on the LAN untagged, as switches come: its last
    // step moves it.
    core.mock.report(Observation::presence(Presence::online("02:00:00:00:00:21", Some("127.0.5.2".into()))));
    let list = core.get_until("/api/v1/anomalies", listed).await;
    let fault = list["items"].as_array().unwrap().iter().find(|a| a["id"] == anomaly.as_str()).unwrap();
    assert_eq!(
        fault["status"],
        json!({
            "kind": "management_vlan",
            "on": { "item": id, "port": null },
            "why": "Its management is on the LAN untagged, not on the Infrastructure VLAN (99).",
            "fix": "Set its management VLAN to 99, as its last step says.",
            "keep": null,
        })
    );

    // Its SNMP step alone done, the check fails on its management, naming the VLAN (#199).
    let community = core.get(&path).await.1["status"]["hand_setup"]["snmp_community"].as_str().unwrap().to_string();
    core.set_community("127.0.5.2", &community);
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("failed")));
    assert_eq!(
        checked["status"]["check_failure"],
        json!({
            "reason": "management_vlan",
            "why": "Its management is on the LAN untagged, not on the Infrastructure VLAN (99). Set its management VLAN to 99, as its last step says.",
            "ports": [],
            "vlan": 99,
        })
    );

    // Its management moved onto VLAN 99, the fault goes and the check passes.
    core.on_the_infrastructure_vlan("127.0.5.2").await;
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("passed")));
    assert_eq!(checked["status"]["check_failure"], Value::Null);
}

/// The hall switch's five ports, with `vlans` on its port 4, its uplink to the box; the others on the
/// LAN untagged, as switches come.
fn hall_ports(uplink: &[u16]) -> Vec<Port> {
    let lan = Vlans { pvid: 1, tagged: vec![], untagged: vec![1] };
    let mut ports: Vec<Port> =
        (1..=5).map(|_| Port { vlans: Some(lan.clone()), ..switch_port(None, &[], None) }).collect();
    ports[3] = Port {
        vlans: Some(Vlans { pvid: 1, tagged: uplink.to_vec(), untagged: vec![1] }),
        ..switch_port(Some(1000), &[THE_APPLIANCE], None)
    };
    ports
}

#[tokio::test]
async fn the_check_fails_while_a_port_differs_from_the_steps_naming_it_and_passes_at_once_when_set_as_they_say() {
    let mut core = TestCore::activated().await;
    // Its uplink misses VLAN 30.
    let agent = core
        .answering_wired(
            "127.0.5.2",
            Kind::Switch,
            HALL_SWITCH,
            ("hall-switch", "Example GS-5"),
            &hall_ports(&[10, 20, 40, 99]),
        )
        .await;
    core.heard_answering().await;
    let hall = reported(&core, "hall-switch").await;
    core.mock.report(heard(&[(HALL_SWITCH, 4)]));
    let path = format!("/api/v1/infrastructure/{hall}");
    set_up_by_its_steps(&core, &path).await;

    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("failed")));
    assert_eq!(
        checked["status"]["check_failure"],
        json!({
            "reason": "ports",
            "why": "Port 4 isn't set up as the steps say: VLAN 30 isn't tagged on it. Make port 4 a trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged.",
            "ports": [4],
            "vlan": null,
        })
    );

    // Set as the steps say, the check reads its ports afresh and passes at once (#199).
    agent.replace(&Agent::wired(
        Kind::Switch,
        bytes(HALL_SWITCH),
        "hall-switch",
        "Example GS-5",
        &hall_ports(&[10, 20, 30, 40, 99]),
    ));
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check"]), (200, &json!("passed")), "{checked}");
    assert_eq!(checked["status"]["check_failure"], Value::Null);
}

#[tokio::test]
async fn a_switch_is_named_in_place_and_sent_to_the_black_hole_and_stays_in_the_setup_group_until_activate() {
    let mut core = TestCore::signed_in().await;
    let (_, path) = found_switch(&mut core).await;
    // Trusted by cable (#203), it is in the Infrastructure network at the HAL before Activate too.
    assert_eq!(in_group(&core, "infrastructure"), ["02:00:00:00:00:21"]);
    assert_eq!(in_setup(&core), Vec::<String>::new());

    let (status, named) = core.patch(&path, json!({ "spec": { "name": "Hall switch" } })).await;
    assert_eq!((status, &named["spec"]["name"]), (200, &json!("Hall switch")));
    let (status, holed) = core.patch(&path, json!({ "spec": { "black_hole": true } })).await;
    assert_eq!((status, &holed["spec"]["black_hole"]), (200, &json!(true)));

    // Nobody is black-holed before Activate: the Black hole takes effect then. It wins over trust: out
    // of the Infrastructure network, it waits in the setup group.
    assert_eq!(core.mock.reachability().unwrap().black_hole, Vec::<String>::new());
    assert_eq!(in_setup(&core), ["02:00:00:00:00:21"]);
    assert_eq!(in_group(&core, "infrastructure"), Vec::<String>::new());
    let (status, refusal) = core.patch(&path, json!({ "spec": { "kind": "access_point" } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_request")), "its kind is what it answered");
    let (status, refusal) = core.patch(&path, json!({ "spec": { "name": " " } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_name")));
}

#[tokio::test]
async fn names_trust_and_the_black_hole_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let (switch, access_point) = {
        let mut core = TestCore::start_on(&db).await;
        core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
        core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;
        core.heard_answering().await;
        let items = core.get("/api/v1/infrastructure").await.1["items"].clone();
        let path = |name: &str| {
            let item = items.as_array().unwrap().iter().find(|i| i["spec"]["name"] == name).unwrap();
            format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap())
        };
        let (switch, access_point) = (path("hall-switch"), path("attic-ap"));
        core.patch(&access_point, json!({ "spec": { "name": "Attic", "trusted": true } })).await;
        core.patch(&switch, json!({ "spec": { "black_hole": true } })).await;
        (core.get(&switch).await.1, core.get(&access_point).await.1)
    };

    let core = TestCore::start_on(&db).await;

    let path = |item: &Value| format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap());
    assert_eq!(core.get(&path(&switch)).await.1["spec"], switch["spec"]);
    assert_eq!(
        core.get(&path(&access_point)).await.1["spec"],
        json!({ "kind": "access_point", "name": "Attic", "black_hole": false, "trusted": true, "poe_off": [] })
    );
    assert_eq!(
        core.get(&path(&access_point)).await.1["status"]["check"],
        "unchecked",
        "checks are kept only while it runs"
    );
    assert_eq!(in_setup(&core), ["02:00:00:00:00:21"], "one nobody trusted is in the setup group until Activate");
    assert_eq!(
        in_group(&core, "infrastructure"),
        ["02:00:00:00:00:22"],
        "a trusted one is in the Infrastructure network"
    );
}

#[tokio::test]
async fn after_activate_a_change_to_a_switch_is_a_revision_and_a_changeset_previews_and_makes_it() {
    let mut core = TestCore::activated().await;
    let (switch, path) = found_switch(&mut core).await;
    let id = switch["id"].as_str().unwrap();
    let operations = json!([{ "op": "update_infrastructure", "id": id, "spec": { "black_hole": true } }]);

    let (status, preview) =
        core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["status"]["summary"], "Moved switch \"hall-switch\" to Black hole");
    let diff = &preview["status"]["diff"];
    assert_eq!(diff.as_array().unwrap().len(), 1);
    assert_eq!((&diff[0]["resource"], &diff[0]["id"]), (&json!("infrastructure"), &json!(id)));
    assert_eq!(diff[0]["after"]["spec"]["black_hole"], true);
    // It cuts off everything behind it, perhaps the caller too: a risky change (#181).
    assert_eq!(preview["status"]["risky"], true);
    assert_eq!(preview["status"]["warnings"][0]["code"], "black_hole_infrastructure");
    assert_eq!(core.get(&path).await.1, switch, "a preview changes nothing");

    let (status, applied) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;
    assert_eq!(status, 201, "{applied}");
    let window = applied["status"]["pending"]["id"].clone();
    assert_eq!(core.get("/api/v1/changesets/pending").await.1["id"], window, "pending in the confirm window");
    assert_eq!(core.get(&path).await.1["spec"]["black_hole"], true);
    assert_eq!(core.mock.reachability().unwrap().black_hole, ["02:00:00:00:00:21"]);

    core.patch(&path, json!({ "spec": { "name": "Hall switch" } })).await;
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let summaries: Vec<&str> =
        revisions["items"].as_array().unwrap().iter().map(|r| r["status"]["summary"].as_str().unwrap()).collect();
    assert_eq!(
        summaries,
        [
            "Renamed switch \"hall-switch\" to \"Hall switch\"",
            "Moved switch \"hall-switch\" to Black hole",
            "Activated"
        ]
    );
}

#[tokio::test]
async fn moving_a_switch_into_the_black_hole_opens_the_confirm_window_and_taking_it_out_does_not() {
    let mut core = TestCore::activated().await;
    let (_, path) = found_switch(&mut core).await;

    let (status, _) = core.patch(&path, json!({ "spec": { "black_hole": true } })).await;
    assert_eq!(status, 200);
    let (status, window) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(status, 200, "{window}");
    assert_eq!(core.mock.reachability().unwrap().black_hole, ["02:00:00:00:00:21"], "applied at once");
    let (status, _) = core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await;
    assert_eq!(status, 204);

    let (status, _) = core.patch(&path, json!({ "spec": { "black_hole": false } })).await;
    assert_eq!(status, 200);
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404, "nothing pending");
}

#[tokio::test]
async fn an_access_point_that_asked_for_an_address_is_listed_only_as_infrastructure_once_it_answers_as_one() {
    let mut core = TestCore::signed_in().await;
    core.report_lease("02:00:00:00:00:22", "attic-ap").await;
    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;

    core.heard_answering().await;

    assert_eq!(core.get("/api/v1/devices").await.1, json!({ "items": [] }));
    assert_eq!(names(&core.get("/api/v1/infrastructure").await.1), ["attic-ap"]);
    // At the HAL it is placed once, as infrastructure: trusted by cable, in the Infrastructure network
    // (#203).
    assert_eq!(in_group(&core, "infrastructure"), ["02:00:00:00:00:22"]);
    assert_eq!(in_setup(&core), Vec::<String>::new());
    assert_eq!(core.mock.reachability().unwrap().black_hole, Vec::<String>::new());
}

#[tokio::test]
async fn a_switch_reached_by_cable_is_untrusted_on_request_as_a_risky_change_stays_so_heard_again_and_trust_brings_it_back()
 {
    let mut core = TestCore::activated().await;
    let (switch, path) = found_switch(&mut core).await;
    core.mock.report(Observation::presence(Presence::online(HALL_SWITCH, Some("127.0.5.2".into()))));
    core.mock.report(heard(&[(HALL_SWITCH, 3)]));
    core.get_until(&path, |item| item["status"]["online"] == true).await;
    trust(&core, &path).await;
    assert_eq!(core.mock.networks().unwrap().trunks, [3]);
    let operations = json!([{ "op": "update_infrastructure", "id": switch["id"], "spec": { "trusted": false } }]);

    let (status, preview) =
        core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["status"]["summary"], "Untrusted switch \"hall-switch\"");
    // Its port loses the trunk, which may cut off what is behind it, perhaps the caller: risky (#208).
    assert_eq!(preview["status"]["risky"], true);
    assert_eq!(preview["status"]["warnings"][0]["code"], "untrust_infrastructure");

    let (status, untrusted) = core.patch(&path, json!({ "spec": { "trusted": false } })).await;
    assert_eq!((status, &untrusted["spec"]["trusted"]), (200, &json!(false)), "{untrusted}");
    assert_eq!(untrusted["status"]["hand_setup"], Value::Null, "no steps while it is untrusted (#191)");
    assert_eq!(untrusted["status"]["needs_trust"], false, "the owner decided");
    assert_eq!(core.mock.networks().unwrap().trunks, Vec::<u32>::new(), "its port loses the trunk");
    let (_, window) = core.get("/api/v1/changesets/pending").await;
    let (status, _) = core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await;
    assert_eq!(status, 204);

    // Heard again, it stays untrusted.
    core.heard_answering().await;
    core.mock.report(heard(&[(HALL_SWITCH, 3)]));
    assert_eq!(core.get(&path).await.1["spec"]["trusted"], false);

    let (status, trusted) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!((status, &trusted["spec"]["trusted"]), (200, &json!(true)));
    assert!(trusted["status"]["hand_setup"].is_object());
    assert_eq!(core.mock.networks().unwrap().trunks, [3]);
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404, "trusting it cuts nobody off");
}
