//! The engine's tests: each access group's group subnet and group VLAN.

use wrenway_hal::GroupNetwork;

use super::*;
use crate::store::WindowAfter;

/// Each group's subnet, as the HAL was last handed them with the networks area.
fn group_networks(mock: &MockHal) -> Vec<GroupNetwork> {
    mock.networks().expect("the HAL was handed the networks").groups
}

/// `state` as a core from before group subnets saved it: no group has a subnet or a VLAN.
fn from_before_group_subnets(mut state: state::State) -> state::State {
    for spec in state.groups.values_mut() {
        spec.subnet = None;
        spec.vlan = None;
    }
    state
}

#[tokio::test]
pub(super) async fn the_first_hal_is_handed_a_subnet_for_every_group_and_homes_is_the_lan_subnet() {
    let (engine, mock) = connected_engine().await;

    let lan = lan(&mock);
    let networks = group_networks(&mock);
    let ids: Vec<&str> = networks.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(
        ids,
        ["home", "visitors", "untrusted", "black_hole", "infrastructure"],
        "and the Infrastructure network"
    );
    assert_eq!(networks[0].address, lan.address().to_string(), "Home's subnet is the box's first network (#203)");
    for group in &networks[1..] {
        let address: std::net::Ipv4Addr = group.address.parse().unwrap();
        assert!(!lan.contains(address), "{} is in the LAN subnet", group.address);
        assert_eq!((address.octets()[3], group.prefix), (1, 24), "the appliance on its first address");
    }
    let groups = engine.groups().unwrap();
    let vlans: Vec<Option<u16>> = groups.iter().map(|g| g.spec.vlan).collect();
    assert_eq!(vlans, [Some(10), Some(20), Some(30), Some(40)]);
    assert!(networks[..4].iter().all(|g| g.vlan.is_none()), "no group VLAN at the HAL before Activate");
    assert_eq!(networks[4].vlan, Some(99), "the Infrastructure network's VLAN is there already");
    let subnets: Vec<String> = groups.iter().map(|g| g.spec.subnet.unwrap().address().to_string()).collect();
    assert_eq!(subnets, networks[..4].iter().map(|g| g.address.clone()).collect::<Vec<_>>(), "in the store as handed");
}

#[tokio::test]
pub(super) async fn before_activate_a_new_device_is_in_home_on_homes_subnet_and_stays_there_through_activate() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].clone();
    let infrastructure = vec![wrenway_hal::DhcpGroup { id: "infrastructure".into(), devices: vec![] }];
    assert_eq!(tablet.spec.group, GroupId::home());
    assert_eq!(mock.dhcp().unwrap().groups, infrastructure, "served from the LAN subnet, which is Home's");
    let home = engine.group(&GroupId::home()).unwrap().spec.subnet.unwrap();
    assert_eq!(home, lan(&mock));

    the_wan_is_port_1(&engine).await;
    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!(mock.dhcp(), Some(served_from(&["02:00:00:00:00:01"], &[], &[])));
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.subnet, Some(home), "the same subnet");
    assert_eq!(engine.device(&tablet.id).unwrap().spec.group, GroupId::home(), "kept there");
}

#[tokio::test]
pub(super) async fn a_device_placed_in_visitors_before_activate_moves_to_visitors_subnet_at_activate() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(lease("02:00:00:00:00:02", "guest phone")).await.unwrap();
    let phone = engine.devices().unwrap()[1].id.clone();
    engine.update_device(&phone, &move_to(GroupId::visitors()), None, None).await.unwrap();

    the_wan_is_port_1(&engine).await;
    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!(mock.dhcp(), Some(served_from(&["02:00:00:00:00:01"], &["02:00:00:00:00:02"], &[])));
}

#[tokio::test]
pub(super) async fn after_activate_a_new_device_is_in_untrusted_on_untrusteds_subnet() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    the_wan_is_port_1(&engine).await;
    engine.activate(root_on_the_web()).await.unwrap();

    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();

    let laptop = engine.devices().unwrap()[1].clone();
    assert_eq!(laptop.spec.group, GroupId::untrusted());
    assert_eq!(mock.dhcp(), Some(served_from(&["02:00:00:00:00:01"], &[], &["02:00:00:00:00:02"])));
}

