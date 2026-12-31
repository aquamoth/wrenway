//! The engine's tests: the wiring, as what the HAL hears on the box's ports changes it.

use wrenway_hal::{Heard, HeardAddress, PortSpeed};

use super::*;
use crate::resources::{ItemPort, Separation};

pub(super) fn heard(on: &[(&str, u32)]) -> Observation {
    let addresses = on.iter().map(|(a, port)| HeardAddress::on_port(a.to_string(), *port)).collect();
    Observation::heard(Heard { addresses, ..Heard::default() })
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

#[tokio::test]
pub(super) async fn a_hal_that_starts_again_keeps_the_trunk_until_it_hears_the_switch_elsewhere() {
    use super::infrastructure::{infrastructure_patch, with_a_switch};
    let (engine, mock, switch) = with_a_switch().await;
    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)])).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    assert_eq!(mock.networks().unwrap().trunks, [3]);

    // The HAL starts again: it has heard nobody yet, then says it listens, with nobody in it.
    engine.disconnected().await;
    mock.clear_calls();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    let handed: Vec<Vec<u32>> = mock
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::ApplyNetworks(n) => Some(n.trunks),
            _ => None,
        })
        .collect();
    assert_eq!(handed, [vec![3]], "the first networks area after the restart keeps the trunk");
    engine.observed(heard(&[])).await.unwrap();
    assert_eq!(mock.networks().unwrap().trunks, [3], "nobody heard yet moves nobody");

    // Heard again, on another port: it moved meanwhile.
    engine.observed(heard(&[("02:00:00:00:00:15", 2)])).await.unwrap();
    assert_eq!(mock.networks().unwrap().trunks, [2]);
}

#[tokio::test]
pub(super) async fn the_boxs_own_address_is_known_across_a_hals_restart_and_from_the_hal_as_the_core_starts() {
    let (engine, mock) = connected_engine().await;
    let knows = |engine: &Engine| engine.ports().as_ref().and_then(|p| p.box_address.clone());
    let told = |address: &str| Observation::heard(Heard { box_address: Some(address.into()), ..Heard::default() });
    engine.observed(told("02:00:00:00:00:FE")).await.unwrap();
    assert_eq!(knows(&engine).as_deref(), Some("02:00:00:00:00:fe"));

    // The HAL starts again, and hasn't listed its links yet.
    engine.disconnected().await;
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.observed(heard(&[])).await.unwrap();
    assert_eq!(knows(&engine).as_deref(), Some("02:00:00:00:00:fe"), "the HAL before it told it");

    // The core connects to a HAL that told it already.
    mock.report(told("02:00:00:00:00:fd"));
    engine.disconnected().await;
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    assert_eq!(knows(&engine).as_deref(), Some("02:00:00:00:00:fd"), "asked as the core connects");
}

/// The trunks of every networks area handed to `mock`, oldest first.
fn trunks_handed(mock: &MockHal) -> Vec<Vec<u32>> {
    mock.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::ApplyNetworks(n) => Some(n.trunks),
            _ => None,
        })
        .collect()
}

/// The INFO line of `log` that says `what`.
fn info<'a>(log: &'a str, what: &str) -> &'a str {
    let line = log.lines().find(|l| l.contains(what)).unwrap_or_else(|| panic!("{what:?} isn't logged:\n{log}"));
    assert!(line.trim_start().starts_with("INFO"), "{line}");
    line
}

#[tokio::test]
pub(super) async fn a_core_that_starts_again_hands_the_trunk_in_its_first_networks_area_where_the_hal_heard_the_switch()
{
    use super::infrastructure::{infrastructure_patch, with_a_switch_in};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let (engine, mock, switch) = with_a_switch_in(SqliteStore::open(&path).unwrap()).await;
        engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
        engine.observed(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)])).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root()).await.unwrap();
        assert_eq!(mock.networks().unwrap().trunks, [3]);
    }

    // The core starts again, with nothing in memory; the HAL runs on, and heard the switch on port 3.
    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    mock.report(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)]));
    let (connected, log) = logged(engine.connected(mock.clone(), BOX.to_vec())).await;
    connected.unwrap();

    assert_eq!(trunks_handed(&mock), [vec![3]], "the very first networks area carries the trunk");
    info(&log, "the HAL heard 2 hardware addresses before this core started");
    let calls = mock.calls();
    let asked = calls.iter().position(|c| *c == Call::HeardNow).expect("the HAL is asked whom it heard");
    let handed = calls.iter().position(|c| matches!(c, Call::ApplyNetworks(_))).unwrap();
    assert!(asked < handed, "{calls:?}");

    // The HAL's own report, on its stream, changes nothing.
    engine.observed(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)])).await.unwrap();
    assert_eq!(mock.networks().unwrap().trunks, [3]);
}

