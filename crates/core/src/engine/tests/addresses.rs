//! The engine's tests: a device whose address is still to follow its group's subnet (#197), and what
//! the core logs of it (#196): each device served from another subnet and why, its new address with
//! the old one and that why, and a warning when it didn't follow.

use super::*;

const TABLET: &str = "02:00:00:00:00:01";

/// A lease of `address` for the tablet.
pub(super) fn tablet_at(address: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: TABLET.into(),
        ip_address: address.into(),
        hostname: Some("tablet".into()),
        granted: None,
    })
}

/// The address numbered `host` in the subnet the appliance has at `address` (its own, `.1`).
pub(super) fn host(address: &str, host: u8) -> String {
    format!("{}.{host}", address.rsplit_once('.').unwrap().0)
}

/// The appliance's own address on the LAN, and in Home's subnet, as the HAL was last handed them.
pub(super) fn appliance_addresses(mock: &MockHal) -> (String, String) {
    let networks = mock.networks().unwrap();
    let home = networks.groups.iter().find(|g| g.id == "home").unwrap().address.clone();
    (networks.lan_address, home)
}

/// An engine with the admin password saved, its clock at 12:00, and the tablet online on the LAN,
/// placed in Home: Activate moves it into Home's subnet. With the LAN's address and Home's.
pub(super) async fn tablet_on_the_lan() -> (Arc<Engine>, Arc<MockHal>, DeviceId, (String, String)) {
    let (engine, mock) = engine_with_password().await;
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    let addresses = appliance_addresses(&mock);
    engine.observed(tablet_at(&host(&addresses.0, 23))).await.unwrap();
    engine.observed(presence(TABLET, true)).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    (engine, mock, tablet, addresses)
}

#[tokio::test]
pub(super) async fn after_activate_a_device_on_the_lan_is_moving_to_its_groups_subnet_until_it_renews_there() {
    let (engine, mock, tablet, (_, home)) = tablet_on_the_lan().await;
    assert_eq!(engine.device(&tablet).unwrap().status.moving, None, "before Activate it is served from the LAN");
    let mut live = engine.subscribe();

    engine.activate(root_on_the_web()).await.unwrap();

    let moving = engine.device(&tablet).unwrap().status.moving.expect("it holds its LAN address still");
    assert_eq!(moving.router_address, home);
    assert_eq!(moving.subnet, format!("{}/24", host(&home, 0)));
    assert_eq!(moving.by.0.timestamp(), utc("2030-01-07T12:02:30Z"), "its LAN lease's end, with the grace");
    assert!(!moving.overdue);
    let heard = std::iter::from_fn(|| live.try_recv().ok())
        .any(|c| matches!(c, Changed::Device(d) if d.status.moving.is_some()));
    assert!(heard, "clients hear it");
    assert_eq!(mock.alarm().and_then(|a| a.wake_at), Some(Time(utc("2030-01-07T12:02:30Z"))), "woken when it is due");

    engine.observed(tablet_at(&host(&home, 17))).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().status.moving, None, "it took its new address");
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
    let (engine, _mock, _, (lan, home)) = tablet_on_the_lan().await;

    let (activated, log) = logged(engine.activate(root_on_the_web())).await;
    activated.unwrap();
    line(
        &log,
        "INFO",
        &format!(
            "device \"tablet\" ({TABLET}) is served from access group \"Home\"'s subnet {} now, after the LAN subnet {}: \
             Activate",
            subnet(&home),
            subnet(&lan)
        ),
    );

    let (renewed, log) = logged(engine.observed(tablet_at(&host(&home, 17)))).await;
    renewed.unwrap();
    line(
        &log,
        "INFO",
        &format!(
            "device \"tablet\" ({TABLET}) has a new address, {} in access group \"Home\"'s subnet {}, after {} in the LAN \
             subnet {}: Activate",
            host(&home, 17),
            subnet(&home),
            host(&lan, 23),
            subnet(&lan)
        ),
    );
}

#[tokio::test]
pub(super) async fn a_move_and_a_group_given_another_subnet_are_the_why_of_a_devices_new_address() {
    let (engine, mock, tablet, (_, home)) = tablet_on_the_lan().await;
    engine.activate(root_on_the_web()).await.unwrap();
    engine.observed(tablet_at(&host(&home, 17))).await.unwrap();

    let (moved, log) =
        logged(engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), None)).await;
    moved.unwrap();
    let served = line(&log, "INFO", "is served from access group \"Visitors\"'s subnet");
    assert!(served.ends_with("it moved from access group \"Home\" to access group \"Visitors\""), "{served}");
    let visitors = mock.networks().unwrap().groups.iter().find(|g| g.id == "visitors").unwrap().address.clone();
    let (renewed, log) = logged(engine.observed(tablet_at(&host(&visitors, 9)))).await;
    renewed.unwrap();
    let new = line(&log, "INFO", &format!("has a new address, {}", host(&visitors, 9)));
    assert!(new.ends_with("it moved from access group \"Home\" to access group \"Visitors\""), "{new}");

    let readdress = GroupSpecPatch { subnet: Some("10.20.30.0/24".into()), ..Default::default() };
    let (readdressed, log) =
        logged(engine.update_group(&GroupId::visitors(), &readdress, root_on_the_web(), None)).await;
    readdressed.unwrap();
    let served = line(&log, "INFO", "is served from access group \"Visitors\"'s subnet 10.20.30.0/24 now");
    assert!(served.ends_with("access group \"Visitors\" was given another subnet"), "{served}");
}

#[tokio::test]
pub(super) async fn a_device_that_did_not_follow_is_a_warning_past_its_leases_end_or_when_it_renews_its_old_address() {
    let (engine, mock, _, (lan, home)) = tablet_on_the_lan().await;
    engine.activate(root_on_the_web()).await.unwrap();

    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T12:02:30Z")).await;
    line(
        &log,
        "WARN",
        &format!(
            "device \"tablet\" ({TABLET}) still holds {} past the end of its lease, so it didn't follow to {}",
            host(&lan, 23),
            subnet(&home)
        ),
    );
    let (_, log) = logged(clock_at(&engine, &mock, "2030-01-07T12:03:00Z")).await;
    assert!(!log.contains("didn't follow"), "warned once:\n{log}");

    let (renewed, log) = logged(engine.observed(tablet_at(&host(&lan, 23)))).await;
    renewed.unwrap();
    line(
        &log,
        "WARN",
        &format!(
            "device \"tablet\" ({TABLET}) renewed {} in the LAN subnet {}, although it is served from {} now",
            host(&lan, 23),
            subnet(&lan),
            subnet(&home)
        ),
    );
}
