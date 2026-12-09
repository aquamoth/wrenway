//! The plan the API shows: a reported switch's hand-setup steps and each port's role in
//! `/api/v1/infrastructure`, and `/api/v1/anomalies`, where the network doesn't carry it out, which
//! the owner may accept.

use serde_json::{Value, json};

use wrenway_hal::{Observation, PortSpeed, Presence, RadiusRequest, Time};
use wrenway_snmp::Vlans;

use crate::{
    links::{DESKTOP, HALL_SWITCH, LAPTOP, PRINTER, THE_APPLIANCE, heard, newest_summary, reported, switch_port},
    support::{Kind, TestCore},
};

const TELEVISION: &str = "02:00:00:00:00:06";

/// An activated appliance with the household: the modem on port 1; the hall switch, reported, on the
/// box's port 4 by its port 4; the desktop alone on its port 1; the laptop and the printer behind an
/// unmanaged switch on its port 2; nothing on its ports 3 and 5. Nobody has connected since the switch
/// was trusted. It gives the core and the hall switch's id.
async fn the_household() -> (TestCore, String) {
    household(None).await
}

/// The household, with the hall switch telling each of its five ports' VLAN settings as `vlans` says,
/// where it says.
async fn household(vlans: Option<[Vlans; 5]>) -> (TestCore, String) {
    let mut core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    core.get_until("/api/v1/wans", |wans| wans["items"][0]["spec"]["port"] == 1).await;
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    for (address, name) in [(DESKTOP, "desktop"), (LAPTOP, "laptop"), (PRINTER, "printer")] {
        core.report_lease(address, name).await;
    }
    let mut ports = [
        switch_port(Some(1000), &[DESKTOP], None),
        switch_port(Some(1000), &[LAPTOP, PRINTER], None),
        switch_port(None, &[], None),
        switch_port(Some(1000), &[THE_APPLIANCE], None),
        switch_port(None, &[], None),
    ];
    if let Some(vlans) = vlans {
        for (port, vlans) in ports.iter_mut().zip(vlans) {
            port.vlans = Some(vlans);
        }
    }
    core.answering_wired("127.0.5.2", Kind::Switch, HALL_SWITCH, ("hall-switch", "Example GS-5"), &ports).await;
    core.heard_answering().await;
    let hall = reported(&core, "hall-switch").await;
    // Its management is on the Infrastructure VLAN, as its last step says (#199).
    core.on_the_infrastructure_vlan("127.0.5.2").await;
    core.mock.report(heard(&[(HALL_SWITCH, 4), (DESKTOP, 4), (LAPTOP, 4), (PRINTER, 4)]));
    core.get_until("/api/v1/anomalies", |list| !list["items"].as_array().unwrap().is_empty()).await;
    (core, hall)
}

fn ids(list: &Value) -> Vec<String> {
    list["items"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect()
}

/// The device with hardware address `mac` comes online, as the HAL sees it.
fn came_online(mac: &str) -> Observation {
    Observation::presence(Presence::online(mac, None))
}

/// The household, where the desktop has come online since the hall switch was trusted, which never
/// asked the appliance's RADIUS server: it doesn't put devices on their group's VLAN.
async fn the_household_with_the_desktop_online() -> (TestCore, String) {
    let (core, hall) = the_household().await;
    core.mock.report(came_online(DESKTOP));
    core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 2).await;
    (core, hall)
}

/// The hall switch asked the appliance's RADIUS server for the desktop, on its port 1.
fn the_switch_asked_radius() -> Observation {
    Observation::radius(RadiusRequest {
        client: "127.0.5.2".into(),
        hardware_address: DESKTOP.into(),
        port: Some(1),
        port_id: None,
        seen: Time("2030-01-01T00:00:00Z".parse().unwrap()),
    })
}

