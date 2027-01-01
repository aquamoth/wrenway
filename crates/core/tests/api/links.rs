//! The wiring the API shows: the appliance's ports in `/api/v1/infrastructure`, the inferred
//! switches, `/api/v1/links`, and each device's attachment point, separation and Wi-Fi signal.

use serde_json::{Value, json};

use wrenway_hal::{Heard, HeardAddress, Observation, PortSpeed, Presence};

use wrenway_core::engine::SETTLE;
use wrenway_snmp::Agent;

use crate::support::{Kind, Neighbour, Port, TestCore, bytes};

const TABLET: &str = "02:00:00:00:00:01";
pub(crate) const LAPTOP: &str = "02:00:00:00:00:02";
pub(crate) const DESKTOP: &str = "02:00:00:00:00:03";
const A_VIRTUAL_MACHINE: &str = "02:00:00:00:00:99";
pub(crate) const HALL_SWITCH: &str = "02:00:00:00:00:21";

pub(crate) fn heard(on: &[(&str, u32)]) -> Observation {
    let addresses = on.iter().map(|(a, port)| HeardAddress::on_port(a.to_string(), *port)).collect();
    Observation::heard(Heard { addresses, ..Heard::default() })
}

fn running(port: u32, speed: u32, both_can: u32) -> Observation {
    Observation::port_speed(PortSpeed {
        port,
        speed_mbps: Some(speed),
        advertised_mbps: vec![1000, 100, 10],
        partner_mbps: [both_can, 100, 10].into(),
    })
}

fn item<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["items"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap_or_else(|| panic!("no {id} in {list}"))
}

/// The household: the modem on port 1; the tablet alone on port 2; the laptop and a computer running a
/// virtual machine behind an unmanaged switch on port 3, whose cable runs at 100 Mbit/s although both
/// ends can do 1 Gbit/s; the hall switch, set up by hand and trusted, with the desktop behind it, on
/// port 4.
pub(crate) async fn the_household() -> (TestCore, Value) {
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    let tablet = core.report_lease(TABLET, "tablet").await;
    core.report_lease(LAPTOP, "laptop").await;
    core.report_lease(DESKTOP, "desktop").await;
    core.answering("127.0.5.2", Kind::Switch, HALL_SWITCH, "hall-switch", "Example GS-8").await;
    core.heard_answering().await;
    let (_, list) = core.get("/api/v1/infrastructure").await;
    let switch = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == "hall-switch").unwrap();
    let path = format!("/api/v1/infrastructure/{}", switch["id"].as_str().unwrap());
    let (status, _) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!(status, 200, "trusting the hall switch");
    core.mock.report(running(2, 1000, 1000));
    core.mock.report(running(3, 100, 1000));
    core.mock.report(heard(&[(TABLET, 2), (LAPTOP, 3), (A_VIRTUAL_MACHINE, 3), (HALL_SWITCH, 4), (DESKTOP, 4)]));
    core.get_until("/api/v1/links", |links| links["items"].as_array().unwrap().len() == 2).await;
    core.get_until("/api/v1/infrastructure/appliance", |router| router["status"]["ports"][2]["speed_mbps"] == 100)
        .await;
    (core, tablet)
}

#[tokio::test]
async fn the_router_lists_its_ports_with_their_speeds_and_what_is_on_each() {
    let (core, tablet) = the_household().await;

    let (status, router) = core.get("/api/v1/infrastructure/appliance").await;

    assert_eq!(status, 200);
    let switch_id = item(&core.get("/api/v1/infrastructure").await.1, "1")["id"].clone();
    assert_eq!(
        router["spec"],
        json!({ "kind": "appliance", "name": "Router", "black_hole": null, "trusted": null, "poe_off": [] })
    );
    assert_eq!(router["status"]["online"], true);
    assert_eq!(
        router["status"]["ports"],
        json!([
            { "port": 1, "wan": true, "wifi": false, "connected": null, "speed_mbps": null, "both_can_mbps": null, "link": null, "device": null, "role": null, "poe": null, "traffic": null },
            {
                "port": 2, "wan": false, "wifi": false, "connected": true, "speed_mbps": 1000, "both_can_mbps": 1000, "link": null,
                "device": tablet["id"], "role": null, "poe": null, "traffic": null
            },
            {
                "port": 3, "wan": false, "wifi": false, "connected": true, "speed_mbps": 100, "both_can_mbps": 1000,
                "link": "inferred-appliance-3", "device": null, "role": null, "poe": null, "traffic": null
            },
            {
                "port": 4, "wan": false, "wifi": false, "connected": null, "speed_mbps": null, "both_can_mbps": null, "link": switch_id,
                "device": null, "role": null, "poe": null, "traffic": null
            },
        ])
    );
}

