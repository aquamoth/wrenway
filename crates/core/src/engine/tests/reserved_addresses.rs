//! The engine's tests: addresses reserved for a device (#496), whether the appliance has seen it or not.

use std::net::Ipv4Addr;

use wrenway_hal::DhcpReservation;

use crate::{resources::OpenDoorSpec, state::ReservedAddressSpecPatch};

use super::*;

const TABLET: &str = "02:00:00:00:00:01";
/// The smart-home hub, which the appliance has never seen.
const HUB: &str = "02:00:00:00:00:61";

/// `group`'s subnet now, and its address with the host part `host`.
fn at(engine: &Engine, group: &GroupId, host: u8) -> Ipv4Addr {
    let [a, b, c, _] = engine.group(group).unwrap().spec.subnet.unwrap().network.octets();
    Ipv4Addr::new(a, b, c, host)
}

fn address(ip: impl ToString) -> ReservedAddressSpecPatch {
    ReservedAddressSpecPatch { ip_address: ip.to_string(), name: None }
}

fn named(ip: impl ToString, name: &str) -> ReservedAddressSpecPatch {
    ReservedAddressSpecPatch { name: Some(name.into()), ..address(ip) }
}

async fn reserve(engine: &Engine, mac: &str, spec: ReservedAddressSpecPatch) -> Result<ReservedAddress, Error> {
    engine.reserve_address(mac, &spec, root_on_the_web()).await
}

/// What the DHCP area keeps for whom, or for nobody (`-`), as the HAL last got it.
fn kept(mock: &MockHal) -> Vec<(String, String)> {
    let reserved = mock.dhcp().expect("the HAL was handed the DHCP area").reserved;
    reserved
        .into_iter()
        .map(|DhcpReservation { hardware_address, ip_address }| {
            (hardware_address.unwrap_or_else(|| "-".into()), ip_address)
        })
        .collect()
}

fn pair(mac: &str, ip: impl ToString) -> (String, String) {
    (mac.into(), ip.to_string())
}

/// The hardware addresses the DHCP area serves from `group`'s subnet.
fn served_in(mock: &MockHal, group: &GroupId) -> Vec<String> {
    let groups = mock.dhcp().unwrap().groups;
    groups.into_iter().find(|g| g.id == group.0).map(|g| g.devices).unwrap_or_default()
}

fn device(engine: &Engine, mac: &str) -> Option<Device> {
    engine.devices().unwrap().into_iter().find(|d| d.status.hardware_addresses.iter().any(|a| a == mac))
}

/// An access group of its own for the smart home, in `10.20.50.0/24`: the router picks its other subnets
/// at random, and never one of these.
async fn smart_home(engine: &Engine) -> GroupId {
    let spec =
        GroupSpecPatch { name: Some("Smart home".into()), subnet: Some("10.20.50.0/24".into()), ..Default::default() };
    engine.create_group(&spec, root_on_the_web()).await.unwrap().id
}

#[tokio::test]
async fn a_device_never_seen_is_served_its_address_in_that_group_and_is_there_under_its_name_when_it_turns_up() {
    let (engine, mock, _) = activated_with_a_tablet().await;
    let group = smart_home(&engine).await;

    let made = reserve(&engine, "02-00-00-00-00-61", named("10.20.50.20", "Smart-home hub")).await.unwrap();

    assert_eq!((made.id.as_str(), &made.status.group, &made.status.device), (HUB, &Some(group.clone()), &None));
    assert!(made.status.in_use);
    assert_eq!(kept(&mock), [pair(HUB, "10.20.50.20")]);
    assert_eq!(served_in(&mock, &group), [HUB], "its very first request is answered in that subnet");
    assert_eq!(summaries(&engine).last().unwrap(), "Reserved 10.20.50.20 for \"Smart-home hub\"");
    assert_eq!(device(&engine, HUB), None, "nobody has seen it yet");

    engine.observed(lease(HUB, "hub-7f3a")).await.unwrap();

    let hub = device(&engine, HUB).unwrap();
    assert_eq!((hub.spec.name.as_str(), &hub.spec.group), ("Smart-home hub", &group));
    assert_eq!(engine.reserved_address(HUB).unwrap().status.device, Some(hub.id));
    assert_eq!((kept(&mock), served_in(&mock, &group)), (vec![pair(HUB, "10.20.50.20")], vec![HUB.to_string()]));
}

