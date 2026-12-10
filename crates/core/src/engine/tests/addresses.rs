//! The engine's tests: a device whose address is still to follow its group's subnet (#197), and what
//! the core logs of it (#196): each device served from another subnet and why, its new address with
//! the old one and that why, and a warning when it didn't follow.

use super::*;

const TABLET: &str = "02:00:00:00:00:01";

/// A lease of `address` for the tablet, as the HAL reports one the DHCP server holds: told again,
/// not granted just now.
pub(super) fn tablet_at(address: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: TABLET.into(),
        ip_address: address.into(),
        hostname: Some("tablet".into()),
        granted: None,
        asked_again: false,
        client: None,
    })
}

/// A lease of `address` for the tablet, which the DHCP server granted at `at` (a new one, or a
/// renewal).
pub(super) fn tablet_granted(address: &str, at: &str) -> Observation {
    let mut observation = tablet_at(address);
    observation.lease.as_mut().unwrap().granted = Some(Time(utc(at)));
    observation
}

/// The address numbered `host` in the subnet the appliance has at `address` (its own, `.1`).
pub(super) fn host(address: &str, host: u8) -> String {
    format!("{}.{host}", address.rsplit_once('.').unwrap().0)
}

/// The appliance's own address on the LAN (which is Home's subnet, #203), and in Visitors' subnet, as
/// the HAL was last handed them.
pub(super) fn appliance_addresses(mock: &MockHal) -> (String, String) {
    let networks = mock.networks().unwrap();
    let visitors = networks.groups.iter().find(|g| g.id == "visitors").unwrap().address.clone();
    (networks.lan_address, visitors)
}

/// An engine with the admin password saved, its clock at 12:00, and the tablet online on the LAN,
/// Home's subnet, placed in Visitors on the Devices step: Activate moves it into Visitors' subnet.
/// With the LAN's address and Visitors'.
pub(super) async fn tablet_on_the_lan() -> (Arc<Engine>, Arc<MockHal>, DeviceId, (String, String)) {
    let (engine, mock) = engine_with_password().await;
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    let addresses = appliance_addresses(&mock);
    engine.observed(tablet_at(&host(&addresses.0, 23))).await.unwrap();
    engine.observed(presence(TABLET, true)).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), None).await.unwrap();
    (engine, mock, tablet, addresses)
}

#[tokio::test]
pub(super) async fn after_activate_a_device_on_the_lan_is_moving_to_its_groups_subnet_until_it_renews_there() {
    let (engine, mock, tablet, (_, visitors)) = tablet_on_the_lan().await;
    assert_eq!(engine.device(&tablet).unwrap().status.moving, None, "before Activate it is served from the LAN");
    let mut live = engine.subscribe();

    engine.activate(root_on_the_web()).await.unwrap();

    let moving = engine.device(&tablet).unwrap().status.moving.expect("it holds its LAN address still");
    assert_eq!(moving.router_address, visitors);
    assert_eq!(moving.subnet, format!("{}/24", host(&visitors, 0)));
    assert_eq!(moving.by.0.timestamp(), utc("2030-01-07T12:02:30Z"), "its LAN lease's end, with the grace");
    assert!(!moving.overdue);
    let heard = std::iter::from_fn(|| live.try_recv().ok())
        .any(|c| matches!(c, Changed::Device(d) if d.status.moving.is_some()));
    assert!(heard, "clients hear it");
    assert_eq!(mock.alarm().and_then(|a| a.wake_at), Some(Time(utc("2030-01-07T12:02:30Z"))), "woken when it is due");

    engine.observed(tablet_at(&host(&visitors, 17))).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().status.moving, None, "it took its new address");
}