#[tokio::test]
async fn several_addresses_behind_a_port_are_an_inferred_switch_of_its_own_kind() {
    let (core, _) = the_household().await;

    let (status, inferred) = core.get("/api/v1/infrastructure/inferred-appliance-3").await;

    assert_eq!(status, 200);
    assert_eq!(
        inferred["spec"],
        json!({ "kind": "inferred_switch", "name": "Inferred switch on port 3", "black_hole": null, "trusted": null, "poe_off": [] })
    );
    assert_eq!(inferred["status"]["ports"], json!([]), "nobody can tell its ports");
    let (status, refusal) =
        core.patch("/api/v1/infrastructure/inferred-appliance-3", json!({ "spec": { "name": "Desk" } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("not_set_up_by_hand")));
    let (status, refusal) = core.post("/api/v1/infrastructure/appliance/check", json!({})).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("not_set_up_by_hand")));
}

#[tokio::test]
async fn the_links_are_listed_with_their_ends_their_source_and_their_speed() {
    let (core, _) = the_household().await;

    let (status, links) = core.get("/api/v1/links").await;

    assert_eq!(status, 200);
    assert_eq!(
        links,
        json!({ "items": [
            {
                "id": "appliance:3",
                "status": {
                    "ends": [{ "item": "appliance", "port": 3 }, { "item": "inferred-appliance-3", "port": null }],
                    "source": "several_addresses",
                    "speed_mbps": 100,
                    "both_can_mbps": 1000,
                    "signal_dbm": null,
                },
            },
            {
                "id": "appliance:4",
                "status": {
                    "ends": [{ "item": "appliance", "port": 4 }, { "item": "1", "port": null }],
                    "source": "box_port",
                    "speed_mbps": null,
                    "both_can_mbps": null,
                    "signal_dbm": null,
                },
            },
        ]})
    );
    assert_eq!(core.get("/api/v1/links/appliance:4").await, (200, links["items"][1].clone()));
    let (status, refusal) = core.get("/api/v1/links/appliance:2").await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_link")), "a device has no link");
}

#[tokio::test]
async fn each_device_has_its_attachment_point_its_separation_and_its_link_speed() {
    let (core, _) = the_household().await;

    let (_, devices) = core.get("/api/v1/devices").await;
    let device = |mac: &str| {
        let found = devices["items"].as_array().unwrap().iter().find(|d| d["status"]["hardware_addresses"][0] == mac);
        let status = &found.unwrap()["status"];
        (status["attachment_point"].clone(), status["separation"].clone(), status["link_speed_mbps"].clone())
    };

    assert_eq!(device(TABLET), (json!({ "item": "appliance", "port": 2 }), json!("strong"), json!(1000)));
    assert_eq!(
        device(LAPTOP),
        (json!({ "item": "inferred-appliance-3", "port": null }), json!("weak"), Value::Null),
        "behind an inferred switch"
    );
    assert_eq!(
        device(DESKTOP),
        (json!({ "item": "1", "port": null }), json!("weak"), Value::Null),
        "behind the hall switch, on the LAN untagged"
    );
}

