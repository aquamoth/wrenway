//! The engine's tests: the open door (#451): a new device goes straight into the access group it is
//! open to, and nobody else does.

use wrenway_hal::Radius;

use crate::resources::{OpenDoor, OpenDoorSpec};

use super::*;

const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:51";

/// An activated engine with the tablet in Untrusted, its HAL's clock at noon.
async fn at_noon() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    (engine, mock, tablet)
}

/// The device whose lease `observation` tells just asked for it and got it.
pub(super) fn just_granted(mut observation: Observation) -> Observation {
    observation.lease.as_mut().unwrap().granted = Some(wrenway_hal::Time("2030-01-07T12:00:00Z".parse().unwrap()));
    observation
}

/// A device with the hardware address `mac` joined: it asked for an address and got it.
fn joined(mac: &str, hostname: &str) -> Observation {
    just_granted(lease(mac, hostname))
}

async fn open_to(engine: &Engine, group: GroupId) -> OpenDoor {
    engine.open_the_door(&OpenDoorSpec { group }, root_on_the_web()).await.unwrap()
}

/// The device whose hardware address is `mac`.
fn device(engine: &Engine, mac: &str) -> Device {
    let has = |device: &Device| device.status.hardware_addresses.iter().any(|address| address == mac);
    engine.devices().unwrap().into_iter().find(has).unwrap_or_else(|| panic!("no device {mac}"))
}

fn group_of(engine: &Engine, mac: &str) -> GroupId {
    device(engine, mac).spec.group
}

#[tokio::test]
async fn a_new_device_goes_straight_into_the_group_and_history_says_who_let_it_in() {
    let (engine, mock, _) = at_noon().await;
    let door = open_to(&engine, GroupId::visitors()).await;
    assert_eq!((door.spec.group.clone(), door.status.seconds_left), (GroupId::visitors(), 300));
    let mut live = engine.subscribe();
    mock.clear_calls();

    engine.observed(joined(PHONE, "iPhone")).await.unwrap();

    let phone = device(&engine, PHONE);
    assert_eq!((phone.spec.name.as_str(), &phone.spec.group), ("iPhone", &GroupId::visitors()));
    let last = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(last.status.summary, "Let device \"iPhone\" into Visitors");
    assert_eq!(last.status.made_by, root_on_the_web());
    assert_eq!(engine.open_door().unwrap().status.let_in, std::slice::from_ref(&phone.id));
    let heard = drained(&mut live);
    let groups: Vec<_> = heard
        .iter()
        .filter_map(|c| match c {
            Changed::Device(d) if d.id == phone.id => Some(d.spec.group.clone()),
            _ => None,
        })
        .collect();
    assert!(!groups.is_empty() && groups.iter().all(|g| *g == GroupId::visitors()), "never in Untrusted: {groups:?}");
    let let_in = heard.iter().rev().find_map(|c| match c {
        Changed::OpenDoor(door) => door.clone(),
        _ => None,
    });
    assert_eq!(let_in.unwrap().status.let_in, [phone.id]);
    // The rules place it, and its address and VLAN were the group's before the core heard of it.
    let mut served = served_from(&[], &[PHONE], &[TABLET]);
    served.newcomers = Some("visitors".into());
    assert_eq!(mock.dhcp(), Some(served));
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[PHONE], &[TABLET]), &[])));
}

#[tokio::test]
async fn while_it_is_open_newcomers_get_the_groups_address_and_vlan_and_still_untrusteds_rules() {
    let (engine, mock, _) = at_noon().await;

    open_to(&engine, GroupId::home()).await;

    let mut served = served_from(&[], &[], &[TABLET]);
    served.newcomers = Some("home".into());
    assert_eq!(mock.dhcp(), Some(served));
    assert_eq!(mock.radius(), Some(Radius { default_vlan: Some(10), ..answered(&engine, &[], &[], &[TABLET]) }));
    assert_eq!(mock.reachability().unwrap().default_group, "untrusted");
    let state = engine.store().state().unwrap();
    let wifi = engine.household_wifi(&state).unwrap();
    assert!(wifi.is_none_or(|wifi| wifi.default_vlan == Some(30)), "an access point's own list never opens");
}

#[tokio::test]
async fn a_device_known_before_stays_where_it_is() {
    let (engine, _mock, tablet) = at_noon().await;
    open_to(&engine, GroupId::home()).await;

    engine.observed(joined(TABLET, "tablet")).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
    assert_eq!(engine.open_door().unwrap().status.let_in, []);
}

#[tokio::test]
async fn several_new_devices_come_in_one_after_the_other() {
    let (engine, _mock, _) = at_noon().await;
    open_to(&engine, GroupId::visitors()).await;

    engine.observed(joined(PHONE, "iPhone")).await.unwrap();
    engine.observed(joined("02:00:00:00:00:52", "Pixel")).await.unwrap();

    let names: Vec<String> =
        engine.open_door().unwrap().status.let_in.iter().map(|id| engine.device(id).unwrap().spec.name).collect();
    assert_eq!(names, ["iPhone", "Pixel"]);
}

