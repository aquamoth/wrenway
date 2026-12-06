//! The engine's tests: a device whose address is still to follow its group's subnet (#197), and what
//! the core logs of it (#196).

use super::*;

const TABLET: &str = "02:00:00:00:00:01";

/// A lease of `address` for the tablet.
pub(super) fn tablet_at(address: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: TABLET.into(),
        ip_address: address.into(),
        hostname: Some("tablet".into()),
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