#[tokio::test]
async fn a_reported_switch_has_hand_setup_steps_with_the_routers_address_and_the_radius_secret() {
    let (core, hall) = the_household().await;

    let (status, switch) = core.get(&format!("/api/v1/infrastructure/{hall}")).await;

    assert_eq!(status, 200);
    let roles: Vec<&Value> = switch["status"]["ports"].as_array().unwrap().iter().map(|p| &p["role"]).collect();
    assert_eq!(roles, [&json!("mab"), &json!("untagged"), &json!("mab"), &json!("trunk"), &json!("mab")]);
    let (_, router) = core.get("/api/v1/infrastructure/appliance").await;
    let (_, groups) = core.get("/api/v1/groups").await;
    let mut vlans: Vec<u64> =
        groups["items"].as_array().unwrap().iter().filter_map(|g| g["spec"]["vlan"].as_u64()).collect();
    vlans.sort_unstable();
    vlans.push(99);
    let steps = &switch["status"]["hand_setup"];
    let infrastructure = steps["infrastructure_subnet"].as_str().unwrap();
    let appliance = infrastructure.replace(".0/24", ".1");
    assert_eq!(
        steps,
        &json!({
            "snmp_community": steps["snmp_community"],
            "trunks": [4],
            "vlans": vlans,
            "infrastructure_vlan": 99,
            "infrastructure_subnet": infrastructure,
            "mab": [1, 3, 5],
            "untagged": [2],
            "disabled": [],
            "radius_server": appliance,
            "radius_port": 1812,
            "radius_secret": steps["radius_secret"],
            "disconnect_port": 3799,
            "extender": false,
            "mac_authentication": "unknown",
        })
    );
    assert_ne!(router["status"]["ip_address"], json!(appliance), "the router's address in the Infrastructure network");
    assert_eq!(steps["radius_secret"].as_str().map(str::len), Some(24), "the secret the appliance picked");
    assert_eq!(steps["snmp_community"].as_str().map(str::len), Some(16), "the community the appliance picked");
    assert!(vlans.len() >= 3, "every access group's VLAN and the Infrastructure network's: {vlans:?}");
    assert_eq!(router["status"]["hand_setup"], Value::Null, "the router sets up its own ports");
    assert!(router["status"]["ports"].as_array().unwrap().iter().all(|p| p["role"].is_null()));
}

#[tokio::test]
async fn the_anomalies_say_where_a_reported_switch_doesnt_carry_out_the_plan() {
    let (core, hall) = the_household_with_the_desktop_online().await;

    let (status, list) = core.get("/api/v1/anomalies").await;

    assert_eq!(status, 200);
    assert_eq!(
        list["items"],
        json!([
            {
                "id": format!("no_group_vlan:{hall}"),
                "spec": { "accepted": false },
                "status": {
                    "kind": "no_group_vlan",
                    "on": { "item": hall, "port": null },
                    "why": "This switch can't put devices on their group's VLAN, so its devices are kept apart by address only.",
                    "fix": "If it can do MAC authentication (MAB), set it up by its hand-setup steps.",
                    "keep": "Keep apart by address only",
                }
            },
            {
                "id": format!("shared_port:{hall}:2"),
                "spec": { "accepted": false },
                "status": {
                    "kind": "shared_port",
                    "on": { "item": hall, "port": 2 },
                    "why": "Several devices share port 2, so they are kept apart by address only.",
                    "fix": "Give each its own port.",
                    "keep": "Leave them on one port",
                }
            },
        ])
    );
    let (status, one) = core.get(&format!("/api/v1/anomalies/shared_port:{hall}:2")).await;
    assert_eq!((status, &one), (200, &list["items"][1]));
    let (status, refusal) = core.get("/api/v1/anomalies/shared_port:9:9").await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_anomaly")));
}

#[tokio::test]
async fn a_freshly_trusted_switch_doesnt_show_it_cant_put_devices_on_their_vlan_until_a_device_on_it_connects() {
    let (core, hall) = the_household().await;
    assert_eq!(ids(&core.get("/api/v1/anomalies").await.1), [format!("shared_port:{hall}:2")]);

    core.mock.report(came_online(DESKTOP));

    let list = core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 2).await;
    assert_eq!(ids(&list), [format!("no_group_vlan:{hall}"), format!("shared_port:{hall}:2")]);
}

#[tokio::test]
async fn an_inferred_switch_on_the_routers_own_port_is_no_anomaly() {
    let (core, _) = the_household().await;

    // A television and a console behind an unmanaged switch on the box's port 3.
    core.report_lease("02:00:00:00:00:06", "television").await;
    core.report_lease("02:00:00:00:00:07", "console").await;
    core.mock.report(heard(&[
        (HALL_SWITCH, 4),
        (DESKTOP, 4),
        (LAPTOP, 4),
        (PRINTER, 4),
        ("02:00:00:00:00:06", 3),
        ("02:00:00:00:00:07", 3),
    ]));
    core.get_until("/api/v1/links/appliance:3", |link| link["status"]["source"] == "several_addresses").await;

    let (_, list) = core.get("/api/v1/anomalies").await;
    assert_eq!(ids(&list).len(), 1, "still only the hall switch's: {list}");
}

