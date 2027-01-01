//! The engine's tests: the recovery: one device alone with the box soon after boot.

use super::*;

pub(super) const ALONE: &str = "02:00:00:00:00:01";

pub(super) fn secs(s: i64) -> jiff::SignedDuration {
    jiff::SignedDuration::from_secs(s)
}

/// The HAL reports it heard these addresses, each on port 2.
pub(super) fn heard(addresses: &[&str]) -> Observation {
    Observation::heard(wrenway_hal::Heard {
        addresses: addresses.iter().map(|a| wrenway_hal::HeardAddress::on_port(a.to_string(), 2)).collect(),
        ..Default::default()
    })
}

/// The HAL's clock reads `at`, `since_boot` after the box booted, and wakes the core with it, as
/// at its alarm.
pub(super) async fn woken(engine: &Engine, mock: &MockHal, at: &str, since_boot: jiff::SignedDuration) {
    let at: jiff::Timestamp = at.parse().unwrap();
    mock.set_time(at);
    mock.set_since_boot(since_boot);
    engine.observed(Observation::clock(ClockReading::new(at, since_boot))).await.unwrap();
}

/// An activated appliance with the tablet in Untrusted, whose box booted 30 seconds ago at
/// noon, and whose HAL has heard only the tablet so far.
pub(super) async fn tablet_alone() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
    engine.observed(heard(&[ALONE])).await.unwrap();
    (engine, mock, tablet)
}

pub(super) fn recovery_group(mock: &MockHal) -> Option<AccessGroup> {
    mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "recovery")
}

#[tokio::test]
pub(super) async fn a_device_heard_alone_for_a_minute_after_boot_reaches_the_management_and_nothing_more() {
    let (engine, mock, _tablet) = tablet_alone().await;
    assert_eq!(recovery_group(&mock), None, "not before a minute of listening");
    assert_eq!(
        mock.alarm().unwrap().wake_at,
        Some(Time("2030-01-07T12:01:00Z".parse().unwrap())),
        "the core is woken once the minute is up"
    );

    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    let reach = mock.reachability().unwrap();
    assert_eq!(
        recovery_group(&mock),
        Some(AccessGroup {
            id: "recovery".into(),
            devices: vec![ALONE.into()],
            reaches: vec![],
            internet: false,
            management: true,
            captive: false,
            sites: false,
        })
    );
    let untrusted = reach.groups.iter().find(|g| g.id == "untrusted").unwrap();
    assert!(untrusted.devices.is_empty(), "it left Untrusted for as long as the recovery lasts");
    assert_eq!(
        mock.alarm().unwrap().wake_at,
        Some(Time("2030-01-07T12:09:30Z".parse().unwrap())),
        "and again once the ten minutes since boot are up"
    );
}

#[tokio::test]
pub(super) async fn ten_minutes_after_boot_the_device_is_back_in_its_own_group() {
    let (engine, mock, _tablet) = tablet_alone().await;
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    woken(&engine, &mock, "2030-01-07T12:09:30Z", secs(600)).await;

    assert_eq!(recovery_group(&mock), None);
    let reach = mock.reachability().unwrap();
    assert_eq!(reach.groups.iter().find(|g| g.id == "untrusted").unwrap().devices, vec![ALONE.to_string()]);
}

#[tokio::test]
pub(super) async fn a_second_device_heard_closes_the_recovery_until_the_box_boots_again() {
    let (engine, mock, _tablet) = tablet_alone().await;
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;
    assert!(recovery_group(&mock).is_some());

    engine.observed(heard(&[ALONE, "02:00:00:00:00:02"])).await.unwrap();

    assert_eq!(recovery_group(&mock), None);
    assert_eq!(mock.alarm().unwrap().wake_at, None);
}

#[tokio::test]
pub(super) async fn a_lease_upstream_closes_it_too() {
    let (engine, mock, _tablet) = tablet_alone().await;
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    engine.observed(upstream(1, 0, None, false)).await.unwrap();

    assert_eq!(recovery_group(&mock), None);
}

#[tokio::test]
pub(super) async fn a_device_whose_group_reaches_the_management_stays_where_it_is() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
    engine.observed(heard(&[ALONE])).await.unwrap();

    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    assert_eq!(recovery_group(&mock), None);
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap(), "the recovery is open to it all the same");
}