#[tokio::test]
async fn after_five_minutes_the_hals_alarm_closes_it_and_a_new_device_lands_in_untrusted() {
    let (engine, mock, _) = at_noon().await;
    open_to(&engine, GroupId::visitors()).await;
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T12:05:00Z"));
    engine.observed(joined(PHONE, "iPhone")).await.unwrap();
    let mut live = engine.subscribe();

    clock_at(&engine, &mock, "2030-01-07T12:05:00Z").await;

    assert_eq!(engine.open_door(), None);
    assert_eq!(drained(&mut live), [Changed::OpenDoor(None)]);
    assert_eq!(mock.dhcp(), Some(served_from(&[], &[PHONE], &[TABLET])));
    assert_eq!(mock.radius(), Some(answered(&engine, &[], &[PHONE], &[TABLET])));
    engine.observed(joined("02:00:00:00:00:52", "Pixel")).await.unwrap();
    assert_eq!(group_of(&engine, "02:00:00:00:00:52"), GroupId::untrusted());
    engine.observed(joined(PHONE, "iPhone")).await.unwrap();
    assert_eq!(group_of(&engine, PHONE), GroupId::visitors(), "back the next day, it is still there");
}

#[tokio::test]
async fn a_device_that_comes_as_time_is_up_is_not_let_in_though_the_alarm_is_still_on_its_way() {
    let (engine, mock, _) = at_noon().await;
    open_to(&engine, GroupId::visitors()).await;
    mock.set_time(utc("2030-01-07T12:05:00Z"));

    engine.observed(joined(PHONE, "iPhone")).await.unwrap();

    assert_eq!(group_of(&engine, PHONE), GroupId::untrusted());
    assert_eq!(engine.open_door(), None);
    assert_eq!(mock.dhcp(), Some(served_from(&[], &[], &[TABLET, PHONE])));
}

#[tokio::test]
async fn a_clock_set_back_closes_it() {
    let (engine, mock, _) = at_noon().await;
    open_to(&engine, GroupId::visitors()).await;

    clock_at(&engine, &mock, "2030-01-07T11:00:00Z").await;

    assert_eq!(engine.open_door(), None);
}