#[tokio::test]
async fn the_owner_accepts_an_anomaly_which_closes_it_as_a_revision() {
    let (core, hall) = the_household().await;
    let mut live = core.live().await;
    live.subscribe("anomalies").await;
    assert_eq!(live.next().await["items"], core.get("/api/v1/anomalies").await.1["items"]);
    let path = format!("/api/v1/anomalies/shared_port:{hall}:2");
    let operation =
        json!({ "op": "update_anomaly", "id": format!("shared_port:{hall}:2"), "spec": { "accepted": true } });
    let (_, preview) = core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": [operation] } })).await;
    let diff = &preview["status"]["diff"];
    assert_eq!((&diff[0]["resource"], &diff[0]["after"]["spec"]), (&json!("anomalies"), &json!({ "accepted": true })));

    let (status, accepted) = core.patch(&path, json!({ "spec": { "accepted": true } })).await;

    assert_eq!(status, 200, "{accepted}");
    assert_eq!(accepted["spec"], json!({ "accepted": true }));
    assert_eq!(
        newest_summary(&core).await,
        json!("Accepted that several devices share port 2 of switch \"hall-switch\"")
    );
    let next = live.next().await;
    assert_eq!((next["topic"].as_str(), next["kind"].as_str()), (Some("anomalies"), Some("snapshot")));
    assert_eq!(next["items"][0]["spec"], json!({ "accepted": true }));
    let (status, _) = core.patch(&path, json!({ "spec": { "accepted": true } })).await;
    assert_eq!(status, 200, "accepting it again changes nothing");
    assert_eq!(
        newest_summary(&core).await,
        json!("Accepted that several devices share port 2 of switch \"hall-switch\"")
    );

    let (_, back) = core.patch(&path, json!({ "spec": { "accepted": false } })).await;
    assert_eq!(back["spec"], json!({ "accepted": false }));
    assert_eq!(
        newest_summary(&core).await,
        json!("Took back accepting that several devices share port 2 of switch \"hall-switch\"")
    );
    let (status, refusal) =
        core.patch("/api/v1/anomalies/shared_port:9:9", json!({ "spec": { "accepted": true } })).await;
    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_anomaly")));
}

#[tokio::test]
async fn an_accepted_anomaly_stays_closed_when_it_goes_and_comes_again() {
    let (core, hall) = the_household().await;
    let path = format!("/api/v1/anomalies/shared_port:{hall}:2");
    assert_eq!(core.patch(&path, json!({ "spec": { "accepted": true } })).await.0, 200);

    // The laptop and the printer leave the box's hearing: the HAL restarts, and hears only the switch.
    core.mock.report(heard(&[(HALL_SWITCH, 4), (DESKTOP, 4)]));
    core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().is_empty()).await;
    core.mock.report(heard(&[(HALL_SWITCH, 4), (DESKTOP, 4), (LAPTOP, 4), (PRINTER, 4)]));
    let list = core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 1).await;

    assert_eq!(list["items"][0]["id"], json!(format!("shared_port:{hall}:2")));
    assert_eq!(list["items"][0]["spec"], json!({ "accepted": true }));
}

#[tokio::test]
async fn once_the_switch_asks_radius_its_devices_are_on_their_vlan() {
    let (core, hall) = the_household_with_the_desktop_online().await;

    core.mock.report(the_switch_asked_radius());

    let list = core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 1).await;
    assert_eq!(ids(&list), [format!("shared_port:{hall}:2")]);
    let (_, devices) = core.get("/api/v1/devices").await;
    let separation = |name: &str| {
        let device = devices["items"].as_array().unwrap().iter().find(|d| d["spec"]["name"] == name).unwrap();
        device["status"]["separation"].clone()
    };
    assert_eq!(separation("desktop"), json!("strong"), "alone on a MAB port, on its group's VLAN");
    assert_eq!(separation("laptop"), json!("weak"), "behind an unmanaged switch");
}