#[tokio::test]
pub(super) async fn before_activate_nobody_is_moved_since_the_setup_group_reaches_the_management_already() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease(ALONE, "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
    engine.observed(heard(&[ALONE])).await.unwrap();

    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    assert_eq!(recovery_group(&mock), None);
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap(), "but the recovery is open to it");
}

#[tokio::test]
pub(super) async fn the_recovery_is_open_only_to_the_device_heard_alone_and_only_by_the_hals_clock_now() {
    let (engine, mock, tablet) = tablet_alone().await;
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
    let laptop = engine.devices().unwrap()[1].id.clone();
    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap(), "not before a minute of listening");

    // No alarm needed: the HAL's clock is read afresh.
    mock.set_since_boot(secs(90));

    assert!(engine.recovery_open(Some(&tablet)).await.unwrap());
    assert!(!engine.recovery_open(Some(&laptop)).await.unwrap(), "a device the HAL never heard");
    assert!(!engine.recovery_open(None).await.unwrap(), "a request from no device the core can tell");
    mock.set_since_boot(secs(600));
    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap(), "ten minutes up");
}

#[tokio::test]
pub(super) async fn a_hal_that_never_said_what_it_heard_opens_no_recovery() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    mock.set_since_boot(secs(90));

    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap());
}

#[tokio::test]
pub(super) async fn a_hal_that_connects_again_must_listen_its_minute_again() {
    let (engine, mock, tablet) = tablet_alone().await;
    mock.set_since_boot(secs(90));
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap());

    engine.disconnected().await;
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.observed(heard(&[ALONE])).await.unwrap();

    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap());
    mock.set_since_boot(secs(150));
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap());
}

#[tokio::test]
pub(super) async fn signing_in_on_the_device_alone_moves_it_into_home_resumed_as_a_revision_and_keeps_everything_else()
{
    let (engine, mock, tablet) = tablet_alone().await;
    engine
        .update_device(&tablet, &DeviceSpecPatch { paused: Some(true), ..Default::default() }, root_on_the_web(), None)
        .await
        .unwrap();
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    engine.sign_in(&AccountId::root(), PASSWORD, Some(&tablet)).await.unwrap();

    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.group, device.spec.paused), (GroupId::home(), false));
    assert_eq!(
        summaries(&engine).last().map(String::as_str),
        Some("Moved device \"tablet\" to Home and resumed it, signing in on it alone with the router")
    );
    let revision = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(revision.status.made_by, Some(Author { account: AccountId::root(), via: Via::Web }));
    let reach = mock.reachability().unwrap();
    assert_eq!(recovery_group(&mock), None, "it reaches the management from Home now, with the internet");
    assert_eq!(reach.groups.iter().find(|g| g.id == "home").unwrap().devices, vec![ALONE.to_string()]);
    assert!(reach.paused.is_empty());
}

#[tokio::test]
pub(super) async fn signing_in_on_a_device_that_is_not_alone_moves_nothing() {
    let (engine, mock, tablet) = tablet_alone().await;
    engine.observed(heard(&[ALONE, "02:00:00:00:00:02"])).await.unwrap();
    mock.set_since_boot(secs(90));
    let revisions = summaries(&engine).len();

    engine.sign_in(&AccountId::root(), PASSWORD, Some(&tablet)).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
    assert_eq!(summaries(&engine).len(), revisions);
}

#[tokio::test]
pub(super) async fn a_wrong_password_on_the_device_alone_moves_nothing() {
    let (engine, mock, tablet) = tablet_alone().await;
    mock.set_since_boot(secs(90));

    let refused = engine.sign_in(&AccountId::root(), "not-the-password", Some(&tablet)).await;

    assert!(matches!(refused, Err(Error::Refused(_))));
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
}

#[tokio::test]
pub(super) async fn the_factory_reset_without_the_password_is_refused_unless_the_device_asking_is_alone() {
    let (engine, mock, tablet) = tablet_alone().await;

    let Err(Error::Refused(refusal)) = engine.factory_reset_alone(Some(&tablet)).await else {
        panic!("not before a minute of listening")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "not_alone"));
    assert!(matches!(engine.factory_reset_alone(None).await, Err(Error::Refused(_))));
    let asked = tokio::time::timeout(std::time::Duration::from_millis(50), engine.factory_reset_asked()).await;
    assert!(asked.is_err(), "nothing was asked");

    mock.set_since_boot(secs(90));
    engine.factory_reset_alone(Some(&tablet)).await.unwrap();

    let asked = tokio::time::timeout(std::time::Duration::from_secs(1), engine.factory_reset_asked()).await;
    assert!(asked.is_ok(), "the factory reset is under way");
}