#[tokio::test]
pub(super) async fn after_activate_a_new_devices_first_address_is_in_untrusteds_subnet_where_it_stays() {
    let (engine, mock) = engine_with_password().await;
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    engine.activate(root_on_the_web()).await.unwrap();
    let networks = mock.networks().unwrap();
    let untrusted = networks.groups.iter().find(|g| g.id == "untrusted").unwrap().address.clone();
    assert_eq!(mock.dhcp().unwrap().newcomers.as_deref(), Some("untrusted"), "newcomers from Untrusted's (#206)");
    let bounced_before = mock.calls().iter().filter(|c| matches!(c, Call::BouncePort(_))).count();

    let (observed, log) = logged(async {
        engine.observed(tablet_granted(&host(&untrusted, 23), "2030-01-07T12:00:10Z")).await?;
        engine.observed(presence(TABLET, true)).await
    })
    .await;
    observed.unwrap();

    let tablet = engine.devices().unwrap()[0].clone();
    assert_eq!(tablet.spec.group, GroupId::untrusted());
    assert_eq!(tablet.status.moving, None, "served from the subnet its first address is in");
    assert!(!log.contains("is served from"), "no move to log:\n{log}");
    let bounced = mock.calls().iter().filter(|c| matches!(c, Call::BouncePort(_))).count();
    assert_eq!(bounced, bounced_before, "nothing to bounce");
}

#[tokio::test]
pub(super) async fn a_device_still_on_its_old_subnet_past_its_leases_end_is_overdue() {
    let (engine, mock, tablet, _) = tablet_on_the_lan().await;
    engine.activate(root_on_the_web()).await.unwrap();
    let mut live = engine.subscribe();

    clock_at(&engine, &mock, "2030-01-07T12:02:30Z").await;

    assert!(engine.device(&tablet).unwrap().status.moving.unwrap().overdue);
    let heard = std::iter::from_fn(|| live.try_recv().ok())
        .any(|c| matches!(c, Changed::Device(d) if d.status.moving.as_ref().is_some_and(|m| m.overdue)));
    assert!(heard, "clients hear it as the alarm wakes the core");
}

/// The one line of `log` that contains `what`, which must be at `level` (`INFO`, `WARN`).
fn line<'a>(log: &'a str, level: &str, what: &str) -> &'a str {
    let line = log.lines().find(|l| l.contains(what)).unwrap_or_else(|| panic!("{what:?} isn't logged:\n{log}"));
    assert!(line.trim_start().starts_with(level), "{line}");
    line
}

/// A subnet as the log names it, by the appliance's own address in it.
fn subnet(address: &str) -> String {
    format!("{}/24", host(address, 0))
}

#[tokio::test]
pub(super) async fn activate_logs_each_device_served_from_its_groups_subnet_and_its_new_address_says_why() {
    let (engine, _mock, _, (lan, visitors)) = tablet_on_the_lan().await;

    let (activated, log) = logged(engine.activate(root_on_the_web())).await;
    activated.unwrap();
    line(
        &log,
        "INFO",
        &format!(
            "device \"tablet\" ({TABLET}) is served from access group \"Visitors\"'s subnet {} now, after access group \
             \"Home\"'s subnet {}: Activate",
            subnet(&visitors),
            subnet(&lan)
        ),
    );

    let (renewed, log) = logged(engine.observed(tablet_at(&host(&visitors, 17)))).await;
    renewed.unwrap();
    line(
        &log,
        "INFO",
        &format!(
            "device \"tablet\" ({TABLET}) has a new address, {} in access group \"Visitors\"'s subnet {}, after {} in \
             access group \"Home\"'s subnet {}: Activate",
            host(&visitors, 17),
            subnet(&visitors),
            host(&lan, 23),
            subnet(&lan)
        ),
    );
}

#[tokio::test]
pub(super) async fn a_move_and_a_group_given_another_subnet_are_the_why_of_a_devices_new_address() {
    let (engine, mock, tablet, (_, visitors)) = tablet_on_the_lan().await;
    engine.activate(root_on_the_web()).await.unwrap();
    engine.observed(tablet_at(&host(&visitors, 17))).await.unwrap();

    let (moved, log) =
        logged(engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None)).await;
    moved.unwrap();
    let served = line(&log, "INFO", "is served from access group \"Untrusted\"'s subnet");
    assert!(served.ends_with("it moved from access group \"Visitors\" to access group \"Untrusted\""), "{served}");
    let untrusted = mock.networks().unwrap().groups.iter().find(|g| g.id == "untrusted").unwrap().address.clone();
    let (renewed, log) = logged(engine.observed(tablet_at(&host(&untrusted, 9)))).await;
    renewed.unwrap();
    let new = line(&log, "INFO", &format!("has a new address, {}", host(&untrusted, 9)));
    assert!(new.ends_with("it moved from access group \"Visitors\" to access group \"Untrusted\""), "{new}");

    let readdress = GroupSpecPatch { subnet: Some("10.20.30.0/24".into()), ..Default::default() };
    let (readdressed, log) =
        logged(engine.update_group(&GroupId::untrusted(), &readdress, root_on_the_web(), None)).await;
    readdressed.unwrap();
    let served = line(&log, "INFO", "is served from access group \"Untrusted\"'s subnet 10.20.30.0/24 now");
    assert!(served.ends_with("access group \"Untrusted\" was given another subnet"), "{served}");
}