#[tokio::test]
async fn the_links_arrive_on_the_live_updates_and_again_when_they_change() {
    let (core, _) = the_household().await;
    let mut live = core.live().await;
    live.subscribe("links").await;
    let snapshot = live.next().await;
    assert_eq!((snapshot["topic"].as_str(), snapshot["kind"].as_str()), (Some("links"), Some("snapshot")));
    assert_eq!(snapshot["items"], core.get("/api/v1/links").await.1["items"]);

    // The laptop moves to port 2, next to the tablet: an inferred switch there now, none on port 3
    // but the virtual machine's host.
    core.mock.report(heard(&[(TABLET, 2), (LAPTOP, 2), (A_VIRTUAL_MACHINE, 3), (HALL_SWITCH, 4), (DESKTOP, 4)]));

    let next = live.next().await;
    assert_eq!((next["topic"].as_str(), next["kind"].as_str()), (Some("links"), Some("snapshot")));
    let ids: Vec<&str> = next["items"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["appliance:2", "appliance:4"]);
}

pub(crate) const DESK_SWITCH: &str = "02:00:00:00:00:22";
/// The appliance's own address on the LAN, which its switches learn on their uplinks.
pub(crate) const THE_APPLIANCE: &str = "02:00:00:00:00:fe";

/// A port of a switch, running at `speed`, that learned `learned` and hears `neighbour` over LLDP.
pub(crate) fn switch_port(speed: Option<u32>, learned: &[&str], neighbour: Option<(&str, u32, &str)>) -> Port {
    Port {
        speed_mbps: speed,
        wifi: false,
        learned: learned.iter().map(|a| bytes(a)).collect(),
        neighbour: neighbour.map(|(chassis, port, name)| Neighbour {
            chassis: bytes(chassis),
            port,
            name: name.into(),
        }),
        ..Port::default()
    }
}

/// Trusts the switch or access point named `name`, and gives its id.
pub(crate) async fn reported(core: &TestCore, name: &str) -> String {
    let (_, list) = core.get("/api/v1/infrastructure").await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == name).unwrap();
    let id = item["id"].as_str().unwrap().to_string();
    let path = format!("/api/v1/infrastructure/{id}");
    let (status, _) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!(status, 200, "trusting {name}");
    id
}

