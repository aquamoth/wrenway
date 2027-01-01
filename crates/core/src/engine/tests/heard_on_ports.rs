//! The engine's tests: a switch heard on a box port by its LLDP or its tagged frames alone, at no
//! address (#207), is found there, and is the same item once it answers over SNMP.

use wrenway_hal::{DroppedVlan, DroppedVlans, LldpCapability, LldpNeighbour, LldpNeighbours};

use super::*;
use crate::{resources::AdoptionState, state::InfrastructureKind};

/// A switch whose management is on another VLAN; at `192.0.2.65` once it answers over SNMP.
const SWITCH: &str = "02:00:00:00:00:41";
const PHONE: &str = "02:00:00:00:00:42";

fn neighbour(mac: &str, port: u32, name: Option<&str>, capabilities: Option<&[LldpCapability]>) -> LldpNeighbour {
    LldpNeighbour {
        port,
        hardware_address: mac.into(),
        chassis_id: mac.into(),
        port_id: "10".into(),
        system_name: name.map(Into::into),
        system_description: None,
        management_address: None,
        capabilities: capabilities.map(<[_]>::to_vec),
        med_endpoint: false,
    }
}

/// The HAL hears these neighbours' LLDP now.
fn lldp(neighbours: &[LldpNeighbour]) -> Observation {
    Observation::lldp(LldpNeighbours { neighbours: neighbours.to_vec() })
}

/// The HAL drops what `mac` sends tagged with `vlan` on `port`.
fn tagged(port: u32, vlan: u16, mac: &str) -> Observation {
    Observation::dropped_vlans(DroppedVlans { dropped: vec![DroppedVlan { port, vlan, hardware_address: mac.into() }] })
}

fn adoption(item: &Infrastructure) -> Option<AdoptionState> {
    item.status.adoption.as_ref().map(|a| a.state)
}

#[tokio::test]
pub(super) async fn a_switch_heard_by_lldp_alone_is_on_its_port_at_no_address_trusted_and_reset_once_heard_tagged() {
    let (engine, mock, _) = hearing(vec![]).await;
    engine.observed(super::wiring::heard(&[(SWITCH, 2)])).await.unwrap();

    engine.observed(lldp(&[neighbour(SWITCH, 2, Some("hall-switch"), None)])).await.unwrap();

    let found = found_items(&engine);
    assert_eq!(found.len(), 1, "{found:?}");
    let switch = &found[0];
    assert_eq!((switch.spec.name.as_str(), switch.spec.kind), ("hall-switch", InfrastructureKind::Switch));
    assert_eq!(switch.spec.trusted, Some(true), "reached by cable (ADR 0003)");
    assert_eq!(switch.status.ip_address, None);
    assert!(switch.status.online, "heard on its port");
    // By its LLDP alone it may be one at its factory settings with no lease yet: nothing said.
    assert_eq!(adoption(switch), None, "LLDP alone");
    let links: Vec<_> = engine.links().unwrap().into_iter().map(|l| l.id).collect();
    assert_eq!(links, ["appliance:2"], "the router's port 2 leads to it");
    assert_eq!(mock.networks().expect("the networks area").trunks, [2], "its port gets the trunk");
    assert_eq!(engine.devices().unwrap(), vec![], "no device besides");

    // Tagged on a VLAN its port doesn't carry, as no switch at its factory settings sends: reset it.
    engine.observed(tagged(2, 4000, SWITCH)).await.unwrap();
    assert_eq!(adoption(&found_items(&engine)[0]), Some(AdoptionState::NeedsFactoryReset));
}

#[tokio::test]
pub(super) async fn a_switch_heard_by_its_tagged_frames_alone_is_found_too() {
    let (engine, mock, _) = hearing(vec![]).await;
    engine.observed(super::wiring::heard(&[(SWITCH, 3)])).await.unwrap();

    engine.observed(tagged(3, 10, SWITCH)).await.unwrap();

    let found = found_items(&engine);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].spec.name.as_str(), found[0].spec.kind), ("Switch 00:41", InfrastructureKind::Switch));
    assert_eq!(found[0].status.ip_address, None);
    assert_eq!(adoption(&found[0]), Some(AdoptionState::NeedsFactoryReset));
    assert_eq!(mock.networks().unwrap().trunks, [3]);
}