#[tokio::test]
async fn one_taken_out_again_stays_out_though_the_door_is_open() {
    let (engine, _mock, _) = at_noon().await;
    open_to(&engine, GroupId::visitors()).await;
    engine.observed(joined(PHONE, "iPhone")).await.unwrap();
    let phone = device(&engine, PHONE).id;

    engine.update_device(&phone, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
    engine.observed(joined(PHONE, "iPhone")).await.unwrap();

    assert_eq!(group_of(&engine, PHONE), GroupId::untrusted());
    assert_eq!(engine.open_door().unwrap().status.let_in, [phone]);
}

#[tokio::test]
async fn a_new_device_seen_on_the_network_before_its_lease_is_not_sent_to_untrusted_in_between() {
    let (engine, mock, _) = at_noon().await;
    open_to(&engine, GroupId::visitors()).await;
    mock.clear_calls();

    engine.observed(online_at(PHONE, "192.0.2.51")).await.unwrap();

    let moved = |call: &Call| matches!(call, Call::ApplyDhcp(_) | Call::ApplyRadius(_));
    assert!(!handed(&mock).iter().any(moved), "still a newcomer, on the group's subnet and VLAN");
    engine.observed(joined(PHONE, "iPhone")).await.unwrap();
    assert_eq!(device(&engine, PHONE).spec.name, "iPhone", "named as it asked for its address");
    assert_eq!(group_of(&engine, PHONE), GroupId::visitors());
}

#[tokio::test]
async fn a_forgotten_device_heard_again_is_new_and_is_let_in() {
    let (engine, _mock, tablet) = at_noon().await;
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();
    open_to(&engine, GroupId::home()).await;

    engine.observed(joined(TABLET, "tablet")).await.unwrap();

    assert_eq!(group_of(&engine, TABLET), GroupId::home());
}

#[tokio::test]
async fn a_device_forgotten_while_it_is_connected_is_let_in_with_its_next_lease() {
    let (engine, mock, tablet) = at_noon().await;
    engine.observed(joined(TABLET, "tablet")).await.unwrap();
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();
    // Still on the Wi-Fi, so it is heard again before anybody shows the code.
    engine.observed(online_at(TABLET, "192.0.2.21")).await.unwrap();
    assert_eq!(group_of(&engine, TABLET), GroupId::untrusted());
    clock_at(&engine, &mock, "2030-01-07T12:01:00Z").await;
    open_to(&engine, GroupId::visitors()).await;

    engine.observed(joined(TABLET, "tablet")).await.unwrap();

    assert_eq!(group_of(&engine, TABLET), GroupId::visitors());
}

#[tokio::test]
async fn a_forgotten_device_that_got_an_address_in_untrusted_since_stays_there() {
    let (engine, mock, tablet) = at_noon().await;
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();
    engine.observed(joined(TABLET, "tablet")).await.unwrap();
    clock_at(&engine, &mock, "2030-01-07T12:01:00Z").await;
    open_to(&engine, GroupId::visitors()).await;

    engine.observed(joined(TABLET, "tablet")).await.unwrap();

    assert_eq!(group_of(&engine, TABLET), GroupId::untrusted());
    assert_eq!(engine.open_door().unwrap().status.let_in, []);
}

#[tokio::test]
async fn a_forgotten_device_that_isnt_there_is_not_let_in_as_its_lease_is_told_again() {
    let (engine, _mock, tablet) = at_noon().await;
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();
    open_to(&engine, GroupId::home()).await;

    // The DHCP server tells every lease it holds again when it grants another device one.
    engine.observed(lease(TABLET, "tablet")).await.unwrap();

    assert_eq!(group_of(&engine, TABLET), GroupId::untrusted());
    assert_eq!(engine.open_door().unwrap().status.let_in, []);
    engine.observed(joined(TABLET, "tablet")).await.unwrap();
    assert_eq!(group_of(&engine, TABLET), GroupId::home(), "now it is there");
}

#[tokio::test]
async fn opening_another_closes_the_first_and_a_page_closes_only_its_own() {
    let (engine, _mock, _) = at_noon().await;
    let first = open_to(&engine, GroupId::visitors()).await;
    let second = open_to(&engine, GroupId::home()).await;

    engine.close_the_door(&first.id).await.unwrap();

    assert_eq!(engine.open_door().map(|door| door.id), Some(second.id.clone()));
    engine.observed(joined(PHONE, "iPhone")).await.unwrap();
    assert_eq!(group_of(&engine, PHONE), GroupId::home());
    engine.close_the_door(&second.id).await.unwrap();
    assert_eq!(engine.open_door(), None);
    engine.close_the_door(&second.id).await.unwrap();
}

#[tokio::test]
async fn closing_it_has_newcomers_served_from_untrusted_again() {
    let (engine, mock, _) = at_noon().await;
    let door = open_to(&engine, GroupId::visitors()).await;

    engine.close_the_door(&door.id).await.unwrap();

    assert_eq!(mock.dhcp(), Some(served_from(&[], &[], &[TABLET])));
    assert_eq!(mock.radius(), Some(answered(&engine, &[], &[], &[TABLET])));
    assert_eq!(mock.alarm(), Some(Alarm::default()));
}

#[tokio::test]
async fn it_is_refused_before_activate_from_nobody_and_to_a_group_no_new_device_goes_into() {
    let (engine, _mock) = engine_with_password().await;
    let to = |group: GroupId| OpenDoorSpec { group };
    let before = refused(engine.open_the_door(&to(GroupId::home()), root_on_the_web()).await);
    assert_eq!((before.kind, before.code()), (RefusalKind::Conflict, "not_activated"));
    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!(refused(engine.open_the_door(&to(GroupId::home()), None).await).code(), "not_signed_in");
    for (group, code) in [
        (GroupId::untrusted(), "no_door_there"),
        (GroupId::black_hole(), "no_door_there"),
        (GroupId("own-9".into()), "no_such_group"),
    ] {
        assert_eq!(refused(engine.open_the_door(&to(group), root_on_the_web()).await).code(), code);
    }
    engine.disconnected().await;
    assert_eq!(refused(engine.open_the_door(&to(GroupId::home()), root_on_the_web()).await).code(), "no_hal");
    assert_eq!(engine.open_door(), None);
}

#[tokio::test]
async fn it_closes_with_its_group_and_when_the_hal_goes_away() {
    let (engine, _mock, _) = at_noon().await;
    let own = engine.create_group(&named("Guests"), root_on_the_web()).await.unwrap().id;
    open_to(&engine, own.clone()).await;
    engine.delete_group(&own, &GroupId::untrusted(), root_on_the_web(), None).await.unwrap();
    assert_eq!(engine.open_door(), None);

    open_to(&engine, GroupId::visitors()).await;
    let mut live = engine.subscribe();
    engine.disconnected().await;

    assert_eq!(engine.open_door(), None);
    assert!(drained(&mut live).contains(&Changed::OpenDoor(None)));
}

#[tokio::test]
async fn a_switch_nobody_trusts_keeps_its_place_and_goes_through_no_door() {
    use super::infrastructure::{infrastructure_patch, with_a_switch};
    let (engine, mock, switch) = with_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(false)), root()).await.unwrap();

    open_to(&engine, GroupId::home()).await;
    engine.observed(joined("02:00:00:00:00:15", "hall-switch")).await.unwrap();

    let served = mock.dhcp().unwrap();
    let untrusted = served.groups.iter().find(|g| g.id == "untrusted").unwrap();
    assert_eq!(untrusted.devices, ["02:00:00:00:00:15"]);
    assert_eq!(engine.open_door().unwrap().status.let_in, []);
}
