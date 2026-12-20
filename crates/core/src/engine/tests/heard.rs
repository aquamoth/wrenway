//! The engine's tests: what is heard shows up by itself, and is asked over SNMP what it is.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Readings from a table, by address: what answers at each, with the community it answers (see
/// [`Answers`]).
pub(super) struct Table(std::collections::BTreeMap<std::net::Ipv4Addr, crate::snmp::Reading>, Arc<Answers>);

/// How the table's addresses answer: `public`, read-write, as switches come, until one is set up by
/// hand ([`set_up_by_hand`]). It counts each read.
#[derive(Default)]
pub(super) struct Answers {
    pub(super) reads: AtomicUsize,
    /// Each address read, with the community it was read with, in order.
    pub(super) asked: std::sync::Mutex<Vec<(std::net::Ipv4Addr, String)>>,
    /// The community each address set up by hand answers, and whether it may write.
    set_up: std::sync::Mutex<std::collections::BTreeMap<std::net::Ipv4Addr, (String, bool)>>,
}

impl Answers {
    /// Whether `community` is answered at `address`, and whether it may write there.
    fn answered(&self, address: std::net::Ipv4Addr, community: &str) -> Option<bool> {
        match self.set_up.lock().unwrap().get(&address) {
            Some((own, writes)) => (own == community).then_some(*writes),
            None => (community == wrenway_snmp::PUBLIC).then_some(true),
        }
    }

    /// From now on `192.0.2.N` answers `community` alone, writing with it as `writes` says.
    pub(super) fn set_up(&self, n: u8, community: &str, writes: bool) {
        self.set_up.lock().unwrap().insert(std::net::Ipv4Addr::new(192, 0, 2, n), (community.into(), writes));
    }
}

/// `192.0.2.N` is set up by hand as its steps say: it answers the router's SNMP community alone,
/// read-only.
pub(super) fn set_up_by_hand(engine: &Engine, answers: &Answers, n: u8) {
    let community = engine.store().state().unwrap().snmp_community.expect("the router picked its community");
    answers.set_up(n, &community, false);
}

/// `02:00:00:00:00:N` has its management moved onto the Infrastructure network's VLAN, as its last
/// step says (#199): the box hears it answer there, at `192.0.2.N`.
pub(super) async fn on_the_infrastructure_vlan(engine: &Engine, n: u8) {
    let vlan = engine.store().state().unwrap().infrastructure_network.expect("the router picked it").vlan;
    let at = Presence::online(format!("02:00:00:00:00:{n:02x}"), Some(format!("192.0.2.{n}")));
    engine.observed(Observation::presence(at.on_vlan(Some(vlan)))).await.unwrap();
}

#[async_trait::async_trait]
impl crate::snmp::Reader for Table {
    async fn read(&self, address: std::net::Ipv4Addr, community: &str) -> Option<crate::snmp::Reading> {
        // Each read takes a moment, as over the network.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        self.1.reads.fetch_add(1, Ordering::Relaxed);
        self.1.asked.lock().unwrap().push((address, community.into()));
        self.1.answered(address, community)?;
        self.0.get(&address).cloned()
    }

    async fn writes(&self, address: std::net::Ipv4Addr, community: &str) -> Option<bool> {
        self.0.get(&address)?;
        self.1.answered(address, community)
    }
}

/// What answers at `192.0.2.N`: it bridges (`services` 2) or not, with a Wi-Fi radio or
/// not, named `name`, with the hardware address `02:00:00:00:00:N`.
pub(super) fn answering(n: u8, services: i64, wifi: bool, name: &str) -> (std::net::Ipv4Addr, crate::snmp::Reading) {
    use crate::snmp::{Interface, Reading};
    let mut interfaces = vec![Interface { kind: Some(6), hardware_address: vec![2, 0, 0, 0, 0, n] }];
    if wifi {
        interfaces.push(Interface { kind: Some(71), hardware_address: vec![2, 0, 0, 0, 1, n] });
    }
    let reading = Reading {
        name: Some(name.into()),
        description: Some(format!("Example {name}")),
        services: Some(services),
        interfaces,
    };
    (std::net::Ipv4Addr::new(192, 0, 2, n), reading)
}

/// An engine connected to the mock HAL, which reads over SNMP from `answers`, and how they answer
/// (with how many reads it made).
pub(super) async fn hearing(
    answers: Vec<(std::net::Ipv4Addr, crate::snmp::Reading)>,
) -> (Arc<Engine>, Arc<MockHal>, Arc<Answers>) {
    hearing_in(SqliteStore::open_in_memory().unwrap(), answers).await
}

/// As [`hearing`], on `store`.
pub(super) async fn hearing_in(
    store: SqliteStore,
    answers: Vec<(std::net::Ipv4Addr, crate::snmp::Reading)>,
) -> (Arc<Engine>, Arc<MockHal>, Arc<Answers>) {
    let reads = Arc::new(Answers::default());
    let snmp = SnmpReader { reader: Arc::new(Table(answers.into_iter().collect(), reads.clone())) };
    let engine = Engine::with_snmp(store, snmp);
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    (engine, mock, reads)
}