#[tokio::test]
pub(super) async fn once_it_has_an_address_and_answers_over_snmp_it_is_the_same_item() {
    let (engine, _mock, _) = hearing(vec![answering(65, 2, false, "GS1900")]).await;
    engine.observed(super::wiring::heard(&[(SWITCH, 2)])).await.unwrap();
    engine.observed(tagged(2, 99, SWITCH)).await.unwrap();
    let heard = found_items(&engine);

    // Its port carries its VLAN now: it gets an address there, and answers.
    engine.observed(Observation::dropped_vlans(DroppedVlans::default())).await.unwrap();
    hear(&engine, 65).await;

    let found = found_items(&engine);
    assert_eq!(found.len(), 1, "matched by its hardware address: {found:?}");
    assert_eq!(found[0].id, heard[0].id);
    assert_eq!(found[0].status.ip_address.as_deref(), Some("192.0.2.65"));
    assert_eq!(found[0].spec.name, "GS1900", "as it names itself over SNMP");
    assert_eq!(engine.devices().unwrap(), vec![]);
}

#[tokio::test]
pub(super) async fn something_lldp_says_is_a_phone_is_a_device_at_no_address_and_an_access_point_an_access_point() {
    let (engine, _mock, _) = hearing(vec![]).await;
    let phone = LldpNeighbour { med_endpoint: true, ..neighbour(PHONE, 3, Some("desk-phone"), None) };
    let ap = neighbour(SWITCH, 2, None, Some(&[LldpCapability::Bridge, LldpCapability::AccessPoint]));

    engine.observed(lldp(&[ap, phone])).await.unwrap();

    let found = found_items(&engine);
    assert_eq!(found.iter().map(|i| i.spec.kind).collect::<Vec<_>>(), [InfrastructureKind::AccessPoint]);
    let devices = engine.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].status.ip_address, None);
}

#[tokio::test]
pub(super) async fn a_device_heard_at_an_address_is_taken_for_a_switch_only_when_its_lldp_says_it_bridges() {
    let (engine, _mock, _) = hearing(vec![]).await;
    engine.observed(online_at(SWITCH, "192.0.2.65")).await.unwrap();
    engine.observed(online_at(PHONE, "192.0.2.66")).await.unwrap();
    engine.asked_all().await;

    // Neither tagged frames nor LLDP that tells nothing make a device known already a switch.
    engine.observed(tagged(2, 10, PHONE)).await.unwrap();
    engine.observed(lldp(&[neighbour(PHONE, 2, None, None)])).await.unwrap();
    assert_eq!(found_items(&engine), vec![]);

    engine.observed(lldp(&[neighbour(SWITCH, 3, None, Some(&[LldpCapability::Bridge]))])).await.unwrap();

    let found = found_items(&engine);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].status.ip_address.as_deref(), Some("192.0.2.65"), "where it was heard");
    let devices: Vec<_> = engine.devices().unwrap().into_iter().filter_map(|d| d.status.ip_address).collect();
    assert_eq!(devices, ["192.0.2.66"], "no device besides");
}

#[tokio::test]
pub(super) async fn a_switch_found_over_snmp_already_takes_only_a_name_it_has_none_of_from_its_lldp() {
    let (engine, _mock, _) = hearing(vec![answering(65, 2, false, "GS1900")]).await;
    hear(&engine, 65).await;

    engine.observed(lldp(&[neighbour(SWITCH, 2, Some("renamed"), None)])).await.unwrap();

    let found = found_items(&engine);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].spec.name, "GS1900");
    assert_eq!(found[0].status.ip_address.as_deref(), Some("192.0.2.65"));
}

#[tokio::test]
pub(super) async fn a_switch_known_by_its_lldp_chassis_id_not_the_port_address_it_sends_from_is_one_item() {
    // As a GS1900 does: its LLDP comes from its port's own hardware address, its chassis ID is the
    // one its management answers DHCP and SNMP from.
    let (engine, _mock, _) = hearing(vec![answering(65, 2, false, "GS1900")]).await;
    let from_its_port =
        LldpNeighbour { hardware_address: "02:00:00:00:00:4b".into(), ..neighbour(SWITCH, 2, Some("GS1900"), None) };
    engine.observed(lldp(&[from_its_port])).await.unwrap();
    let heard = found_items(&engine);
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0].status.hardware_address.as_deref(), Some(SWITCH), "its chassis ID");

    hear(&engine, 65).await;

    let found = found_items(&engine);
    assert_eq!(found.len(), 1, "one switch, not one per address: {found:?}");
    assert_eq!(found[0].id, heard[0].id);
    assert_eq!(found[0].status.ip_address.as_deref(), Some("192.0.2.65"));
    assert_eq!(engine.devices().unwrap(), vec![], "nor a device besides");
}