#[tokio::test]
async fn a_reported_switch_lists_its_ports_with_their_links_and_speeds() {
    // The hall switch on the box's port 4 by its port 4: the desktop alone on its port 1, at 100
    // Mbit/s; an unmanaged switch with the laptop and a virtual machine on its port 2; the desk switch,
    // reported too, on its port 3, the two naming each other over LLDP; the box on its port 4, its
    // uplink; nothing on its port 5.
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    let desktop = core.report_lease(DESKTOP, "desktop").await;
    let laptop = core.report_lease(LAPTOP, "laptop").await;
    let hall_ports = [
        switch_port(Some(100), &[DESKTOP], None),
        switch_port(Some(1000), &[LAPTOP, A_VIRTUAL_MACHINE], None),
        switch_port(Some(1000), &[DESK_SWITCH], Some((DESK_SWITCH, 1, "desk-switch"))),
        switch_port(Some(1000), &[THE_APPLIANCE], None),
        switch_port(None, &[], None),
    ];
    let desk_ports = [
        switch_port(Some(1000), &[THE_APPLIANCE, HALL_SWITCH], Some((HALL_SWITCH, 3, "hall-switch"))),
        switch_port(None, &[], None),
    ];
    core.answering_wired("127.0.5.2", Kind::Switch, HALL_SWITCH, ("hall-switch", "Example GS-5"), &hall_ports).await;
    core.answering_wired("127.0.5.3", Kind::Switch, DESK_SWITCH, ("desk-switch", "Example GS-2"), &desk_ports).await;
    core.heard_answering().await;
    let hall = reported(&core, "hall-switch").await;
    let desk = reported(&core, "desk-switch").await;
    core.mock.report(running(4, 1000, 1000));
    core.mock.report(heard(&[(HALL_SWITCH, 4), (DESK_SWITCH, 4), (DESKTOP, 4), (LAPTOP, 4), (A_VIRTUAL_MACHINE, 4)]));
    let path = format!("/api/v1/infrastructure/{hall}");

    let switch =
        core.get_until(&path, |switch| switch["status"]["ports"].as_array().is_some_and(|p| p.len() == 5)).await;

    let inferred = format!("inferred-{hall}-2");
    assert_eq!(
        switch["status"]["ports"],
        json!([
            {
                "port": 1, "wan": false, "wifi": false, "connected": true, "speed_mbps": 100, "both_can_mbps": null, "link": null,
                "device": desktop["id"], "role": "mab", "poe": null, "traffic": null
            },
            {
                "port": 2, "wan": false, "wifi": false, "connected": true, "speed_mbps": 1000, "both_can_mbps": null, "link": inferred,
                "device": null, "role": "untagged", "poe": null, "traffic": null
            },
            {
                "port": 3, "wan": false, "wifi": false, "connected": true, "speed_mbps": 1000, "both_can_mbps": null, "link": desk,
                "device": null, "role": "trunk", "poe": null, "traffic": null
            },
            {
                "port": 4, "wan": false, "wifi": false, "connected": true, "speed_mbps": 1000, "both_can_mbps": null,
                "link": "appliance", "device": null, "role": "trunk", "poe": null, "traffic": null
            },
            {
                "port": 5, "wan": false, "wifi": false, "connected": null, "speed_mbps": null, "both_can_mbps": null, "link": null,
                "device": null, "role": "mab", "poe": null, "traffic": null
            },
        ])
    );
    let (_, links) = core.get("/api/v1/links").await;
    let status = |id: String| {
        let link = links["items"].as_array().unwrap().iter().find(|l| l["id"] == id.as_str());
        link.unwrap_or_else(|| panic!("no link {id} in {links}"))["status"].clone()
    };
    assert_eq!(
        status("appliance:4".into()),
        json!({
            "ends": [{ "item": "appliance", "port": 4 }, { "item": hall, "port": 4 }],
            "source": "box_port", "speed_mbps": 1000, "both_can_mbps": 1000, "signal_dbm": null,
        })
    );
    assert_eq!(
        status(format!("{hall}:3")),
        json!({
            "ends": [{ "item": hall, "port": 3 }, { "item": desk, "port": 1 }],
            "source": "lldp", "speed_mbps": 1000, "both_can_mbps": null, "signal_dbm": null,
        })
    );
    assert_eq!(
        status(format!("{hall}:2")),
        json!({
            "ends": [{ "item": hall, "port": 2 }, { "item": inferred, "port": null }],
            "source": "several_addresses", "speed_mbps": 1000, "both_can_mbps": null, "signal_dbm": null,
        })
    );
    let (_, item) = core.get(&format!("/api/v1/infrastructure/{inferred}")).await;
    assert_eq!(item["spec"]["name"], "Inferred switch on port 2 of hall-switch");
    let (_, desktop) = core.get(&format!("/api/v1/devices/{}", desktop["id"].as_str().unwrap())).await;
    assert_eq!(
        (
            &desktop["status"]["attachment_point"],
            &desktop["status"]["separation"],
            &desktop["status"]["link_speed_mbps"]
        ),
        (&json!({ "item": hall, "port": 1 }), &json!("weak"), &json!(100))
    );
    let (_, laptop) = core.get(&format!("/api/v1/devices/{}", laptop["id"].as_str().unwrap())).await;
    assert_eq!(laptop["status"]["attachment_point"], json!({ "item": inferred, "port": null }));
}

// ---- Wi-Fi clients and their signal (#155) ----

const ATTIC_AP: &str = "02:00:00:00:00:23";
const PHONE: &str = "02:00:00:00:00:05";
const LANDING_EXTENDER: &str = "02:00:00:00:00:24";
const LANDING_SWITCH: &str = "02:00:00:00:00:25";