#[tokio::test]
pub(super) async fn at_a_first_boot_the_hal_has_heard_nobody_and_the_first_networks_area_has_no_trunk() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    let mock = MockHal::new();
    mock.report(heard(&[]));

    let (connected, log) = logged(engine.connected(mock.clone(), BOX.to_vec())).await;
    connected.unwrap();

    assert_eq!(trunks_handed(&mock), [Vec::<u32>::new()]);
    info(&log, "the HAL heard 0 hardware addresses before this core started");
    assert!(engine.devices().unwrap().is_empty());
    assert!(engine.links().unwrap().is_empty());
}

/// Reads the hall switch, `02:00:00:00:00:15` at `192.0.2.21`, and counts each reading of its wiring:
/// each ends with `public`, which it never answers, after the router's own community for one trusted.
struct HallSwitch(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl crate::snmp::Reader for HallSwitch {
    async fn read(&self, address: std::net::Ipv4Addr, _community: &str) -> Option<crate::snmp::Reading> {
        let (at, reading) = super::heard::answering(21, 2, false, "hall-switch");
        (address == at).then_some(reading)
    }

    async fn read_wiring(&self, _address: std::net::Ipv4Addr, community: &str) -> Option<crate::readings::ItemReading> {
        if community == wrenway_snmp::PUBLIC {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        None
    }
}

#[tokio::test(start_paused = true)]
pub(super) async fn someone_turning_up_or_asking_for_an_address_behind_a_switch_has_it_read_once_the_burst_settled() {
    use crate::engine::readings::SETTLE;
    use std::sync::atomic::Ordering;
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let engine = Engine::with_snmp(
        SqliteStore::open_in_memory().unwrap(),
        SnmpReader { reader: Arc::new(HallSwitch(reads.clone())) },
    );
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    super::heard::hear(&engine, 21).await;
    tokio::spawn(engine.clone().keep_reading(std::time::Duration::from_secs(3600)));
    const HALL: &str = "02:00:00:00:00:15";
    const TV: &str = "02:00:00:00:00:31";
    const DESKTOP: &str = "02:00:00:00:00:32";
    engine.observed(heard(&[(HALL, 4)])).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;
    let before = reads.load(Ordering::Relaxed);

    // The TV turns up behind the switch and asks for an address, twice: one reading, a second on.
    engine.observed(lease(TV, "tv")).await.unwrap();
    engine.observed(heard(&[(HALL, 4), (TV, 4)])).await.unwrap();
    engine.observed(lease(TV, "tv")).await.unwrap();
    tokio::time::sleep(SETTLE / 2).await;
    assert_eq!(reads.load(Ordering::Relaxed), before, "not before the burst settled");
    tokio::time::sleep(SETTLE * 3).await;
    assert_eq!(reads.load(Ordering::Relaxed), before + 1, "one reading for the burst");

    // Moved to another of its ports, it asks again: another reading.
    engine.observed(granted(TV, true)).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;
    assert_eq!(reads.load(Ordering::Relaxed), before + 2);

    // The desktop alone on the box's port 2 needs none.
    engine.observed(lease(DESKTOP, "desktop")).await.unwrap();
    engine.observed(heard(&[(HALL, 4), (TV, 4), (DESKTOP, 2)])).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;
    assert_eq!(reads.load(Ordering::Relaxed), before + 2);

    // A reading asked for at once meanwhile, as a trust or a check asks, isn't held back.
    engine.observed(lease(TV, "tv")).await.unwrap();
    engine.read_soon();
    tokio::time::sleep(SETTLE / 4).await;
    assert_eq!(reads.load(Ordering::Relaxed), before + 3, "at once");
    tokio::time::sleep(SETTLE * 3).await;
    assert_eq!(reads.load(Ordering::Relaxed), before + 3, "and that was the burst's");
}

/// The lease of `192.0.2.10` the DHCP server granted `mac` just now: as the device asked again for
/// it, or renewed it.
fn granted(mac: &str, asked_again: bool) -> Observation {
    let mut observation = lease(mac, "tv");
    let lease = observation.lease.as_mut().unwrap();
    lease.granted = Some(wrenway_hal::Time("2030-01-07T12:00:00Z".parse().unwrap()));
    lease.asked_again = asked_again;
    observation
}

/// An engine that reads the hall switch, heard on the box's port 4, with the TV behind it, leased
/// and read once already: the engine, and the readings of the switch so far.
async fn tv_behind_the_hall_switch() -> (Arc<Engine>, Arc<std::sync::atomic::AtomicUsize>) {
    use crate::engine::readings::SETTLE;
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let engine = Engine::with_snmp(
        SqliteStore::open_in_memory().unwrap(),
        SnmpReader { reader: Arc::new(HallSwitch(reads.clone())) },
    );
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    super::heard::hear(&engine, 21).await;
    tokio::spawn(engine.clone().keep_reading(std::time::Duration::from_secs(3600)));
    engine.observed(heard(&[("02:00:00:00:00:15", 4)])).await.unwrap();
    engine.observed(granted("02:00:00:00:00:31", true)).await.unwrap();
    engine.observed(heard(&[("02:00:00:00:00:15", 4), ("02:00:00:00:00:31", 4)])).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;
    (engine, reads)
}

#[tokio::test(start_paused = true)]
pub(super) async fn a_device_behind_a_switch_that_asks_again_for_the_address_it_had_has_the_switch_read() {
    use crate::engine::readings::SETTLE;
    use std::sync::atomic::Ordering;
    let (engine, reads) = tv_behind_the_hall_switch().await;
    let before = reads.load(Ordering::Relaxed);

    // Plugged into another port of the switch, the TV asks again, and gets the address it had.
    engine.observed(granted("02:00:00:00:00:31", true)).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;

    assert_eq!(reads.load(Ordering::Relaxed), before + 1, "the switch is read again");
}

#[tokio::test(start_paused = true)]
pub(super) async fn a_device_behind_a_switch_that_renews_its_lease_has_nothing_read() {
    use crate::engine::readings::SETTLE;
    use std::sync::atomic::Ordering;
    let (engine, reads) = tv_behind_the_hall_switch().await;
    let before = reads.load(Ordering::Relaxed);

    // The TV renews its lease, as it does every minute or two.
    engine.observed(granted("02:00:00:00:00:31", false)).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;

    assert_eq!(reads.load(Ordering::Relaxed), before, "no reading for a renewal");
}

#[tokio::test(start_paused = true)]
pub(super) async fn a_switch_that_renews_the_address_it_holds_has_nothing_read_or_located_again() {
    use crate::engine::readings::SETTLE;
    use std::sync::atomic::Ordering;
    let (engine, reads) = tv_behind_the_hall_switch().await;
    let before = reads.load(Ordering::Relaxed);
    engine.located().stale.clear();

    // The hall switch renews its lease on the box's port 4, as it does every minute or two (#221):
    // nothing of where it is, or what is behind it, changed.
    engine.observed(the_hall_switch_granted(false)).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;

    assert_eq!(reads.load(Ordering::Relaxed), before, "no reading for a switch's renewal");
    assert!(engine.located().stale.is_empty(), "nothing to locate again: {:?}", engine.located().stale);

    // Its lease told again, as the HAL tells every lease held on the Infrastructure VLAN when another
    // switch renews there: nothing changed either.
    let mut told_again = the_hall_switch_granted(false);
    told_again.lease.as_mut().unwrap().granted = None;
    engine.observed(told_again).await.unwrap();
    tokio::time::sleep(SETTLE * 3).await;

    assert_eq!(reads.load(Ordering::Relaxed), before, "no reading for a lease told again");
    assert!(engine.located().stale.is_empty(), "nothing to locate again: {:?}", engine.located().stale);
}

#[tokio::test]
pub(super) async fn a_switch_online_and_heard_nowhere_is_logged_as_linked_to_nothing_but_not_when_the_hal_goes_away() {
    use super::infrastructure::with_a_switch;
    let (engine, _mock, _switch) = with_a_switch().await;

    let (handled, log) = logged(engine.observed(presence("02:00:00:00:00:15", true))).await;
    handled.unwrap();
    assert!(log.contains("\"hall-switch\" (item 1, 02:00:00:00:00:15 at 192.0.2.21) is linked to nothing"), "{log}");

    engine.observed(heard(&[("02:00:00:00:00:15", 3)])).await.unwrap();
    let ((), log) = logged(engine.disconnected()).await;
    assert!(!log.contains("linked to nothing"), "the HAL going away is no fault of the wiring (#204):\n{log}");
}

/// Reads the hall switch, `02:00:00:00:00:15` at `192.0.2.21`, and counts each reading of its wiring:
/// it answers once `up` is set, as a switch does once its SNMP agent has started.
struct RestartingSwitch {
    reads: Arc<std::sync::atomic::AtomicUsize>,
    up: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl crate::snmp::Reader for RestartingSwitch {
    async fn read(&self, address: std::net::Ipv4Addr, _community: &str) -> Option<crate::snmp::Reading> {
        let (at, reading) = super::heard::answering(21, 2, false, "hall-switch");
        (address == at).then_some(reading)
    }

    async fn read_wiring(&self, _address: std::net::Ipv4Addr, community: &str) -> Option<crate::readings::ItemReading> {
        // The router's own community, tried first for one trusted, never answers here.
        if community != wrenway_snmp::PUBLIC {
            return None;
        }
        self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.up.load(std::sync::atomic::Ordering::Relaxed).then(crate::readings::ItemReading::default)
    }
}

/// An engine that found the hall switch, which answers, and read it: the engine and the switch.
async fn the_hall_switch_read() -> (Arc<Engine>, RestartingSwitch) {
    use crate::engine::readings::SETTLE;
    let switch = RestartingSwitch { reads: Arc::default(), up: Arc::new(std::sync::atomic::AtomicBool::new(true)) };
    let reader = RestartingSwitch { reads: switch.reads.clone(), up: switch.up.clone() };
    let engine = Engine::with_snmp(SqliteStore::open_in_memory().unwrap(), SnmpReader { reader: Arc::new(reader) });
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    super::heard::hear(&engine, 21).await;
    tokio::spawn(engine.clone().keep_reading(std::time::Duration::from_secs(3600)));
    tokio::time::sleep(SETTLE * 3).await;
    (engine, switch)
}

/// The lease of `192.0.2.21` the hall switch was granted just now: as it asked again for it, or
/// renewed it.
fn the_hall_switch_granted(asked_again: bool) -> Observation {
    Observation::lease(Lease {
        hardware_address: "02:00:00:00:00:15".into(),
        ip_address: "192.0.2.21".into(),
        hostname: None,
        granted: Some(wrenway_hal::Time("2030-01-07T12:00:00Z".parse().unwrap())),
        asked_again,
        client: None,
    })
}

#[tokio::test(start_paused = true)]
pub(super) async fn a_switch_that_asks_again_for_its_address_is_read_at_once_and_again_until_it_answers() {
    use std::{sync::atomic::Ordering, time::Duration};
    let (engine, switch) = the_hall_switch_read().await;
    let reads = || switch.reads.load(Ordering::Relaxed);
    let before = reads();

    // It restarts: it asks again for its address before its SNMP agent answers.
    switch.up.store(false, Ordering::Relaxed);
    engine.observed(the_hall_switch_granted(true)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(reads(), before + 1, "at once");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(reads(), before + 2, "2 seconds on");
    // Asked again meanwhile: the reads under way go on, none more.
    engine.observed(the_hall_switch_granted(true)).await.unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(reads(), before + 3, "4 seconds on");
    switch.up.store(true, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(reads(), before + 4, "8 seconds on, when it answers");
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert_eq!(reads(), before + 4, "and no more");

    // A renewal of the address it holds says nothing of a restart.
    engine.observed(the_hall_switch_granted(false)).await.unwrap();
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(reads(), before + 4, "no reading for a renewal");
}

#[tokio::test(start_paused = true)]
pub(super) async fn a_switch_that_comes_back_online_or_is_heard_anew_by_its_lldp_is_read_at_once() {
    use std::{sync::atomic::Ordering, time::Duration};
    let (engine, switch) = the_hall_switch_read().await;
    let reads = || switch.reads.load(Ordering::Relaxed);
    let before = reads();

    engine.observed(Observation::presence(wrenway_hal::Presence::offline("02:00:00:00:00:15"))).await.unwrap();
    engine.observed(super::heard::online_at("02:00:00:00:00:15", "192.0.2.21")).await.unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(reads(), before + 1, "back online");

    let neighbour = wrenway_hal::LldpNeighbour {
        port: 4,
        hardware_address: "02:00:00:00:00:15".into(),
        chassis_id: "02:00:00:00:00:15".into(),
        port_id: "10".into(),
        system_name: None,
        system_description: None,
        management_address: None,
        capabilities: None,
        med_endpoint: false,
    };
    let heard = |neighbours| Observation::lldp(wrenway_hal::LldpNeighbours { neighbours });
    engine.observed(heard(vec![neighbour.clone()])).await.unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert_eq!(reads(), before + 2, "heard anew by its LLDP");
    engine.observed(heard(vec![neighbour])).await.unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(reads(), before + 2, "its LLDP heard again is no news");
}