#[tokio::test]
pub(super) async fn before_activate_a_new_subnet_for_home_moves_the_lan_with_it_and_after_activate_it_doesnt() {
    let (engine, mock) = engine_with_password().await;
    let readdress = |subnet: &str| GroupSpecPatch { subnet: Some(subnet.into()), ..Default::default() };

    engine.update_group(&GroupId::home(), &readdress("10.20.30.0/24"), None, None).await.unwrap();

    assert_eq!(lan(&mock), "10.20.30.0/24".parse().unwrap(), "the box's first network moved with Home");
    assert_eq!(group_networks(&mock)[0].address, "10.20.30.1");

    engine.activate(root_on_the_web()).await.unwrap();
    engine.update_group(&GroupId::home(), &readdress("10.20.31.0/24"), root_on_the_web(), None).await.unwrap();

    assert_eq!(lan(&mock), "10.20.30.0/24".parse().unwrap(), "from Activate on the LAN subnet stays");
    assert_eq!(group_networks(&mock)[0].address, "10.20.31.1");
}

#[tokio::test]
pub(super) async fn before_activate_an_upstream_lease_in_a_group_subnet_makes_that_group_pick_another() {
    let (engine, mock) = connected_engine().await;
    let visitors = engine.group(&GroupId::visitors()).unwrap().spec.subnet.unwrap();

    engine.observed(upstream_in(2, visitors)).await.unwrap();

    let moved = engine.group(&GroupId::visitors()).unwrap().spec;
    assert_ne!(moved.subnet, Some(visitors));
    assert_eq!(moved.vlan, Some(20), "its VLAN stays");
    assert_eq!(group_networks(&mock)[1].address, moved.subnet.unwrap().address().to_string());
}

#[tokio::test]
pub(super) async fn before_activate_an_upstream_lease_in_the_lan_subnet_moves_home_with_it() {
    let (engine, mock) = connected_engine().await;
    let home = engine.group(&GroupId::home()).unwrap().spec.subnet.unwrap();

    engine.observed(upstream_in(2, home)).await.unwrap();

    let moved = engine.group(&GroupId::home()).unwrap().spec;
    assert_ne!(moved.subnet, Some(home));
    assert_eq!(moved.subnet, Some(lan(&mock)), "still the LAN subnet");
    assert_eq!(moved.vlan, Some(10), "its VLAN stays");
}

#[tokio::test]
pub(super) async fn the_group_subnets_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let first = MockHal::new();
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(first.clone(), BOX.to_vec()).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(group_networks(&second), group_networks(&first));
}

#[tokio::test]
pub(super) async fn a_store_from_before_group_subnets_gets_them_and_a_rollback_to_a_revision_from_before_keeps_them() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    // Revision 2, as a core from before group subnets saved it, and the state with it.
    let old = from_before_group_subnets(engine.store().state().unwrap());
    let made = RevisionStatus {
        made_at: utc("2030-01-01T00:00:00Z"),
        made_by: root_on_the_web(),
        summary: "Renamed device \"tablet\" to \"tablet\"".into(),
        same_as_now: true,
    };
    engine.store().save_revision(&old, &made, WindowAfter::Unchanged).unwrap();
    engine.disconnected().await;

    let later = MockHal::new();
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();
    let picked = group_networks(&later);
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.roll_back(RevisionId(2), root_on_the_web(), None).await.unwrap();

    assert_eq!(
        picked.len(),
        5,
        "every group and the Infrastructure network has its subnet again, with no new revision"
    );
    assert_eq!(summaries(&engine).len(), 4, "Activate, revision 2, the move and the rollback");
    assert_eq!(group_networks(&later), picked, "the rollback kept them");
    assert!(engine.groups().unwrap().iter().all(|g| g.spec.vlan.is_some()));
    assert_eq!(later.dhcp(), Some(served_from(&[], &[], &["02:00:00:00:00:01"])));
}