#[tokio::test]
async fn a_device_on_an_access_points_wifi_has_the_signal_the_access_point_lists_while_it_is_online() {
    // The attic access point on the box's port 4 by its port 1, a RouterOS one that lists its Wi-Fi
    // clients: the phone far off, at -74 dBm, and the tablet close by.
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    let phone = core.report_lease(PHONE, "phone").await;
    let tablet = core.report_lease(TABLET, "tablet").await;
    let radio = Port {
        wifi: true,
        stations: vec![(bytes(PHONE), -74), (bytes(TABLET), -41)],
        ..switch_port(None, &[PHONE, TABLET], None)
    };
    let attic_ports = [switch_port(Some(1000), &[THE_APPLIANCE], None), radio];
    core.answering_wired("127.0.5.2", Kind::AccessPoint, ATTIC_AP, ("attic-ap", "Example AP-2"), &attic_ports).await;
    core.heard_answering().await;
    let id = reported(&core, "attic-ap").await;
    core.mock.report(heard(&[(ATTIC_AP, 4), (PHONE, 4), (TABLET, 4)]));
    for address in [PHONE, TABLET] {
        core.mock.report(Observation::presence(Presence::online(address, None)));
    }
    let path = |device: &Value| format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let phone = core.get_until(&path(&phone), |phone| phone["status"]["signal_dbm"] == -74).await;

    assert_eq!(phone["status"]["attachment_point"], json!({ "item": id, "port": null }), "on its Wi-Fi");
    assert_eq!(phone["status"]["link_speed_mbps"], json!(null));
    assert_eq!(core.get(&path(&tablet)).await.1["status"]["signal_dbm"], -41);

    // The phone leaves: offline, it has no signal, whatever the access point last told.
    core.mock.report(Observation::presence(Presence::offline(PHONE)));
    core.get_until(&path(&phone), |phone| phone["status"]["online"] == false).await;
    assert_eq!(core.get(&path(&phone)).await.1["status"]["signal_dbm"], json!(null));
}

// ---- links are only what the appliance worked out (#160) ----

pub(crate) const PRINTER: &str = "02:00:00:00:00:04";

pub(crate) async fn newest_summary(core: &TestCore) -> Value {
    core.get("/api/v1/revisions").await.1["items"][0]["status"]["summary"].clone()
}

#[tokio::test]
async fn nobody_sets_or_confirms_a_link() {
    let (core, _) = the_household().await;

    let ends = json!([{ "item": "appliance", "port": 4 }, { "item": "1", "port": 1 }]);
    let (status, _) = core.post("/api/v1/links", json!({ "spec": { "ends": ends } })).await;
    assert_eq!(status, 405, "no link is set by hand");
    let (status, _) = core.patch("/api/v1/links/appliance:3", json!({ "spec": { "confirmed": true } })).await;
    assert_eq!(status, 405, "nor confirmed");
    let (status, refusal) = core
        .post(
            "/api/v1/changesets",
            json!({ "spec": { "operations": [{ "op": "create_link", "spec": { "ends": ends } }] } }),
        )
        .await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_request")), "nor in a changeset");
}

// ---- trust goes outward, one hop at a time (#175) ----