#[tokio::test]
pub(super) async fn a_device_that_did_not_follow_is_a_warning_past_its_leases_end_or_when_it_renews_its_old_address() {
    let (engine, mock, tablet, (lan, visitors)) = tablet_on_the_lan().await;
    engine.activate(root_on_the_web()).await.unwrap();

    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T12:02:30Z")).await;
    line(
        &log,
        "WARN",
        &format!(
            "device \"tablet\" ({TABLET}) still holds {} past the end of its lease, so it didn't follow to {}",
            host(&lan, 23),
            subnet(&visitors)
        ),
    );
    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T12:03:00Z")).await;
    assert!(!log.contains("didn't follow"), "warned once:\n{log}");

    // The DHCP server granted it a renewal of its old address after the hand-over.
    let (renewed, log) = logged(engine.observed(tablet_granted(&host(&lan, 23), "2030-01-07T12:03:00Z"))).await;
    renewed.unwrap();
    line(
        &log,
        "WARN",
        &format!(
            "device \"tablet\" ({TABLET}) renewed {} in access group \"Home\"'s subnet {}, although it is served from {} \
             now",
            host(&lan, 23),
            subnet(&lan),
            subnet(&visitors)
        ),
    );
    let moving = engine.device(&tablet).unwrap().status.moving.unwrap();
    assert_eq!(moving.by.0.timestamp(), utc("2030-01-07T12:05:30Z"), "a full lease from its renewal");
    assert!(!moving.overdue);
}

// ---- #200: no false warning from a lease that began long before the hand-over, nor from one told again ----

#[tokio::test]
pub(super) async fn a_lease_begun_long_before_activate_and_told_again_at_the_hand_over_is_no_warning_until_a_lease_after_it()
 {
    let (engine, mock, tablet, (lan, visitors)) = tablet_on_the_lan().await;
    // Its lease came at 12:00; the device renewed it since, which dnsmasq tells nobody.
    clock_at(&engine, &mock, "2030-01-07T15:00:00Z").await;

    let (activated, log) = logged(engine.activate(root_on_the_web())).await;
    activated.unwrap();
    assert!(!log.contains("didn't follow"), "{log}");
    // The hand-over restarts dnsmasq and has it read its hosts again: each time it tells every lease
    // again. A renewal it granted just before the hand-over is heard just after it.
    let (_, log) = logged(async {
        for _ in 0..3 {
            engine.observed(tablet_at(&host(&lan, 23))).await.unwrap();
        }
        engine.observed(tablet_granted(&host(&lan, 23), "2030-01-07T14:59:59Z")).await.unwrap();
    })
    .await;

    assert!(!log.contains("didn't follow"), "{log}");
    let moving = engine.device(&tablet).unwrap().status.moving.unwrap();
    assert_eq!(moving.by.0.timestamp(), utc("2030-01-07T15:02:30Z"), "a full LAN lease after the hand-over");
    assert!(!moving.overdue, "it is not \"Still on its old address\"");
    assert_eq!(mock.alarm().and_then(|a| a.wake_at), Some(Time(utc("2030-01-07T15:02:30Z"))));
    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T15:02:29Z")).await;
    assert!(!log.contains("didn't follow"), "{log}");

    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T15:02:30Z")).await;
    line(
        &log,
        "WARN",
        &format!(
            "device \"tablet\" ({TABLET}) still holds {} past the end of its lease, so it didn't follow to {}",
            host(&lan, 23),
            subnet(&visitors)
        ),
    );
    assert_eq!(log.matches("didn't follow").count(), 1, "once:\n{log}");
    assert!(engine.device(&tablet).unwrap().status.moving.unwrap().overdue);

    // Told again, its lease used up no why: its new address still says it.
    let (_, log) = logged(engine.observed(tablet_granted(&host(&visitors, 17), "2030-01-07T15:03:00Z"))).await;
    assert!(line(&log, "INFO", "has a new address").ends_with(": Activate"), "{log}");
}

