//! The engine's tests: from Activate on, a switch or an access point heard for the first time waits for
//! the owner's trust (#487), however it is found, and nothing it says of itself or of others gives it,
//! or its port, more than Untrusted has. The ways a driver finds one are in `tests/api/approval.rs`.

use wrenway_hal::{DroppedVlan, DroppedVlans, LldpCapability, LldpNeighbour, LldpNeighbours};

use super::*;
use crate::{
    readings::{ItemReading, Learned, Neighbour, ReadPort},
    resources::PortRole,
};

const NEWCOMER: &str = "02:00:00:00:00:15";
const THE_BOX: &str = "02:00:00:00:ff:fe";

/// The newcomer's LLDP on the box's port 3, enabling `capabilities`.
fn lldp(capabilities: Option<Vec<LldpCapability>>) -> Observation {
    Observation::lldp(LldpNeighbours {
        neighbours: vec![LldpNeighbour {
            port: 3,
            hardware_address: NEWCOMER.into(),
            chassis_id: NEWCOMER.into(),
            port_id: "1".into(),
            system_name: Some("office-switch".into()),
            system_description: None,
            management_address: None,
            capabilities,
            med_endpoint: false,
        }],
    })
}

/// The box drops what the newcomer sends tagged with `vlan` on its port 3.
fn tagged(vlan: u16) -> Observation {
    let dropped = vec![DroppedVlan { port: 3, vlan, hardware_address: NEWCOMER.into() }];
    Observation::dropped_vlans(DroppedVlans { dropped })
}

/// How the newcomer is found.
#[derive(Debug, Clone, Copy)]
enum Found {
    Snmp { access_point: bool },
    Lldp,
    LldpOfADevice,
    Tagged,
}

/// An activated appliance that found the newcomer on its port 3, as `how`.
async fn found_after_activate(how: Found) -> (Arc<Engine>, Arc<MockHal>, Arc<Answers>, Infrastructure) {
    let answers = match how {
        Found::Snmp { access_point: false } => vec![answering(21, 2, false, "office-switch")],
        Found::Snmp { access_point: true } => vec![answering(21, 78, true, "attic-ap")],
        _ => vec![],
    };
    let (engine, mock, answers) = hearing(answers).await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    engine.observed(super::wiring::heard(&[(NEWCOMER, 3)])).await.unwrap();
    match how {
        Found::Snmp { .. } => hear(&engine, 21).await,
        Found::Lldp => engine.observed(lldp(None)).await.unwrap(),
        Found::LldpOfADevice => {
            hear(&engine, 21).await;
            assert_eq!(found_items(&engine), vec![], "a device first");
            engine.observed(lldp(Some(vec![LldpCapability::Bridge]))).await.unwrap();
        }
        Found::Tagged => engine.observed(tagged(10)).await.unwrap(),
    }
    let mut items = found_items(&engine);
    assert_eq!(items.len(), 1, "{how:?}: {items:?}");
    (engine, mock, answers, items.remove(0))
}

/// The hardware addresses in group `id` at the HAL.
fn in_group(mock: &MockHal, id: &GroupId) -> Vec<String> {
    let groups = mock.reachability().unwrap().groups;
    groups.into_iter().find(|g| g.id == id.0).map(|g| g.devices).unwrap_or_default()
}

#[tokio::test]
async fn however_a_new_one_is_found_it_has_what_untrusted_has_until_the_owner_trusts_it() {
    for how in [
        Found::Snmp { access_point: false },
        Found::Snmp { access_point: true },
        Found::Lldp,
        Found::LldpOfADevice,
        Found::Tagged,
    ] {
        let (engine, mock, answers, item) = found_after_activate(how).await;

        assert_eq!((item.spec.trusted, item.status.needs_trust), (Some(false), true), "{how:?}");
        assert_eq!(item.status.hand_setup, None, "{how:?}: no steps, which show the router's secrets");
        assert_eq!(mock.networks().unwrap().trunks, Vec::<u32>::new(), "{how:?}: its port carries no VLAN");
        assert_eq!(in_group(&mock, &GroupId::infrastructure()), Vec::<String>::new(), "{how:?}");
        assert_eq!(in_group(&mock, &GroupId::untrusted()), [NEWCOMER], "{how:?}");
        assert!(mock.radius().unwrap().clients.is_empty(), "{how:?}: it is no client of the RADIUS server");
        assert_eq!(engine.store().state().unwrap().wifi, None, "{how:?}: it brings no Wi-Fi in");
        // Heard at another address, and read for the wiring, it is asked with `public` alone.
        engine.observed(online_at(NEWCOMER, "192.0.2.90")).await.unwrap();
        engine.asked_all().await;
        engine.read_infrastructure().await.unwrap();
        let asked: Vec<String> = answers.asked.lock().unwrap().iter().map(|(_, c)| c.clone()).collect();
        assert!(asked.iter().all(|c| c == "public"), "{how:?}: {asked:?}");
        // Whatever else it then says changes nothing.
        engine.observed(lldp(Some(vec![LldpCapability::Bridge, LldpCapability::AccessPoint]))).await.unwrap();
        engine.observed(tagged(99)).await.unwrap();
        assert_eq!(found_items(&engine)[0].spec.trusted, Some(false), "{how:?}");
        assert_eq!(mock.networks().unwrap().trunks, Vec::<u32>::new(), "{how:?}");

        let trust = infrastructure_patch(None, None, Some(true));
        let trusted = engine.update_infrastructure(&item.id, &trust, root()).await.unwrap();

        assert_eq!((trusted.spec.trusted, trusted.status.needs_trust), (Some(true), false), "{how:?}");
        assert_eq!(mock.networks().unwrap().trunks, [3], "{how:?}");
        assert_eq!(in_group(&mock, &GroupId::infrastructure()), [NEWCOMER], "{how:?}");
    }
}