#[tokio::test]
async fn a_device_never_seen_gets_its_groups_vlan_from_radius_and_not_the_one_of_an_open_door() {
    let (engine, mock, _) = activated_with_a_tablet().await;
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    reserve(&engine, HUB, address(at(&engine, &GroupId::home(), 20))).await.unwrap();
    assert_eq!(mock.radius(), Some(answered(&engine, &[HUB], &[], &[TABLET])));

    engine.open_the_door(&OpenDoorSpec { group: GroupId::visitors() }, root_on_the_web()).await.unwrap();
    engine.observed(door::just_granted(lease(HUB, "hub"))).await.unwrap();

    assert_eq!(device(&engine, HUB).unwrap().spec.group, GroupId::home());
}

#[tokio::test]
async fn an_offline_device_is_given_an_address_another_one_and_none_and_stays_in_its_group() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.observed(presence(TABLET, false)).await.unwrap();
    let [first, second] = [20, 254].map(|host| at(&engine, &GroupId::home(), host));

    let made = reserve(&engine, TABLET, address(first)).await.unwrap();
    assert_eq!((made.status.device, made.status.in_use), (Some(tablet.clone()), true));
    assert_eq!(kept(&mock), [pair(TABLET, first)]);
    reserve(&engine, TABLET, address(second)).await.unwrap();
    assert_eq!(kept(&mock), [pair(TABLET, second)], "one address for each hardware address");
    engine.release_address(TABLET, root_on_the_web()).await.unwrap();

    assert_eq!((kept(&mock), engine.reserved_addresses().unwrap()), (vec![], vec![]));
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(
        summaries(&engine)[summaries(&engine).len() - 3..],
        [
            format!("Reserved {first} for \"tablet\""),
            format!("Changed the address reserved for \"tablet\" from {first} to {second}"),
            format!("Removed the address {second} reserved for \"tablet\""),
        ]
    );
}

#[tokio::test]
async fn a_device_in_its_group_only_by_its_address_stays_there_under_its_name_when_the_address_is_released() {
    let (engine, _, _) = activated_with_a_tablet().await;
    reserve(&engine, HUB, named(at(&engine, &GroupId::home(), 20), "Smart-home hub")).await.unwrap();
    engine.observed(lease(HUB, "hub-7f3a")).await.unwrap();

    engine.release_address(HUB, root_on_the_web()).await.unwrap();

    let hub = device(&engine, HUB).unwrap();
    assert_eq!((hub.spec.name.as_str(), hub.spec.group), ("Smart-home hub", GroupId::home()));
}

#[tokio::test]
async fn an_address_that_cant_be_reserved_is_refused_and_says_why() {
    let (engine, _, _) = activated_with_a_tablet().await;
    let untrusted = |host| at(&engine, &GroupId::untrusted(), host);
    reserve(&engine, HUB, address(untrusted(20))).await.unwrap();
    let before = summaries(&engine);

    for (mac, ip, code) in [
        (TABLET, "10.20.50".to_string(), "invalid_address"),
        ("02:00:00", untrusted(21).to_string(), "invalid_hardware_address"),
        (TABLET, "203.0.113.7".into(), "no_such_subnet"),
        (TABLET, untrusted(0).to_string(), "address_not_free"),
        (TABLET, untrusted(1).to_string(), "address_not_free"),
        (TABLET, untrusted(255).to_string(), "address_not_free"),
        (TABLET, untrusted(20).to_string(), "address_reserved"),
        (TABLET, at(&engine, &GroupId::home(), 20).to_string(), "other_group"),
    ] {
        assert_eq!(refused(reserve(&engine, mac, address(&ip)).await).code(), code, "{ip} for {mac}");
    }

    assert_eq!(refused(engine.release_address(TABLET, None).await).code(), "no_such_reserved_address");
    assert_eq!(summaries(&engine), before, "nothing changed");
    // The tablet's own group's, right up to the last there is.
    reserve(&engine, TABLET, address(untrusted(254))).await.unwrap();
}

#[tokio::test]
async fn no_address_is_reserved_before_activate_nor_for_a_switch() {
    let (engine, _) = engine_with_password().await;
    let home = at(&engine, &GroupId::home(), 20);
    assert_eq!(refused(reserve(&engine, HUB, address(home)).await).code(), "not_activated");

    let (engine, _, switch) = with_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();
    let refusal = refused(reserve(&engine, switch.status.hardware_address.as_deref().unwrap(), address(home)).await);
    assert_eq!(refusal.code(), "not_a_device");
}