/// `mac` is online, heard at `ip_address`.
pub(super) fn online_at(mac: &str, ip_address: &str) -> Observation {
    Observation::presence(Presence::online(mac, Some(ip_address.into())))
}

/// `02:00:00:00:00:N` is heard online at `192.0.2.N`, and asked what it is.
pub(super) async fn hear(engine: &Engine, n: u8) {
    engine.observed(online_at(&format!("02:00:00:00:00:{n:02x}"), &format!("192.0.2.{n}"))).await.unwrap();
    engine.asked_all().await;
}

pub(super) fn root() -> Option<Author> {
    Some(Author { account: AccountId::root(), via: Via::Web })
}

#[tokio::test]
pub(super) async fn a_hardware_address_heard_online_is_a_device_in_home_at_its_address_and_in_the_setup_group() {
    let (engine, mock) = connected_engine().await;
    let heard_at: jiff::Timestamp = "2031-06-07T08:09:10Z".parse().unwrap();
    mock.set_time(heard_at);
    let mut live = engine.subscribe();

    engine.observed(online_at("02:00:00:00:00:1D", "192.0.2.29")).await.unwrap();

    let devices = engine.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(
        devices[0].spec,
        DeviceSpec { name: "Device 00:1d".into(), group: GroupId::home(), paused: false, icon: None }
    );
    assert_eq!(devices[0].status.ip_address.as_deref(), Some("192.0.2.29"));
    assert_eq!(devices[0].status.hardware_addresses, vec!["02:00:00:00:00:1d".to_string()]);
    assert_eq!(devices[0].status.first_seen, heard_at);
    assert!(devices[0].status.online);
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:1d"])));
    let heard: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Device(devices[0].clone())), "clients hear it: {heard:?}");
}

#[tokio::test]
pub(super) async fn one_heard_without_an_address_is_a_device_too_and_one_that_left_or_is_known_is_no_new_one() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    engine.observed(Observation::presence(Presence::online("02:00:00:00:00:02", None))).await.unwrap();
    engine.observed(Observation::presence(Presence::offline("02:00:00:00:00:03"))).await.unwrap();
    engine.observed(online_at("02:00:00:00:00:01", "192.0.2.10")).await.unwrap();

    let devices = engine.devices().unwrap();
    let known: Vec<_> = devices.iter().map(|d| (d.spec.name.as_str(), d.status.ip_address.as_deref())).collect();
    assert_eq!(known, [("tablet", Some("192.0.2.10")), ("Device 00:02", None)]);
}

#[tokio::test]
pub(super) async fn a_switch_and_an_access_point_heard_online_are_infrastructure_trusted_by_cable_and_no_device() {
    let (engine, mock, _) =
        hearing(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
    let heard_at: jiff::Timestamp = "2031-06-07T08:09:10Z".parse().unwrap();
    mock.set_time(heard_at);

    hear(&engine, 21).await;
    hear(&engine, 22).await;

    let found = found_items(&engine);
    let kinds: Vec<_> = found.iter().map(|i| (i.spec.name.as_str(), i.spec.kind)).collect();
    assert_eq!(
        kinds,
        [("hall-switch", state::InfrastructureKind::Switch), ("attic-ap", state::InfrastructureKind::AccessPoint)]
    );
    assert!(found.iter().all(|i| i.spec.black_hole == Some(false) && i.spec.trusted == Some(true)), "by cable (#203)");
    assert!(found.iter().all(|i| i.status.first_seen == Some(heard_at) && i.status.online));
    assert_eq!(found[0].status.ip_address.as_deref(), Some("192.0.2.21"));
    assert_eq!(engine.devices().unwrap(), vec![], "a switch or an access point is no device");
    let in_infrastructure = super::infrastructure::in_infrastructure_before_activate;
    assert_eq!(mock.reachability(), Some(in_infrastructure(&["02:00:00:00:00:15", "02:00:00:00:00:16"])));
}

#[tokio::test]
pub(super) async fn a_device_that_answers_over_snmp_stays_a_device_named_as_it_names_itself() {
    // A printer: layers 4 and 7, no bridge.
    let (engine, _mock, _) = hearing(vec![answering(29, 72, false, "printer")]).await;

    hear(&engine, 29).await;

    let devices = engine.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].spec.name, "printer");
    assert_eq!(devices[0].status.ip_address.as_deref(), Some("192.0.2.29"));
    assert_eq!(found_items(&engine), vec![]);
}

#[tokio::test]
pub(super) async fn a_device_that_asked_for_an_address_keeps_its_hostname_when_it_answers_over_snmp() {
    let (engine, _mock, _) = hearing(vec![answering(29, 72, false, "printer")]).await;
    engine.observed(lease("02:00:00:00:00:1d", "office-printer")).await.unwrap();

    hear(&engine, 29).await;

    let names: Vec<_> = engine.devices().unwrap().into_iter().map(|d| d.spec.name).collect();
    assert_eq!(names, ["office-printer"]);
}

