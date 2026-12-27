//! The engine's tests: what follows a device's move to another access group.

use super::*;
use crate::state::LanSubnet;

/// Every port the HAL was asked to bounce, in order.
pub(super) fn bounced(mock: &MockHal) -> Vec<u32> {
    mock.calls().into_iter().filter_map(|c| if let Call::BouncePort(port) = c { Some(port) } else { None }).collect()
}

#[tokio::test]
pub(super) async fn a_tablet_alone_on_a_box_port_moved_to_home_has_its_port_bounced_after_every_area() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.observed(heard(&[("02:00:00:00:00:01", 3)])).await.unwrap();
    mock.clear_calls();

    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

    let calls = mock.calls();
    assert_eq!(calls.last(), Some(&Call::BouncePort(3)), "{calls:?}");
    assert!(calls.contains(&Call::ApplyDhcp(served_from(&["02:00:00:00:00:01"], &[], &[]))), "{calls:?}");
    assert_eq!(bounced(&mock), [3], "once");
}

#[tokio::test]
pub(super) async fn a_tablet_on_the_boxs_own_wifi_moved_to_home_is_taken_off_it_after_every_area_to_join_again() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let on_the_wifi = vec![wrenway_hal::HeardAddress::on_wifi("02:00:00:00:00:01")];
    engine
        .observed(Observation::heard(wrenway_hal::Heard { addresses: on_the_wifi, ..Default::default() }))
        .await
        .unwrap();
    mock.clear_calls();

    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

    let calls = mock.calls();
    assert_eq!(calls.last(), Some(&Call::DropFromWifi("02:00:00:00:00:01".into())), "{calls:?}");
    assert!(calls.contains(&Call::ApplyDhcp(served_from(&["02:00:00:00:00:01"], &[], &[]))), "{calls:?}");
    assert_eq!(bounced(&mock), Vec::<u32>::new(), "it is on no port");
}

#[tokio::test]
pub(super) async fn a_tablet_behind_an_unmanaged_switch_is_moved_with_no_bounce() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.observed(heard(&[("02:00:00:00:00:01", 3), ("02:00:00:00:00:02", 3)])).await.unwrap();

    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

    assert_eq!(mock.dhcp(), Some(served_from(&["02:00:00:00:00:01"], &[], &[])));
    assert_eq!(bounced(&mock), Vec::<u32>::new(), "the other device's link never drops");
}

#[tokio::test]
pub(super) async fn activate_and_a_rename_bounce_nobody() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:01", 3)])).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();

    the_wan_is_port_1(&engine).await;
    engine.activate(root_on_the_web()).await.unwrap();
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

    assert_eq!(mock.dhcp(), Some(served_from(&["02:00:00:00:00:01"], &[], &[])), "in Home, where it was found");
    assert_eq!(bounced(&mock), Vec::<u32>::new());
}

#[tokio::test]
pub(super) async fn a_rollback_that_moves_a_tablet_back_bounces_its_port_too() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.observed(heard(&[("02:00:00:00:00:01", 2)])).await.unwrap();
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    mock.clear_calls();

    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    assert_eq!(mock.dhcp(), Some(served_from(&[], &[], &["02:00:00:00:00:01"])));
    assert_eq!(bounced(&mock), [2]);
}

/// Home given another subnet.
fn readdress_home(subnet: &str) -> GroupSpecPatch {
    GroupSpecPatch { subnet: Some(subnet.into()), ..Default::default() }
}

#[tokio::test]
pub(super) async fn a_tablet_alone_on_a_box_port_whose_group_changed_subnet_has_its_port_bounced() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:01", 3)])).await.unwrap();
    mock.clear_calls();

    let home = engine.update_group(&GroupId::home(), &readdress_home("10.20.30.0/24"), root_on_the_web(), None).await;

    assert_eq!(home.unwrap().spec.subnet, Some(LanSubnet { network: "10.20.30.0".parse().unwrap(), prefix: 24 }));
    let networks = mock.networks().unwrap();
    let handed = networks.groups.iter().find(|g| g.id == "home").unwrap();
    assert_eq!((handed.address.as_str(), handed.prefix), ("10.20.30.1", 24), "the appliance on its first address");
    let calls = mock.calls();
    assert_eq!(calls.last(), Some(&Call::BouncePort(3)), "after the networks area: {calls:?}");
    assert_eq!(bounced(&mock), [3], "once");
}