#[tokio::test]
async fn a_device_moved_away_gets_an_ordinary_address_and_its_reserved_one_again_once_it_is_back() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let ip = at(&engine, &GroupId::untrusted(), 20);
    reserve(&engine, TABLET, address(ip)).await.unwrap();

    engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), None).await.unwrap();
    assert_eq!(kept(&mock), [pair("-", ip)], "nobody else gets it meanwhile");
    assert!(!engine.reserved_address(TABLET).unwrap().status.in_use);
    assert_eq!(refused(reserve(&engine, HUB, address(ip)).await).code(), "address_reserved", "still the tablet's");

    engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
    assert_eq!(kept(&mock), [pair(TABLET, ip)]);
    assert!(engine.reserved_address(TABLET).unwrap().status.in_use);
}

#[tokio::test]
async fn a_group_given_another_subnet_takes_all_its_reserved_addresses_along_when_there_is_room() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let group = smart_home(&engine).await;
    reserve(&engine, HUB, address("10.20.50.200")).await.unwrap();
    // One out of use, whose device is in Untrusted.
    engine.update_device(&tablet, &move_to(group.clone()), root_on_the_web(), None).await.unwrap();
    reserve(&engine, TABLET, address("10.20.50.20")).await.unwrap();
    engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
    let readdress = |subnet: &str| GroupSpecPatch { subnet: Some(subnet.into()), ..Default::default() };

    engine.update_group(&group, &readdress("10.20.60.0/24"), root_on_the_web(), None).await.unwrap();
    let small = engine.update_group(&group, &readdress("10.20.70.0/25"), root_on_the_web(), None).await;

    assert_eq!(refused(small).code(), "no_room_for_reserved");
    assert_eq!(kept(&mock), [pair("-", "10.20.60.20"), pair(HUB, "10.20.60.200")]);
}

#[tokio::test]
async fn a_deleted_group_takes_its_reserved_addresses_with_it_and_its_devices_move_on() {
    let (engine, mock, _) = activated_with_a_tablet().await;
    let group = smart_home(&engine).await;
    reserve(&engine, HUB, address("10.20.50.20")).await.unwrap();
    engine.observed(lease(HUB, "hub")).await.unwrap();
    let before = engine.revisions().unwrap().last().unwrap().id;

    engine.delete_group(&group, &GroupId::visitors(), root_on_the_web(), None).await.unwrap();

    assert_eq!((kept(&mock), engine.reserved_addresses().unwrap()), (vec![], vec![]));
    assert_eq!(device(&engine, HUB).unwrap().spec.group, GroupId::visitors());
    let summary = summaries(&engine).pop().unwrap();
    assert!(summary.contains("removed the reserved address 10.20.50.20"), "{summary}");

    engine.roll_back(before, root_on_the_web(), None).await.unwrap();
    assert_eq!(kept(&mock), [pair(HUB, "10.20.50.20")]);
    assert_eq!(device(&engine, HUB).unwrap().spec.group, group);
}

#[tokio::test]
async fn a_forgotten_devices_address_is_free_again() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let ip = at(&engine, &GroupId::untrusted(), 20);
    reserve(&engine, TABLET, address(ip)).await.unwrap();

    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();

    assert_eq!(kept(&mock), []);
    assert_eq!(
        summaries(&engine).last().unwrap(),
        &format!("Forgot device \"tablet\" and removed its reserved address {ip}")
    );
    reserve(&engine, HUB, address(ip)).await.unwrap();
}

#[tokio::test]
async fn a_reserved_address_is_announced_whenever_it_or_what_it_is_for_changes() {
    let (engine, _, tablet) = activated_with_a_tablet().await;
    let ip = at(&engine, &GroupId::untrusted(), 20);
    let mut live = engine.subscribe();
    let heard = |live: &mut _| {
        let last = drained(live).into_iter().rev().find_map(|changed| match changed {
            Changed::ReservedAddresses(all) => Some(all),
            _ => None,
        });
        last.map(|all| all.into_iter().map(|r| (r.id, r.status.in_use)).collect::<Vec<_>>())
    };

    reserve(&engine, TABLET, address(ip)).await.unwrap();
    assert_eq!(heard(&mut live), Some(vec![(TABLET.into(), true)]));
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    assert_eq!(heard(&mut live), Some(vec![(TABLET.into(), false)]));
    engine.release_address(TABLET, root_on_the_web()).await.unwrap();
    assert_eq!(heard(&mut live), Some(vec![]));
}