#[tokio::test]
pub(super) async fn one_is_asked_once_per_address_and_again_only_when_heard_at_a_new_one() {
    let (engine, _mock, reads) = hearing(vec![]).await;

    hear(&engine, 29).await;
    engine.observed(presence("02:00:00:00:00:1d", false)).await.unwrap();
    hear(&engine, 29).await;
    assert_eq!(reads.reads.load(Ordering::Relaxed), 1, "one that doesn't answer isn't asked again at the same address");

    engine.observed(online_at("02:00:00:00:00:1d", "192.0.2.30")).await.unwrap();
    engine.asked_all().await;
    assert_eq!(reads.reads.load(Ordering::Relaxed), 2, "asked again at its new address");
}

#[tokio::test]
pub(super) async fn a_switch_heard_at_a_new_address_answers_there_and_is_found_there() {
    let (_, switch) = answering(21, 2, false, "hall-switch");
    let moved = std::net::Ipv4Addr::new(192, 0, 2, 121);
    let (engine, _mock, _) = hearing(vec![answering(21, 2, false, "hall-switch"), (moved, switch)]).await;
    hear(&engine, 21).await;

    engine.observed(online_at("02:00:00:00:00:15", "192.0.2.121")).await.unwrap();
    engine.asked_all().await;

    let found = found_items(&engine);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].status.ip_address.as_deref(), Some("192.0.2.121"));
}

#[tokio::test]
pub(super) async fn clients_hear_the_new_device_and_then_the_switch_it_answered_as_in_its_place() {
    let (engine, _mock, _) = hearing(vec![answering(21, 2, false, "hall-switch")]).await;
    let mut live = engine.subscribe();

    hear(&engine, 21).await;

    let heard: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let device = heard.iter().position(|c| matches!(c, Changed::Device(d) if d.spec.name == "Device 00:15"));
    let gone = heard.iter().position(|c| *c == Changed::Devices(vec![]));
    let item = heard.iter().position(|c| matches!(c, Changed::Infrastructure(i) if i.spec.name == "hall-switch"));
    assert!(device.is_some() && gone > device && item > device, "in that order: {heard:?}");
}

#[tokio::test]
pub(super) async fn an_engine_that_reads_nothing_over_snmp_asks_nothing() {
    let (engine, _mock) = connected_engine().await;

    engine.observed(online_at("02:00:00:00:00:15", "192.0.2.21")).await.unwrap();
    engine.asked_all().await;

    assert_eq!(engine.devices().unwrap().len(), 1);
    assert_eq!(found_items(&engine), vec![]);
}

#[tokio::test]
pub(super) async fn a_switch_whose_interface_table_leaves_out_the_address_it_answers_from_is_known_by_that_one() {
    // As a switch did on the box (#189): it takes a lease and answers from its management address,
    // and its interface table lists only its ports' addresses, the first one higher.
    let (at, mut reading) = answering(21, 2, false, "hall-switch");
    reading.interfaces[0].hardware_address = vec![2, 0, 0, 0, 0, 0x16];
    let (engine, _mock, answers) = hearing(vec![(at, reading)]).await;
    engine.observed(lease("02:00:00:00:00:15", "hall-switch")).await.unwrap();

    hear(&engine, 21).await;
    set_up_by_hand(&engine, &answers, 21);

    let found = found_items(&engine);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].status.hardware_address.as_deref(), Some("02:00:00:00:00:15"), "the address heard answering");
    assert_eq!(engine.devices().unwrap(), vec![], "it isn't a device besides");

    let trust = infrastructure_patch(None, None, Some(true));
    engine.update_infrastructure(&found[0].id, &trust, None).await.unwrap();
    on_the_infrastructure_vlan(&engine, 21).await;
    let checked = engine.check(&found[0].id).await.unwrap();
    assert_eq!(checked.status.check, Some(crate::resources::Check::Passed), "nothing else holds its address");
}

#[tokio::test]
async fn gs1900_profile_places_the_management_address_and_shows_only_physical_ports() {
    const MANAGEMENT: &str = "02:00:00:00:00:15";
    let mut ports = std::array::from_fn(|_| wrenway_snmp::Port::default());
    ports[9].speed_mbps = Some(1000);
    let agent = wrenway_fakes::gs1900::configured_agent([2, 0, 0, 0, 0, 21], &ports);
    let socket = tokio::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let reader = SnmpReader::snmp(socket.local_addr().unwrap().port());
    tokio::spawn(agent.serve(socket));

    let engine = Engine::with_snmp(SqliteStore::open_in_memory().unwrap(), reader);
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.observed(super::wiring::heard(&[(MANAGEMENT, 3)])).await.unwrap();
    engine.observed(online_at(MANAGEMENT, "127.0.0.1")).await.unwrap();
    engine.asked_all().await;
    engine.read_infrastructure().await.unwrap();

    let found = found_items(&engine);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].status.hardware_address.as_deref(), Some(MANAGEMENT));
    assert!(engine.devices().unwrap().is_empty());
    let links = engine.links().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].id, "appliance:3");
    let ports: Vec<_> = found[0].status.ports.iter().map(|p| p.port).collect();
    assert_eq!(ports, (1..=10).collect::<Vec<_>>());
}