#[tokio::test]
async fn renamed_or_out_of_the_black_hole_a_new_one_still_waits_and_neither_is_the_owners_untrust() {
    let (engine, mock, _, item) = found_after_activate(Found::Lldp).await;

    let renamed = infrastructure_patch(Some("Desk switch"), None, None);
    let renamed = engine.update_infrastructure(&item.id, &renamed, root()).await.unwrap();
    assert_eq!((renamed.spec.trusted, renamed.status.needs_trust), (Some(false), true));
    assert_eq!(engine.confirm_window().unwrap(), None, "a rename is not risky");

    let holed = infrastructure_patch(None, Some(true), None);
    let holed = engine.update_infrastructure(&item.id, &holed, root()).await.unwrap();
    assert!(!holed.status.needs_trust, "the owner decided");
    let out = infrastructure_patch(None, Some(false), None);
    let out = engine.update_infrastructure(&item.id, &out, root()).await.unwrap();
    assert_eq!((out.spec.trusted, out.status.needs_trust), (Some(false), true));
    assert_eq!(mock.networks().unwrap().trunks, Vec::<u32>::new());
}

#[tokio::test]
async fn one_found_during_setup_stays_trusted_from_activate_on_and_so_does_one_the_router_adopted() {
    let (engine, mock, _) = hearing(vec![answering(21, 2, false, "office-switch")]).await;
    engine.observed(super::wiring::heard(&[(NEWCOMER, 3)])).await.unwrap();
    hear(&engine, 21).await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    let item = &found_items(&engine)[0];
    assert_eq!((item.spec.trusted, item.status.needs_trust), (Some(true), false));
    assert_eq!(mock.networks().unwrap().trunks, [3]);

    // As after a restore onto another box, whose file knows what the router adopted.
    let (engine, _, _, item) = found_after_activate(Found::Snmp { access_point: false }).await;
    let mut state = engine.store().state().unwrap();
    crate::adoption::adopt(&mut state, NEWCOMER, "k7mq2xv9pt4hn3wa", None);
    engine.store().save_state(&state).unwrap();
    assert_eq!(engine.infrastructure_item(&item.id).unwrap().spec.trusted, Some(true));
    // The owner's Untrust still wins.
    let untrust = infrastructure_patch(None, None, Some(false));
    let item = engine.update_infrastructure(&item.id, &untrust, root()).await.unwrap();
    assert_eq!((item.spec.trusted, item.status.needs_trust), (Some(false), false));
}

/// A trusted switch gives the port of a new one no VLAN either, whatever the new one tells of the
/// others: that it is upstream of them, by its LLDP and its forwarding table.
#[tokio::test]
async fn a_new_one_behind_a_trusted_switch_gets_no_trunk_there_and_moves_no_role() {
    const HALL: &str = "02:00:00:00:00:21";
    let (engine, _, _) =
        hearing(vec![answering(0x21, 2, false, "hall-switch"), answering(21, 2, false, "office-switch")]).await;
    engine.observed(online_at(HALL, "192.0.2.33")).await.unwrap();
    engine.asked_all().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    hear(&engine, 21).await;
    let id = |name: &str| found_items(&engine).into_iter().find(|i| i.spec.name == name).unwrap().id;
    let (hall, newcomer) = (id("hall-switch"), id("office-switch"));
    let ports = |n: u32| {
        (1..=n).map(|port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false }).collect()
    };
    let learned = |entries: &[(&str, u32)]| {
        entries.iter().map(|(a, port)| Learned { hardware_address: a.to_string(), port: *port }).collect()
    };
    let neighbour =
        |port, chassis: &str, far_port| Neighbour { port, chassis: Some(chassis.into()), far_port, name: None };
    let hall_tells = ItemReading {
        ports: ports(8),
        learned: learned(&[(NEWCOMER, 5), (THE_BOX, 8)]),
        neighbours: vec![neighbour(5, NEWCOMER, Some(1))],
        ..ItemReading::default()
    };
    let newcomer_tells = ItemReading {
        ports: ports(2),
        learned: learned(&[(HALL, 1), (THE_BOX, 2)]),
        neighbours: vec![neighbour(1, HALL, Some(5))],
        ..ItemReading::default()
    };
    engine.readings().items.extend([(hall.clone(), hall_tells), (newcomer.clone(), newcomer_tells)]);
    engine.observed(super::wiring::heard(&[(HALL, 3), (NEWCOMER, 3)])).await.unwrap();
    let role = |port: usize| engine.infrastructure_item(&hall).unwrap().status.ports[port - 1].role;

    assert_eq!(role(5), Some(PortRole::Mab), "as with any device on it");
    assert_eq!(role(8), Some(PortRole::Trunk), "its way up is what it tells itself");

    // Others behind it: as behind an unmanaged switch.
    let one = Learned { hardware_address: "02:00:00:00:00:31".into(), port: 5 };
    engine.readings().items.get_mut(&hall).unwrap().learned.push(one);
    engine.observed(super::wiring::heard(&[(HALL, 3), (NEWCOMER, 3), ("02:00:00:00:00:31", 3)])).await.unwrap();
    assert_eq!(role(5), Some(PortRole::Untagged));

    let trust = infrastructure_patch(None, None, Some(true));
    engine.update_infrastructure(&newcomer, &trust, root()).await.unwrap();
    assert_eq!(role(5), Some(PortRole::Trunk));
}