#[tokio::test]
async fn a_cable_slower_than_both_its_ends_can_is_a_fault_on_its_port_which_clears_once_fixed() {
    let (core, _) = the_household().await;
    // The television alone on the box's port 3, at 100 Mbit/s although both NICs advertise 1 Gbit/s.
    core.report_lease(TELEVISION, "television").await;
    core.mock.report(heard(&[(HALL_SWITCH, 4), (DESKTOP, 4), (LAPTOP, 4), (PRINTER, 4), (TELEVISION, 3)]));
    let at = |speed_mbps, partner_mbps: Vec<u32>| {
        Observation::port_speed(PortSpeed {
            port: 3,
            speed_mbps: Some(speed_mbps),
            advertised_mbps: vec![1000, 100, 10],
            partner_mbps,
        })
    };
    core.mock.report(at(100, vec![1000, 100, 10]));

    let list = core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 2).await;

    assert_eq!(
        list["items"][1],
        json!({
            "id": "slow_cable:appliance:3",
            "spec": { "accepted": false },
            "status": {
                "kind": "slow_cable",
                "on": { "item": "appliance", "port": 3 },
                "why": "Port 3 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.",
                "fix": "Try another cable, or another port.",
                "keep": null,
            }
        })
    );
    let path = "/api/v1/anomalies/slow_cable:appliance:3";
    let (status, refusal) = core.patch(path, json!({ "spec": { "accepted": true } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("not_acceptable")), "a fault: {refusal}");

    // Another cable: it runs at 1 Gbit/s.
    core.mock.report(at(1000, vec![1000, 100, 10]));
    core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 1).await;

    // Where the television's NIC tells nothing of what it advertises, nobody can tell.
    core.mock.report(at(100, vec![1000, 100, 10]));
    core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 2).await;
    core.mock.report(at(100, vec![]));
    core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 1).await;
}

/// What a port is set to carry: its PVID, the VLANs tagged and those untagged on it.
fn set(pvid: u16, tagged: &[u16], untagged: &[u16]) -> Vlans {
    Vlans { pvid, tagged: tagged.to_vec(), untagged: untagged.to_vec() }
}

/// The hall switch's ports as its hand-setup steps say, with every group VLAN and the Infrastructure
/// VLAN (`vlans`): its uplink,
/// port 4, a trunk; port 2, with an unmanaged switch behind it, on the LAN untagged; the others as
/// switches come, for MAC authentication.
fn as_the_steps_say(vlans: &[u16]) -> [Vlans; 5] {
    let lan = set(1, &[], &[1]);
    [lan.clone(), lan.clone(), lan.clone(), set(1, vlans, &[1]), lan]
}

#[tokio::test]
async fn a_switch_set_up_as_its_steps_say_has_no_anomaly_for_its_vlan_settings_and_one_with_a_port_wrong_has_one() {
    // The appliance's group VLANs, 10, 20, 30 and 40 as it picks them for the four built-in groups.
    let groups = [10, 20, 30, 40];
    let (core, _) = household(Some(as_the_steps_say(&[10, 20, 30, 40, 99]))).await;
    let (_, list) = core.get("/api/v1/groups").await;
    let mut vlans: Vec<u16> =
        list["items"].as_array().unwrap().iter().filter_map(|g| g["spec"]["vlan"].as_u64()).map(|v| v as u16).collect();
    vlans.sort_unstable();
    assert_eq!(vlans, groups);

    let (_, list) = core.get("/api/v1/anomalies").await;
    assert!(ids(&list).iter().all(|id| !id.starts_with("vlan_settings")), "set up as the steps say: {list}");

    // The trunk misses VLAN 30, and port 1 was put on VLAN 77 by hand.
    let mut wrong = as_the_steps_say(&[10, 20, 40, 99]);
    wrong[0] = set(77, &[], &[77]);
    let (core, hall) = household(Some(wrong)).await;
    let list = core.get_until("/api/v1/anomalies", |list| list["items"].as_array().unwrap().len() == 3).await;
    let settings: Vec<&Value> =
        list["items"].as_array().unwrap().iter().filter(|a| a["status"]["kind"] == "vlan_settings").collect();
    assert_eq!(
        settings,
        [
            &json!({
                "id": format!("vlan_settings:{hall}:1"),
                "spec": { "accepted": false },
                "status": {
                    "kind": "vlan_settings",
                    "on": { "item": hall, "port": 1 },
                    "why": "Port 1 isn't set up as the steps say: its PVID is 77, not 1.",
                    "fix": "Leave port 1 on the LAN untagged, with MAC authentication (MAB) picking its VLAN.",
                    "keep": null,
                }
            }),
            &json!({
                "id": format!("vlan_settings:{hall}:4"),
                "spec": { "accepted": false },
                "status": {
                    "kind": "vlan_settings",
                    "on": { "item": hall, "port": 4 },
                    "why": "Port 4 isn't set up as the steps say: VLAN 30 isn't tagged on it.",
                    "fix": "Make port 4 a trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged.",
                    "keep": null,
                }
            }),
        ]
    );

    let path = format!("/api/v1/anomalies/vlan_settings:{hall}:4");
    let (status, refusal) = core.patch(&path, json!({ "spec": { "accepted": true } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("not_acceptable")), "a fault: {refusal}");
}