#[tokio::test]
async fn an_extender_on_an_access_points_wifi_and_a_switch_behind_it_wait_for_the_owners_trust_outward() {
    // The attic access point on the box's port 4 by its port 1, cabled, listing the landing extender
    // among its Wi-Fi clients; the landing switch on the extender's cable, which the extender learned
    // there. The router reads all three, to place them.
    let mut core = TestCore::signed_in().await;
    let radio = Port {
        wifi: true,
        stations: vec![(bytes(LANDING_EXTENDER), -67)],
        ..switch_port(None, &[LANDING_EXTENDER, LANDING_SWITCH], None)
    };
    let attic_ports = [switch_port(Some(1000), &[THE_APPLIANCE], None), radio];
    core.answering_wired("127.0.5.3", Kind::AccessPoint, ATTIC_AP, ("attic-ap", "Example AP-2"), &attic_ports).await;
    let extender_radio = Port { wifi: true, ..switch_port(None, &[THE_APPLIANCE, ATTIC_AP], None) };
    let extender_ports = [switch_port(Some(1000), &[LANDING_SWITCH], None), extender_radio];
    let extender = ("landing-extender", "Example AP-2");
    core.answering_wired("127.0.5.4", Kind::AccessPoint, LANDING_EXTENDER, extender, &extender_ports).await;
    core.answering("127.0.5.5", Kind::Switch, LANDING_SWITCH, "landing-switch", "Example GS-4").await;
    core.heard_answering().await;
    core.mock.report(heard(&[(ATTIC_AP, 4), (LANDING_EXTENDER, 4), (LANDING_SWITCH, 4)]));
    let (_, list) = core.get("/api/v1/infrastructure").await;
    let id = |name: &str| {
        let item = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == name).unwrap();
        item["id"].as_str().unwrap().to_string()
    };
    let (attic, landing, switch) = (id("attic-ap"), id("landing-extender"), id("landing-switch"));
    let path = |id: &str| format!("/api/v1/infrastructure/{id}");

    // Reached over Wi-Fi, the extender and the switch behind it wait for the owner's trust (#203).
    for id in [&landing, &switch] {
        let item = core.get_until(&path(id), |item| item["status"]["over_wifi"] == true).await;
        assert_eq!((&item["spec"]["trusted"], &item["status"]["hand_setup"]), (&json!(false), &Value::Null), "{id}");
    }
    let links = core.get("/api/v1/links").await.1;
    let up = |id: &str| {
        links["items"].as_array().unwrap().iter().find(|l| l["status"]["ends"][1]["item"] == id).unwrap().clone()
    };
    assert_eq!(
        (&up(&landing)["status"]["source"], &up(&landing)["status"]["ends"][0]["item"]),
        (&json!("wifi_client"), &json!(attic))
    );
    assert_eq!(up(&switch)["status"]["ends"][0]["item"], json!(landing), "behind the extender, not off the router");
    // The attic access point, reached by cable, is trusted from the moment it is found.
    let item = core.get(&path(&attic)).await.1;
    assert_eq!((&item["spec"]["trusted"], &item["status"]["over_wifi"]), (&json!(true), &json!(false)));

    let (status, refusal) = core.patch(&path(&switch), json!({ "spec": { "trusted": true } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("behind_untrusted")));
    assert_eq!(
        refusal["message"],
        "\"landing-switch\" is behind \"landing-extender\", which isn't trusted yet: trust \"landing-extender\" first."
    );

    reported(&core, "landing-extender").await;
    reported(&core, "landing-switch").await;
    let (status, untrusted) = core.patch(&path(&landing), json!({ "spec": { "trusted": false } })).await;
    assert_eq!(
        (status, &untrusted["spec"]["trusted"]),
        (200, &json!(false)),
        "the owner's trust is the owner's to take back"
    );
}

// ---- a device that turns up or moves behind a switch is placed within seconds (#182) ----

const TV: &str = "02:00:00:00:00:31";
const E_READER: &str = "02:00:00:00:00:32";

/// The hall switch's four ports, trusted, on the box's port 4 by its port 4, with `on` learned on
/// the ports given; the appliance and the tablet, on the box's port 2, on its uplink.
fn hall_ports(on: &[(&str, u32)]) -> Vec<Port> {
    (1..=4)
        .map(|port| match port {
            4 => switch_port(Some(1000), &[THE_APPLIANCE, TABLET], None),
            _ => {
                let here: Vec<&str> = on.iter().filter(|(_, p)| *p == port).map(|(a, _)| *a).collect();
                switch_port(if here.is_empty() { None } else { Some(1000) }, &here, None)
            }
        })
        .collect()
}

/// Lets the readings the setup started end: one a second after someone turned up behind the switch
/// ([`SETTLE`]), and the router reads a local agent in milliseconds.
async fn reads_settled() {
    tokio::time::sleep(SETTLE * 2).await;
}