#[tokio::test]
pub(super) async fn a_move_long_after_a_devices_group_lease_began_and_its_lease_told_again_is_no_warning() {
    let (engine, mock, tablet, (_, visitors)) = tablet_on_the_lan().await;
    engine.activate(root_on_the_web()).await.unwrap();
    engine.observed(tablet_granted(&host(&visitors, 17), "2030-01-07T12:00:00Z")).await.unwrap();
    clock_at(&engine, &mock, "2030-01-07T18:00:00Z").await;

    let (_, log) = logged(async {
        engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
        // dnsmasq reads its hosts again, and tells every lease again.
        engine.observed(tablet_at(&host(&visitors, 17))).await.unwrap();
    })
    .await;

    assert!(!log.contains("didn't follow"), "{log}");
    let moving = engine.device(&tablet).unwrap().status.moving.unwrap();
    assert_eq!(moving.by.0.timestamp(), utc("2030-01-07T18:04:30Z"), "a full group lease after the move");
    assert!(!moving.overdue);
}

#[tokio::test]
pub(super) async fn after_a_restart_of_the_core_a_device_on_its_old_subnet_has_a_full_lease_from_the_first_hand_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let (lan, visitors) = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
        let addresses = appliance_addresses(&mock);
        engine.observed(tablet_at(&host(&addresses.0, 23))).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        addresses
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    mock.set_time(utc("2030-01-07T15:00:00Z"));
    let (connected, log) = logged(engine.connected(mock.clone(), BOX.to_vec())).await;
    connected.unwrap();
    let cant_tell = line(&log, "INFO", "the core can't tell when these devices were handed over");
    assert!(
        cant_tell.contains(&format!(
            "device \"tablet\" ({TABLET}) at {}, served from {}",
            host(&lan, 23),
            subnet(&visitors)
        )),
        "{cant_tell}"
    );
    // The HAL tells the leases it holds, and who is online.
    let (_, log) = logged(async {
        engine.observed(tablet_at(&host(&lan, 23))).await.unwrap();
        engine.observed(presence(TABLET, true)).await.unwrap();
    })
    .await;

    assert!(!log.contains("didn't follow"), "{log}");
    let tablet = engine.devices().unwrap()[0].id.clone();
    let moving = engine.device(&tablet).unwrap().status.moving.unwrap();
    assert_eq!(moving.by.0.timestamp(), utc("2030-01-07T15:02:30Z"), "a full lease from the first hand-over");
    assert!(!moving.overdue);
    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T15:02:30Z")).await;
    line(&log, "WARN", "still holds");
}

// ---- #203: Home's subnet is the LAN subnet, so a device found during setup doesn't move at Activate ----

#[tokio::test]
pub(super) async fn activate_moves_no_device_in_home_and_logs_no_hand_over_for_it() {
    let (engine, mock) = engine_with_password().await;
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    let (lan, _) = appliance_addresses(&mock);
    engine.observed(tablet_at(&host(&lan, 23))).await.unwrap();
    engine.observed(presence(TABLET, true)).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    let (activated, log) = logged(engine.activate(root_on_the_web())).await;
    activated.unwrap();

    assert!(!log.contains("is served from"), "no hand-over:\n{log}");
    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.group, device.status.moving), (GroupId::home(), None), "it keeps its address");
    let moving = std::iter::from_fn(|| live.try_recv().ok())
        .any(|c| matches!(c, Changed::Device(d) if d.status.moving.is_some()));
    assert!(!moving, "clients hear of no move");
    assert_eq!(mock.alarm().and_then(|a| a.wake_at), None, "nothing to wait for");
    assert_eq!(super::moves::bounced(&mock), Vec::<u32>::new());
}
