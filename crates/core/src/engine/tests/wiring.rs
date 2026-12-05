//! The engine's tests: the wiring, as what the HAL hears on the box's ports changes it.

use wrenway_hal::{Heard, HeardAddress, PortSpeed};

use super::*;
use crate::resources::{ItemPort, Separation};

pub(super) fn heard(on: &[(&str, u32)]) -> Observation {
    let addresses = on.iter().map(|(a, port)| HeardAddress { hardware_address: a.to_string(), port: *port }).collect();
    Observation::heard(Heard { addresses })
}

pub(super) fn running(port: u32, speed: u32) -> Observation {
    Observation::port_speed(PortSpeed {
        port,
        speed_mbps: Some(speed),
        advertised_mbps: vec![1000, 100],
        partner_mbps: vec![1000, 100],
    })
}

#[tokio::test]
pub(super) async fn a_device_heard_alone_on_a_port_is_attached_there_and_clients_hear_it_and_the_router() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(running(3, 100)).await.unwrap();
    let mut live = engine.subscribe();

    engine.observed(heard(&[("02:00:00:00:00:01", 3)])).await.unwrap();

    let announced: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let tablet = engine.devices().unwrap().pop().unwrap();
    assert_eq!(
        tablet.status.attachment_point,
        Some(ItemPort { item: InfrastructureId("appliance".into()), port: Some(3) })
    );
    assert_eq!(tablet.status.separation, Some(Separation::Strong));
    assert_eq!(tablet.status.link_speed_mbps, Some(100));
    assert!(announced.contains(&Changed::Device(tablet)), "{announced:?}");
    let router = engine.infrastructure_item(&InfrastructureId("appliance".into())).unwrap();
    assert!(announced.contains(&Changed::Infrastructure(router)), "{announced:?}");
    assert!(engine.links().unwrap().is_empty(), "a device has no link");
}

#[tokio::test]
pub(super) async fn a_second_address_on_the_port_makes_an_inferred_switch_and_a_link_to_it() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:01", 3)])).await.unwrap();
    let mut live = engine.subscribe();

    engine.observed(heard(&[("02:00:00:00:00:01", 3), ("02:00:00:00:00:02", 3)])).await.unwrap();

    let announced: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let inferred = engine.infrastructure_item(&InfrastructureId("inferred-appliance-3".into())).unwrap();
    assert!(announced.contains(&Changed::Infrastructure(inferred)), "{announced:?}");
    let links = engine.links().unwrap();
    assert_eq!(links.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["appliance:3"]);
    assert!(announced.contains(&Changed::Links(links)), "{announced:?}");
    let tablet = engine.devices().unwrap().pop().unwrap();
    assert_eq!(tablet.status.separation, Some(Separation::Weak));
    assert!(announced.contains(&Changed::Device(tablet)), "{announced:?}");
}

#[tokio::test]
pub(super) async fn an_inferred_switch_that_is_gone_makes_clients_hear_every_item_again() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(heard(&[("02:00:00:00:00:01", 3), ("02:00:00:00:00:02", 3)])).await.unwrap();
    let mut live = engine.subscribe();

    // Both moved to port 2: port 3 has nobody behind it.
    engine.observed(heard(&[("02:00:00:00:00:01", 2), ("02:00:00:00:00:02", 2)])).await.unwrap();

    let announced: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let every = engine.infrastructure().unwrap();
    assert!(every.iter().any(|i| i.id.0 == "inferred-appliance-2"));
    assert!(announced.contains(&Changed::Infrastructures(every)), "{announced:?}");
}

#[tokio::test]
pub(super) async fn a_ports_speed_is_the_routers_and_a_report_that_changes_nothing_is_not_announced() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    engine.observed(running(2, 1000)).await.unwrap();

    let router = engine.infrastructure_item(&InfrastructureId("appliance".into())).unwrap();
    let port = router.status.ports.iter().find(|p| p.port == 2).unwrap();
    assert_eq!((port.speed_mbps, port.both_can_mbps), (Some(1000), Some(1000)));
    assert_eq!(live.try_recv().unwrap(), Changed::Infrastructure(router));
    engine.observed(running(2, 1000)).await.unwrap();
    assert!(live.try_recv().is_err(), "nothing changed");
}

#[tokio::test]
pub(super) async fn when_the_hal_goes_away_nobody_knows_the_wiring() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:01", 3)])).await.unwrap();

    engine.disconnected().await;

    assert_eq!(engine.devices().unwrap()[0].status.attachment_point, None);
    let router = engine.infrastructure_item(&InfrastructureId("appliance".into())).unwrap();
    assert!(router.status.ports.is_empty());
    assert!(!router.status.online);
}

#[tokio::test]
pub(super) async fn the_port_a_trusted_switch_is_heard_on_carries_the_infrastructure_vlan_and_from_activate_on_the_group_vlans()
 {
    use super::infrastructure::{infrastructure_patch, with_a_switch};
    let (engine, mock, switch) = with_a_switch().await;
    let trunks = |mock: &MockHal| mock.networks().expect("the networks area").trunks;
    let vlans =
        |mock: &MockHal| -> Vec<Option<u16>> { mock.networks().unwrap().groups.iter().map(|g| g.vlan).collect() };
    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)])).await.unwrap();
    assert_eq!(trunks(&mock), [3]);
    assert_eq!(vlans(&mock), [None, None, None, None, Some(99)], "the Infrastructure VLAN alone before Activate");

    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    assert_eq!(trunks(&mock), [3]);
    assert_eq!(vlans(&mock), [Some(10), Some(20), Some(30), Some(40), Some(99)]);

    let distrusted = infrastructure_patch(None, Some(true), None);
    engine.update_infrastructure(&switch.id, &distrusted, root()).await.unwrap();
    assert_eq!(trunks(&mock), Vec::<u32>::new(), "a switch in the Black hole is no switch the appliance knows");
}