// ---- a box with one port, whose LAN is its own radio ----

const PHONE: &str = "02:00:00:00:00:05";

/// The HAL reports it heard these addresses, each on the box's own Wi-Fi.
fn heard_on_wifi(addresses: &[&str]) -> Observation {
    Observation::heard(wrenway_hal::Heard {
        addresses: addresses.iter().map(|a| wrenway_hal::HeardAddress::on_wifi(a.to_string())).collect(),
        ..Default::default()
    })
}

/// `port` has no link, on a NIC that tells its speeds.
fn no_link(port: u32) -> Observation {
    Observation::port_speed(wrenway_hal::PortSpeed { port, advertised_mbps: vec![1000, 100, 10], ..Default::default() })
}

/// An appliance on a box with these `ports` and a radio that serves one network at a time, activated
/// with the modem in port 1, so that port is the WAN, and then started again 30 seconds ago at noon
/// with nothing in any port and the phone, a new device, alone on its Wi-Fi: the phone's id.
async fn started_with_nothing_in_its_ports(ports: &[u32]) -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    let mock = MockHal::new();
    engine.handshake_has_radio(super::wifi::one_network_radio());
    engine.connected(mock.clone(), ports.to_vec()).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    let activated = engine.activate(root_on_the_web()).await.unwrap();
    // The owner's phone reached the router over the household's Wi-Fi.
    engine.confirm(activated.id, activated.id, root_on_the_web()).await.unwrap();
    assert_eq!(mock.networks().unwrap().wan, Some(1));
    assert_eq!(mock.wifi(), household_wifi(&engine));
    engine.disconnected().await;
    let handed = mock.calls().len();
    engine.connected(mock.clone(), ports.to_vec()).await.unwrap();
    woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
    engine.observed(heard_on_wifi(&[])).await.unwrap();
    for port in ports {
        engine.observed(no_link(*port)).await.unwrap();
    }
    engine.observed(heard_on_wifi(&[PHONE])).await.unwrap();
    engine.observed(lease(PHONE, "phone")).await.unwrap();
    let phone = engine.devices().unwrap().into_iter().find(|d| d.spec.name == "phone").unwrap().id;
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;
    woken(&engine, &mock, "2030-01-07T12:09:30Z", secs(600 - 1)).await;
    let wifis: Vec<Call> =
        mock.calls().split_off(handed).into_iter().filter(|c| matches!(c, Call::ApplyWifi(..))).collect();
    assert!(!wifis.is_empty(), "its radio was handed the Wi-Fi as it started");
    assert!(
        wifis.iter().all(|c| matches!(c, Call::ApplyWifi(name, ..) if Some(name) == household_wifi(&engine).as_ref())),
        "{wifis:?}"
    );
    (engine, mock, phone)
}

fn household_wifi(engine: &Engine) -> Option<Option<String>> {
    Some(Some(engine.wifi().unwrap().unwrap().spec.name))
}

#[tokio::test]
async fn an_activated_box_started_with_no_link_serves_the_household_wifi_only_and_admits_nobody_on_it() {
    for ports in [&[1][..], BOX] {
        let (engine, mock, phone) = started_with_nothing_in_its_ports(ports).await;

        assert_eq!(mock.wifi(), household_wifi(&engine));
        assert_eq!(recovery_group(&mock), None, "alone on the Wi-Fi proves nothing");
        assert!(!engine.recovery_open(Some(&phone)).await.unwrap());
        for refused in [
            engine.factory_reset_alone(Some(&phone)).await,
            engine.restore_alone(Some(&phone), brought(engine.upload().unwrap().0), PASSWORD).await.map(|_| ()),
        ] {
            let Err(Error::Refused(refusal)) = refused else { panic!("{refused:?}") };
            assert_eq!(refusal.code(), "not_alone");
        }
        engine.sign_in(&AccountId::root(), PASSWORD, Some(&phone)).await.unwrap();
        assert_eq!(engine.device(&phone).unwrap().spec.group, GroupId::untrusted(), "an ordinary sign-in");
    }
}
