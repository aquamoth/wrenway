//! The wiring the API shows: the appliance's ports in `/api/v1/infrastructure`, the inferred
//! switches, `/api/v1/links`, and each device's attachment point, separation and Wi-Fi signal.

use serde_json::{Value, json};

use wrenway_hal::{Heard, HeardAddress, Observation, PortSpeed, Presence};

use crate::support::{Agent, Kind, Neighbour, Port, TestCore, bytes};

const TABLET: &str = "02:00:00:00:00:01";
pub(crate) const LAPTOP: &str = "02:00:00:00:00:02";
pub(crate) const DESKTOP: &str = "02:00:00:00:00:03";
const A_VIRTUAL_MACHINE: &str = "02:00:00:00:00:99";
pub(crate) const HALL_SWITCH: &str = "02:00:00:00:00:21";

pub(crate) fn heard(on: &[(&str, u32)]) -> Observation {
    let addresses = on.iter().map(|(a, port)| HeardAddress { hardware_address: a.to_string(), port: *port }).collect();
    Observation::heard(Heard { addresses })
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
async fn the_household() -> (TestCore, Value) {
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    let tablet = core.report_lease(TABLET, "tablet").await;
    core.report_lease(LAPTOP, "laptop").await;
    core.report_lease(DESKTOP, "desktop").await;
    core.answering("127.0.5.2", Kind::Switch, HALL_SWITCH, "hall-switch", "Example GS-8").await;
    core.scanned().await;
    let (_, list) = core.get("/api/v1/infrastructure").await;
    let switch = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == "hall-switch").unwrap();
    let path = format!("/api/v1/infrastructure/{}", switch["id"].as_str().unwrap());
    core.post(&format!("{path}/check"), json!({})).await;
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
    assert_eq!(router["spec"], json!({ "kind": "appliance", "name": "Router", "group": null, "trusted": null }));
    assert_eq!(router["status"]["online"], true);
    assert_eq!(
        router["status"]["ports"],
        json!([
            { "port": 1, "wan": true, "wifi": false, "speed_mbps": null, "both_can_mbps": null, "link": null, "device": null, "role": null },
            {
                "port": 2, "wan": false, "wifi": false, "speed_mbps": 1000, "both_can_mbps": 1000, "link": null,
                "device": tablet["id"], "role": null
            },
            {
                "port": 3, "wan": false, "wifi": false, "speed_mbps": 100, "both_can_mbps": 1000,
                "link": "inferred-appliance-3", "device": null, "role": null
            },
            {
                "port": 4, "wan": false, "wifi": false, "speed_mbps": null, "both_can_mbps": null, "link": switch_id,
                "device": null, "role": null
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
        json!({ "kind": "inferred_switch", "name": "Inferred switch on port 3", "group": null, "trusted": null })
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
                "spec": { "confirmed": false },
                "status": {
                    "ends": [{ "item": "appliance", "port": 3 }, { "item": "inferred-appliance-3", "port": null }],
                    "source": "several_addresses",
                    "speed_mbps": 100,
                    "both_can_mbps": 1000,
                },
            },
            {
                "id": "appliance:4",
                "spec": { "confirmed": false },
                "status": {
                    "ends": [{ "item": "appliance", "port": 4 }, { "item": "1", "port": null }],
                    "source": "box_port",
                    "speed_mbps": null,
                    "both_can_mbps": null,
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

const DESK_SWITCH: &str = "02:00:00:00:00:22";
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
        stations: Vec::new(),
        vlans: None,
    }
}

/// Scans, checks and trusts the switch or access point named `name`, and gives its id.
pub(crate) async fn reported(core: &TestCore, name: &str) -> String {
    let (_, list) = core.get("/api/v1/infrastructure").await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["spec"]["name"] == name).unwrap();
    let id = item["id"].as_str().unwrap().to_string();
    let path = format!("/api/v1/infrastructure/{id}");
    core.post(&format!("{path}/check"), json!({})).await;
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
    core.scanned().await;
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
                "port": 1, "wan": false, "wifi": false, "speed_mbps": 100, "both_can_mbps": null, "link": null,
                "device": desktop["id"], "role": "mab"
            },
            {
                "port": 2, "wan": false, "wifi": false, "speed_mbps": 1000, "both_can_mbps": null, "link": inferred,
                "device": null, "role": "untagged"
            },
            {
                "port": 3, "wan": false, "wifi": false, "speed_mbps": 1000, "both_can_mbps": null, "link": desk,
                "device": null, "role": "trunk"
            },
            {
                "port": 4, "wan": false, "wifi": false, "speed_mbps": 1000, "both_can_mbps": null,
                "link": "appliance", "device": null, "role": "trunk"
            },
            {
                "port": 5, "wan": false, "wifi": false, "speed_mbps": null, "both_can_mbps": null, "link": null,
                "device": null, "role": "mab"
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
            "source": "box_port", "speed_mbps": 1000, "both_can_mbps": 1000,
        })
    );
    assert_eq!(
        status(format!("{hall}:3")),
        json!({
            "ends": [{ "item": hall, "port": 3 }, { "item": desk, "port": 1 }],
            "source": "lldp", "speed_mbps": 1000, "both_can_mbps": null,
        })
    );
    assert_eq!(
        status(format!("{hall}:2")),
        json!({
            "ends": [{ "item": hall, "port": 2 }, { "item": inferred, "port": null }],
            "source": "several_addresses", "speed_mbps": 1000, "both_can_mbps": null,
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
    core.scanned().await;
    let id = reported(&core, "attic-ap").await;
    core.mock.report(heard(&[(ATTIC_AP, 4), (PHONE, 4), (TABLET, 4)]));
    for address in [PHONE, TABLET] {
        core.mock.report(Observation::presence(Presence { hardware_address: address.into(), online: true }));
    }
    let path = |device: &Value| format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let phone = core.get_until(&path(&phone), |phone| phone["status"]["signal_dbm"] == -74).await;

    assert_eq!(phone["status"]["attachment_point"], json!({ "item": id, "port": null }), "on its Wi-Fi");
    assert_eq!(phone["status"]["link_speed_mbps"], json!(null));
    assert_eq!(core.get(&path(&tablet)).await.1["status"]["signal_dbm"], -41);

    // The phone leaves: offline, it has no signal, whatever the access point last told.
    core.mock.report(Observation::presence(Presence { hardware_address: PHONE.into(), online: false }));
    core.get_until(&path(&phone), |phone| phone["status"]["online"] == false).await;
    assert_eq!(core.get(&path(&phone)).await.1["status"]["signal_dbm"], json!(null));
}

// ---- the owner's say: confirming a link, and setting one by hand ----

pub(crate) const PRINTER: &str = "02:00:00:00:00:04";

/// The hall switch's ports: the desktop alone on its port 1, the desk switch on its port 3 (the two
/// name each other over LLDP), the box on its port 4, its uplink, and nothing on its port 5.
fn hall_ports(desktop_on: usize) -> Vec<Port> {
    let mut ports = vec![
        switch_port(Some(1000), &[], None),
        switch_port(Some(1000), &[], None),
        switch_port(Some(1000), &[DESK_SWITCH, PRINTER], Some((DESK_SWITCH, 1, "desk-switch"))),
        switch_port(Some(1000), &[THE_APPLIANCE], None),
        switch_port(Some(1000), &[], None),
    ];
    ports[desktop_on - 1].learned.push(bytes(DESKTOP));
    ports
}

/// An activated appliance with the household: the modem on port 1; the hall switch on the box's port
/// 4, with the desktop on its port 1 and the desk switch on its port 3; the printer on the desk switch's
/// port 2. Both switches are reported. It gives the core, the two switches' ids, and the hall switch's
/// agent, whose tables a test changes as the switch's change.
async fn two_switches() -> (TestCore, String, String, Agent) {
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    core.get_until("/api/v1/wans", |wans| wans["items"][0]["spec"]["port"] == 1).await;
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    core.report_lease(DESKTOP, "desktop").await;
    core.report_lease(PRINTER, "printer").await;
    let desk_ports = [
        switch_port(Some(1000), &[THE_APPLIANCE, HALL_SWITCH, DESKTOP], Some((HALL_SWITCH, 3, "hall-switch"))),
        switch_port(Some(1000), &[PRINTER], None),
    ];
    let hall_agent = core
        .answering_wired("127.0.5.2", Kind::Switch, HALL_SWITCH, ("hall-switch", "Example GS-5"), &hall_ports(1))
        .await;
    core.answering_wired("127.0.5.3", Kind::Switch, DESK_SWITCH, ("desk-switch", "Example GS-2"), &desk_ports).await;
    core.scanned().await;
    let hall = reported(&core, "hall-switch").await;
    let desk = reported(&core, "desk-switch").await;
    core.mock.report(heard(&[(HALL_SWITCH, 4), (DESK_SWITCH, 4), (DESKTOP, 4), (PRINTER, 4)]));
    let chain = format!("/api/v1/links/{hall}:3");
    core.get_until(&chain, |link| link["status"]["source"] == "lldp").await;
    (core, hall, desk, hall_agent)
}

pub(crate) async fn newest_summary(core: &TestCore) -> Value {
    core.get("/api/v1/revisions").await.1["items"][0]["status"]["summary"].clone()
}

#[tokio::test]
async fn the_owner_confirms_a_link_the_appliance_worked_out() {
    let (core, hall, desk, _) = two_switches().await;
    let path = format!("/api/v1/links/{hall}:3");
    assert_eq!(core.get(&path).await.1["spec"], json!({ "confirmed": false }));
    let operation = json!({ "op": "update_link", "id": format!("{hall}:3"), "spec": { "confirmed": true } });
    let (_, preview) = core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": [operation] } })).await;
    let diff = &preview["status"]["diff"];
    assert_eq!((&diff[0]["resource"], &diff[0]["id"]), (&json!("links"), &json!(format!("{hall}:3"))), "{preview}");
    assert_eq!(diff[0]["after"]["spec"], json!({ "confirmed": true }));

    let (status, link) = core.patch(&path, json!({ "spec": { "confirmed": true } })).await;

    assert_eq!(status, 200, "{link}");
    assert_eq!(link["spec"], json!({ "confirmed": true }));
    assert_eq!(link["status"]["source"], "lldp", "where the appliance worked it out from stays");
    assert_eq!(link["status"]["ends"], json!([{ "item": hall, "port": 3 }, { "item": desk, "port": 1 }]));
    assert_eq!(core.get(&path).await.1, link);
    assert_eq!(core.get("/api/v1/links/appliance:4").await.1["spec"], json!({ "confirmed": false }));
    assert_eq!(
        newest_summary(&core).await,
        r#"Confirmed the link from port 3 of switch "hall-switch" to port 1 of switch "desk-switch""#
    );

    // Confirming it again changes nothing; taking it back does.
    let revisions = core.get("/api/v1/revisions").await.1["items"].as_array().unwrap().len();
    assert_eq!(core.patch(&path, json!({ "spec": { "confirmed": true } })).await.0, 200);
    assert_eq!(core.get("/api/v1/revisions").await.1["items"].as_array().unwrap().len(), revisions);
    let (_, link) = core.patch(&path, json!({ "spec": { "confirmed": false } })).await;
    assert_eq!(link["spec"], json!({ "confirmed": false }));
    let (status, refusal) = core.patch("/api/v1/links/appliance:2", json!({ "spec": { "confirmed": true } })).await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_link")));
}

#[tokio::test]
async fn the_owner_sets_a_link_by_hand_where_the_appliance_got_it_wrong() {
    // The desk switch's cable is on the hall switch's port 5, whatever LLDP says.
    let (core, hall, desk, _) = two_switches().await;
    let mut live = core.live().await;
    live.subscribe("links").await;
    live.next().await;

    let ends = json!([{ "item": hall, "port": 5 }, { "item": desk, "port": 1 }]);
    let (status, link) = core.post("/api/v1/links", json!({ "spec": { "ends": ends } })).await;

    assert_eq!(status, 201, "{link}");
    assert_eq!(
        link,
        json!({
            "id": format!("{hall}:5"),
            "spec": { "confirmed": true },
            "status": { "ends": ends, "source": "by_hand", "speed_mbps": 1000, "both_can_mbps": null },
        })
    );
    let (_, links) = core.get("/api/v1/links").await;
    let ids: Vec<&str> = links["items"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["appliance:4".to_string(), format!("{hall}:5")], "the link it took the place of is gone");
    let (_, switch) = core.get(&format!("/api/v1/infrastructure/{hall}")).await;
    assert_eq!(
        (&switch["status"]["ports"][2]["link"], &switch["status"]["ports"][4]["link"]),
        (&Value::Null, &json!(desk))
    );
    assert_eq!(
        newest_summary(&core).await,
        r#"Set the link from port 5 of switch "hall-switch" to port 1 of switch "desk-switch" by hand"#
    );
    let heard = live.next().await;
    assert_eq!((heard["topic"].as_str(), heard["items"].as_array().map(Vec::len)), (Some("links"), Some(2)));

    // It stays confirmed: it can't be unconfirmed, only set again, or rolled back.
    let (status, refusal) =
        core.patch(&format!("/api/v1/links/{hall}:5"), json!({ "spec": { "confirmed": false } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("set_by_hand")));
}

#[tokio::test]
async fn a_link_set_by_hand_survives_a_new_reading() {
    let (mut core, hall, desk, hall_agent) = two_switches().await;
    let ends = json!([{ "item": hall, "port": 5 }, { "item": desk, "port": 1 }]);
    assert_eq!(core.post("/api/v1/links", json!({ "spec": { "ends": ends } })).await.0, 201);

    // The desktop moves to the hall switch's port 2, and the switches are read again; LLDP still has
    // the desk switch on port 3.
    let moved = Agent::wired(Kind::Switch, bytes(HALL_SWITCH), "hall-switch", "Example GS-5", &hall_ports(2));
    hall_agent.replace(&moved);
    core.scanned().await;
    let desktop = core.report_lease(DESKTOP, "desktop").await;
    let desktop = format!("/api/v1/devices/{}", desktop["id"].as_str().unwrap());
    core.get_until(&desktop, |d| d["status"]["attachment_point"] == json!({ "item": hall, "port": 2 })).await;

    let (_, links) = core.get("/api/v1/links").await;
    let ids: Vec<&str> = links["items"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["appliance:4".to_string(), format!("{hall}:5")]);
    assert_eq!(core.get(&format!("/api/v1/links/{hall}:5")).await.1["status"]["source"], "by_hand");
    core.stop_answering();
}

#[tokio::test]
async fn a_link_is_set_by_hand_only_between_ports_it_can_run_between() {
    let (core, hall, desk, _) = two_switches().await;
    let refused = |ends: Value| {
        let core = &core;
        async move {
            let (status, refusal) = core.post("/api/v1/links", json!({ "spec": { "ends": ends } })).await;
            (status, refusal["code"].as_str().unwrap_or_default().to_string())
        }
    };

    let wan = refused(json!([{ "item": "appliance", "port": 1 }, { "item": hall, "port": 4 }])).await;
    assert_eq!(wan, (422, "invalid_link".into()), "the WAN's port leads to the internet");
    let no_such_port = refused(json!([{ "item": hall, "port": 9 }, { "item": desk, "port": 1 }])).await;
    assert_eq!(no_such_port, (422, "invalid_link".into()));
    let within = refused(json!([{ "item": hall, "port": 2 }, { "item": hall, "port": 5 }])).await;
    assert_eq!(within, (422, "invalid_link".into()));
    let inferred = refused(json!([{ "item": "appliance", "port": 2 }, { "item": "inferred-appliance-2" }])).await;
    assert_eq!(inferred, (422, "invalid_link".into()));
    let nothing = refused(json!([{ "item": "appliance", "port": 2 }, { "item": "9", "port": 1 }])).await;
    assert_eq!(nothing, (404, "no_such_infrastructure".into()));
    let desk_path = format!("/api/v1/infrastructure/{desk}");
    assert_eq!(core.patch(&desk_path, json!({ "spec": { "group": "black_hole" } })).await.0, 200);
    let unknown = refused(json!([{ "item": hall, "port": 5 }, { "item": desk, "port": 1 }])).await;
    assert_eq!(unknown, (422, "not_reported".into()), "a switch in the Black hole is no switch the router knows");
}
