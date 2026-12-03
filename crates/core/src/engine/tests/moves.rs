//! The engine's tests: what follows a device's move to another access group.

use super::*;
use crate::state::LanSubnet;

/// Every port the HAL was asked to bounce, in order.
fn bounced(mock: &MockHal) -> Vec<u32> {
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

    engine.activate(root_on_the_web()).await.unwrap();
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

    assert_eq!(mock.dhcp(), Some(served_from(&[], &[], &["02:00:00:00:00:01"])));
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