#[tokio::test]
pub(super) async fn a_tablet_behind_an_unmanaged_switch_whose_group_changed_subnet_is_left_to_its_renewal() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:01", 3), ("02:00:00:00:00:02", 3)])).await.unwrap();
    mock.clear_calls();

    engine.update_group(&GroupId::home(), &readdress_home("10.20.30.0/24"), root_on_the_web(), None).await.unwrap();

    assert!(mock.calls().iter().any(|c| matches!(c, Call::ApplyNetworks(_))), "the new subnet is handed");
    assert_eq!(bounced(&mock), Vec::<u32>::new(), "the other device's link never drops");
}

/// Every RADIUS Disconnect the HAL was asked to send, in order: to which switch, and for whom.
fn disconnected(mock: &MockHal) -> Vec<(String, String)> {
    mock.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::RadiusDisconnect { client, hardware_address } => Some((client, hardware_address)),
            _ => None,
        })
        .collect()
}

/// An activated engine with the hall switch (`192.0.2.21`) trusted, and the tablet behind it, found
/// after Activate, so in Untrusted, both heard on port 3.
pub(super) async fn a_tablet_behind_a_reported_switch() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    use super::infrastructure::{infrastructure_patch, with_a_switch};
    let (engine, mock, switch) = with_a_switch().await;
    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    the_wan_is_port_1(&engine).await;
    engine.activate(root()).await.unwrap();
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)])).await.unwrap();
    let tablet = engine.devices().unwrap().into_iter().find(|d| d.spec.name == "tablet").unwrap().id;
    (engine, mock, tablet)
}

/// The hall switch asked the appliance's RADIUS server for the tablet.
pub(super) fn the_switch_asked_radius() -> Observation {
    Observation::radius(wrenway_hal::RadiusRequest {
        client: "192.0.2.21".into(),
        hardware_address: "02:00:00:00:00:01".into(),
        port: Some(5),
        port_id: None,
        seen: Time(utc("2030-01-01T00:00:00Z")),
    })
}

#[tokio::test]
pub(super) async fn a_tablet_on_a_switch_that_asked_radius_gets_a_disconnect_there_after_every_area() {
    let (engine, mock, tablet) = a_tablet_behind_a_reported_switch().await;
    engine.observed(the_switch_asked_radius()).await.unwrap();
    mock.clear_calls();

    engine.update_device(&tablet, &move_to(GroupId::home()), root(), None).await.unwrap();

    let calls = mock.calls();
    let disconnect =
        Call::RadiusDisconnect { client: "192.0.2.21".into(), hardware_address: "02:00:00:00:00:01".into() };
    assert_eq!(calls.last(), Some(&disconnect), "{calls:?}");
    assert!(calls.iter().any(|c| matches!(c, Call::ApplyRadius(_))), "its new VLAN is answered first: {calls:?}");
    assert_eq!(bounced(&mock), Vec::<u32>::new(), "the switch's port on the box never drops");
}

#[tokio::test]
pub(super) async fn a_tablet_on_a_switch_that_never_asked_radius_is_left_to_its_next_renewal() {
    let (engine, mock, tablet) = a_tablet_behind_a_reported_switch().await;

    engine.update_device(&tablet, &move_to(GroupId::home()), root(), None).await.unwrap();

    let mut served = served_from(&["02:00:00:00:00:01"], &[], &[]);
    served.groups[4].devices = vec!["02:00:00:00:00:15".into()];
    assert_eq!(mock.dhcp(), Some(served), "the trusted switch from the Infrastructure network's subnet");
    assert_eq!(disconnected(&mock), vec![]);
}

#[tokio::test]
pub(super) async fn that_a_switch_does_radius_is_kept_in_the_store_so_a_restarted_core_knows_it() {
    let (engine, _mock, _) = a_tablet_behind_a_reported_switch().await;

    engine.observed(the_switch_asked_radius()).await.unwrap();

    let switch = engine.store().seen_infrastructure().unwrap().pop().unwrap();
    assert_eq!(switch.radius_asked, Some(utc("2030-01-01T00:00:00Z")));
}