/// As in the lab (#284): a unit at an address, heard by its LLDP on a box port too, no longer answers
/// there. The HAL says it is offline, its DHCP renewal comes in just after, and its LLDP goes on.
/// Offline: it is reachable only while it answers at its address; neither its LLDP nor a lease makes
/// it so.
#[tokio::test]
pub(super) async fn a_unit_at_an_address_that_no_longer_answers_is_offline_though_its_lldp_goes_on() {
    let (engine, _mock, _) = hearing(vec![answering(65, 2, false, "GS1900")]).await;
    hear(&engine, 65).await;
    engine.observed(lldp(&[neighbour(SWITCH, 1, Some("GS1900"), None)])).await.unwrap();
    assert!(found_items(&engine)[0].status.online);

    engine.observed(Observation::presence(Presence::offline(SWITCH))).await.unwrap();
    engine
        .observed(Observation::lease(Lease {
            hardware_address: SWITCH.into(),
            ip_address: "192.0.2.65".into(),
            hostname: None,
            granted: None,
            asked_again: false,
            client: None,
        }))
        .await
        .unwrap();
    engine.observed(lldp(&[neighbour(SWITCH, 1, Some("GS1900 again"), None)])).await.unwrap();

    let found = found_items(&engine);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].status.online, "offline: {:?}", found[0].status);
    assert_eq!(found[0].status.ip_address.as_deref(), Some("192.0.2.65"));
}

#[tokio::test]
async fn an_unnamed_unit_serving_dhcp_is_shown_as_a_router() {
    let (engine, _, _) = hearing(vec![]).await;
    listened_on_every_port(&engine).await;
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    engine.observed(super::wiring::heard(&[(SWITCH, 3)])).await.unwrap();
    engine.observed(tagged(3, 10, SWITCH)).await.unwrap();
    engine.observed(super::dhcp_servers::another_server(Some(SWITCH))).await.unwrap();
    assert_eq!(found_items(&engine)[0].spec.name, "Router 00:41");
}

/// The access point of the network in front of the box tells of itself on the internet port, as the
/// home's do on theirs.
#[tokio::test]
async fn what_is_heard_on_the_internet_port_is_never_taken_in() {
    let (engine, _, _) = hearing(vec![]).await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    let bridge: Option<&[LldpCapability]> = Some(&[LldpCapability::Bridge, LldpCapability::AccessPoint]);

    engine
        .observed(lldp(&[neighbour(SWITCH, 1, Some("next-door"), bridge), neighbour(PHONE, 1, None, None)]))
        .await
        .unwrap();
    engine.observed(tagged(1, 10, SWITCH)).await.unwrap();

    assert_eq!(found_items(&engine), vec![]);
    assert_eq!(engine.devices().unwrap(), vec![]);

    // Its cable is moved to another port: now it is the home's.
    engine.observed(lldp(&[neighbour(SWITCH, 2, Some("next-door"), bridge)])).await.unwrap();
    assert_eq!(found_items(&engine).len(), 1);
}

#[tokio::test]
async fn one_taken_in_before_its_port_was_the_internet_port_goes_again() {
    let (engine, _, _) = hearing(vec![answering(65, 2, false, "GS1900")]).await;
    hear(&engine, 65).await;
    let upstairs = "02:00:00:00:00:4c";
    engine
        .observed(lldp(&[neighbour(SWITCH, 1, None, None), neighbour(upstairs, 1, Some("next-door"), None)]))
        .await
        .unwrap();
    assert_eq!(found_items(&engine).len(), 2);

    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();

    let left: Vec<_> = found_items(&engine).into_iter().filter_map(|item| item.status.hardware_address).collect();
    assert_eq!(left, [SWITCH], "one that answered at an address here stays");
}