/// The device's attachment point, once it is `point`, within a few seconds; it fails otherwise.
async fn attached_within_seconds(core: &TestCore, id: &str, point: Value) {
    let path = format!("/api/v1/devices/{id}");
    for _ in 0..60 {
        let (_, device) = core.get(&path).await;
        if device["status"]["attachment_point"] == point {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let (_, device) = core.get(&path).await;
    panic!("{id} is at {}, not at {point}, three seconds on", device["status"]["attachment_point"]);
}

#[tokio::test]
async fn a_device_moved_to_another_port_of_a_trusted_switch_is_at_its_new_port_within_seconds() {
    // The TV on the hall switch's port 1. Plugged into its port 3, it asks for its address again, as
    // a device does whose link went down and up; the router hears nothing new on its own ports.
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    let tv = core.report_lease_at(TV, "tv", "192.0.2.31").await;
    let tv = tv["id"].as_str().unwrap().to_string();
    let hall = core
        .answering_wired(
            "127.0.5.2",
            Kind::Switch,
            HALL_SWITCH,
            ("hall-switch", "Example GS-4"),
            &hall_ports(&[(TV, 1)]),
        )
        .await;
    core.heard_answering().await;
    let hall_id = reported(&core, "hall-switch").await;
    core.mock.report(heard(&[(TABLET, 2), (HALL_SWITCH, 4), (TV, 4)]));
    attached_within_seconds(&core, &tv, json!({ "item": hall_id, "port": 1 })).await;

    reads_settled().await;
    hall.replace(&Agent::wired(
        Kind::Switch,
        bytes(HALL_SWITCH),
        "hall-switch",
        "Example GS-4",
        &hall_ports(&[(TV, 3)]),
    ));
    // Its switch's table changed, and nothing else tells the router yet.
    reads_settled().await;
    attached_within_seconds(&core, &tv, json!({ "item": hall_id, "port": 1 })).await;
    // It asks again, as the HAL hears it (contract 30), and gets the address it had.
    core.mock.report(Observation::lease(wrenway_hal::Lease {
        hardware_address: TV.into(),
        ip_address: "192.0.2.31".into(),
        hostname: Some("tv".into()),
        granted: Some(wrenway_hal::Time("2030-01-07T12:00:00Z".parse().unwrap())),
        asked_again: true,
        client: None,
    }));

    attached_within_seconds(&core, &tv, json!({ "item": hall_id, "port": 3 })).await;
    let (_, switch) = core.get(&format!("/api/v1/infrastructure/{hall_id}")).await;
    let devices: Vec<&Value> = switch["status"]["ports"].as_array().unwrap().iter().map(|p| &p["device"]).collect();
    assert_eq!(devices, [&Value::Null, &Value::Null, &json!(tv), &Value::Null]);
}

#[tokio::test]
async fn a_device_first_heard_behind_a_trusted_switch_is_at_its_port_within_seconds() {
    // The e-reader joins the hall switch's port 2 after its last reading: the router hears it on its
    // own port 4 for the first time.
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    let hall = core
        .answering_wired("127.0.5.2", Kind::Switch, HALL_SWITCH, ("hall-switch", "Example GS-4"), &hall_ports(&[]))
        .await;
    core.heard_answering().await;
    let hall_id = reported(&core, "hall-switch").await;
    core.mock.report(heard(&[(TABLET, 2), (HALL_SWITCH, 4)]));
    core.get_until("/api/v1/links", |links| links["items"].as_array().unwrap().len() == 1).await;
    reads_settled().await;

    hall.replace(&Agent::wired(
        Kind::Switch,
        bytes(HALL_SWITCH),
        "hall-switch",
        "Example GS-4",
        &hall_ports(&[(E_READER, 2)]),
    ));
    let e_reader = core.report_lease_at(E_READER, "e-reader", "192.0.2.32").await;
    core.mock.report(heard(&[(TABLET, 2), (HALL_SWITCH, 4), (E_READER, 4)]));

    attached_within_seconds(&core, e_reader["id"].as_str().unwrap(), json!({ "item": hall_id, "port": 2 })).await;
}

/// A box with a radio of its own (#275): a device the HAL hears on it is on the router's Wi-Fi, which
/// is where the map draws it, with no port and no link, and weakly separated; one on a port is as on
/// any box.
#[tokio::test]
async fn a_device_on_the_boxs_own_wifi_is_attached_to_the_router_with_no_port_and_weak_separation() {
    let core = TestCore::on_box(|hal| hal.set_radio(true, false)).await;
    let tablet = core.report_lease(TABLET, "tablet").await;
    let laptop = core.report_lease_at(LAPTOP, "laptop", "192.0.2.11").await;
    let on = vec![HeardAddress::on_wifi(TABLET), HeardAddress::on_port(LAPTOP, 2)];

    core.mock.report(Observation::heard(Heard { addresses: on, ..Heard::default() }));

    let path = |device: &Value| format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    let tablet = core.get_until(&path(&tablet), |d| d["status"]["attachment_point"] != Value::Null).await;
    assert_eq!(tablet["status"]["attachment_point"], json!({ "item": "appliance", "port": null }), "{tablet}");
    assert_eq!(tablet["status"]["separation"], "weak", "{tablet}");
    assert_eq!(tablet["status"]["signal_dbm"], Value::Null, "{tablet}");
    let laptop = core.get_until(&path(&laptop), |d| d["status"]["attachment_point"] != Value::Null).await;
    assert_eq!(laptop["status"]["attachment_point"], json!({ "item": "appliance", "port": 2 }), "{laptop}");
    assert_eq!(laptop["status"]["separation"], "strong", "{laptop}");
    let (_, links) = core.get("/api/v1/links").await;
    assert_eq!(links["items"], json!([]), "a device has no link");
    let (_, list) = core.get("/api/v1/infrastructure").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "several on the radio are no inferred switch: {list}");
}

/// A desktop with two network cards, each plugged into a port of the box, which the owner said are one
/// machine (#287): one device with two hardware addresses.
#[tokio::test]
async fn a_device_on_the_network_in_several_places_at_once_lists_each_and_is_no_anomaly() {
    const FIRST_CARD: &str = "02:00:00:00:00:31";
    const SECOND_CARD: &str = "02:00:00:00:00:32";
    let core = TestCore::start().await;
    let first = core.report_lease(FIRST_CARD, "desktop").await;
    let second = core.report_lease_at(SECOND_CARD, "desktop", "192.0.2.11").await;
    let merge = format!("/api/v1/devices/{}/merge", first["id"].as_str().unwrap());
    assert_eq!(core.post(&merge, json!({ "with": second["id"] })).await.0, 200);
    core.mock.report(running(2, 1000, 1000));
    core.mock.report(running(3, 100, 100));
    for address in [FIRST_CARD, SECOND_CARD] {
        core.mock.report(Observation::presence(Presence::online(address, None)));
    }
    core.mock.report(heard(&[(FIRST_CARD, 2), (SECOND_CARD, 3)]));

    let list = core
        .get_until("/api/v1/devices", |list| {
            list["items"][0]["status"]["attachment_points"].as_array().is_some_and(|a| a.len() == 2)
        })
        .await;

    let devices = list["items"].as_array().unwrap();
    assert_eq!(devices.len(), 1, "one device: {list}");
    let status = &devices[0]["status"];
    assert_eq!(
        status["attachment_points"],
        json!([
            { "at": { "item": "appliance", "port": 3 }, "separation": "strong", "link_speed_mbps": 100, "signal_dbm": null, "unknown": false },
            { "at": { "item": "appliance", "port": 2 }, "separation": "strong", "link_speed_mbps": 1000, "signal_dbm": null, "unknown": false },
        ]),
        "its newest card's port first"
    );
    assert_eq!(status["attachment_point"], json!({ "item": "appliance", "port": 3 }));
    assert_eq!(status["separation"], "strong");
    let (_, router) = core.get("/api/v1/infrastructure/appliance").await;
    assert_eq!(router["status"]["ports"][1]["device"], devices[0]["id"]);
    assert_eq!(router["status"]["ports"][2]["device"], devices[0]["id"]);
    assert_eq!(core.get("/api/v1/links").await.1["items"], json!([]), "no inferred switch");
    let (_, anomalies) = core.get("/api/v1/anomalies").await;
    assert_eq!(anomalies["items"], json!([]));
}
