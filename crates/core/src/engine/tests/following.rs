//! The engine's tests: an adopted switch follows the plan (#259). The router sets each adopted
//! switch whose driver can to the plan whenever it changes, nearest the router first, puts back a
//! port set by hand, follows a revert back, leaves one that doesn't answer until it does, and turns
//! one that fails into an anomaly; and an adopted unit unplugged keeps its port across a restart.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    sync::Mutex,
};

use crate::{
    adoption::{
        AdoptionPlan, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverManifest, DriverRead, Failure,
        ModelPattern, ModelSpec, PortsApplied, PortsPlan, PortsSupport, Reach, ReadAuth, Registry, Session,
        StepOutcome,
    },
    readings::{ItemReading, Learned, PortVlans, ReadPort},
    resources::{AdoptionState, PortRole},
};

use super::*;

const HALL: &str = "02:00:00:00:00:15";
const DESK: &str = "02:00:00:00:00:16";
const LAPTOP: &str = "02:00:00:00:00:31";
const THE_BOX: &str = "02:00:00:00:ff:fe";
const HALL_AT: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 21);
const DESK_AT: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 22);

/// Two switches as a driver that sets their ports reaches them: what each tells, whether it
/// answers, why it fails, and each call to set one, in order.
#[derive(Default)]
struct Bench {
    readings: Mutex<BTreeMap<Ipv4Addr, ItemReading>>,
    silent: Mutex<BTreeSet<Ipv4Addr>>,
    fails: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
}

impl Bench {
    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    /// Sets port `port` of the switch at `at` by hand to `vlans`.
    fn by_hand(&self, at: Ipv4Addr, port: u32, vlans: PortVlans) {
        self.readings.lock().unwrap().get_mut(&at).unwrap().vlans.get_or_insert_default().insert(port, vlans);
    }

    fn port(&self, at: Ipv4Addr, port: u32) -> PortVlans {
        self.readings.lock().unwrap()[&at].vlans.as_ref().and_then(|v| v.get(&port).cloned()).unwrap_or_default()
    }
}

/// The VLANs a port with `role` carries on a switch set to `plan`.
fn as_set(role: wrenway_adoption::PortRole, plan: &PortsPlan) -> PortVlans {
    use wrenway_adoption::PortRole as Role;
    match role {
        Role::Trunk => {
            PortVlans { pvid: Some(1), untagged: [1].into(), tagged: plan.vlans.iter().map(|(v, _)| *v).collect() }
        }
        Role::Mab | Role::Untagged => PortVlans { pvid: Some(1), untagged: [1].into(), tagged: BTreeSet::new() },
        Role::Disabled => PortVlans::default(),
    }
}

/// A switch of the router's factory settings, each port on the LAN alone.
fn lan_alone() -> PortVlans {
    PortVlans { pvid: Some(1), untagged: [1].into(), tagged: BTreeSet::new() }
}

struct Follows(Arc<Bench>);

#[async_trait::async_trait]
impl Driver for Follows {
    fn manifest(&self) -> DriverManifest {
        let mut spec = ModelSpec::untested_sibling(ModelPattern::prefix("Example"), DeviceKind::Switch);
        spec.ports = PortsSupport::Follows;
        DriverManifest::new("example-switch", vec![spec])
    }

    async fn read(&self, reach: &Reach, _creds: &Credentials) -> DriverRead {
        match self.0.readings.lock().unwrap().get(&reach.at) {
            Some(reading) => DriverRead { reading: Some(reading.clone()), survey: None, auth: ReadAuth::Own },
            None => DriverRead::no_answer("nothing there"),
        }
    }

    async fn check(&self, _reach: &Reach, _creds: &Credentials) -> Result<(), DriverCheckFailure> {
        Ok(())
    }

    async fn session(&self, _reach: &Reach) -> Box<dyn Session> {
        Box::new(NoSession)
    }

    async fn configure_ports(
        &self,
        reach: &Reach,
        creds: &Credentials,
        plan: &PortsPlan,
    ) -> Result<Option<PortsApplied>, Failure> {
        plan.keeps_its_way()?;
        assert!(creds.admin_password.is_some(), "signed in with the password it was given");
        let roles: Vec<String> = plan.port_roles.iter().map(|(p, r)| format!("{p} {r:?}")).collect();
        self.0.calls.lock().unwrap().push(format!("{} {}", reach.at, roles.join(", ")));
        if self.0.silent.lock().unwrap().contains(&reach.at) {
            return Ok(None);
        }
        if let Some(why) = self.0.fails.lock().unwrap().clone() {
            return Err(Failure::new(why));
        }
        let mut readings = self.0.readings.lock().unwrap();
        let vlans = readings.get_mut(&reach.at).unwrap().vlans.get_or_insert_default();
        let mut changed = false;
        for (port, role) in &plan.port_roles {
            let wanted = as_set(*role, plan);
            changed |= vlans.get(port) != Some(&wanted);
            vlans.insert(*port, wanted);
        }
        Ok(Some(PortsApplied { changed }))
    }
}

struct NoSession;

#[async_trait::async_trait]
impl Session for NoSession {
    async fn run_step(&mut self, _step: &str, _plan: &AdoptionPlan, _at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        Err(Failure::new("not adopted here"))
    }

    async fn answers(&mut self, _at: Ipv4Addr, _plan: &AdoptionPlan) -> bool {
        false
    }

    async fn undo(&mut self, _at: Ipv4Addr) -> bool {
        true
    }
}

/// A switch's reading: eight ports, each on the LAN alone, and what it learned where.
fn reading(learned: &[(&str, u32)]) -> ItemReading {
    ItemReading {
        ports: (1..=8)
            .map(|port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false })
            .collect(),
        learned: learned.iter().map(|(a, port)| Learned { hardware_address: a.to_string(), port: *port }).collect(),
        vlans: Some((1..=8).map(|port| (port, lan_alone())).collect()),
        ..ItemReading::default()
    }
}

/// The hall switch on the box's port 3 by its port 8, the desk switch on its port 2 by its port 8,
/// and a laptop on the desk switch's port 1; the appliance activated, both switches adopted, at
/// their factory port settings. On `store`.
async fn two_adopted_switches_in(store: SqliteStore) -> (Arc<Engine>, Arc<MockHal>, Arc<Bench>, [InfrastructureId; 2]) {
    let bench = Arc::new(Bench::default());
    bench.readings.lock().unwrap().extend([
        (HALL_AT, reading(&[(DESK, 2), (LAPTOP, 2), (THE_BOX, 8)])),
        (DESK_AT, reading(&[(LAPTOP, 1), (HALL, 8), (THE_BOX, 8)])),
    ]);
    let (engine, mock, _) = super::heard::hearing_in(
        store,
        vec![
            super::heard::answering(21, 2, false, "hall-switch"),
            super::heard::answering(22, 2, false, "desk-switch"),
        ],
    )
    .await;
    engine.adopts_with(Arc::new(Registry::new().with_driver(Arc::new(Follows(bench.clone())))));
    super::heard::hear(&engine, 21).await;
    super::heard::hear(&engine, 22).await;
    engine.observed(super::wiring::heard(&[(HALL, 3), (DESK, 3), (LAPTOP, 3)])).await.unwrap();
    if !engine.store().state().unwrap().activated {
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root()).await.unwrap();
        let mut store = engine.store();
        let mut state = store.state().unwrap();
        crate::adoption::adopt(&mut state, HALL, "k7mq2xv9pt4hn3wa", None);
        crate::adoption::adopt(&mut state, DESK, "p3wn8tq5vx2mk9ra", None);
        store.save_state(&state).unwrap();
    }
    // Their management moved onto the Infrastructure VLAN, as their adoption did.
    super::heard::on_the_infrastructure_vlan(&engine, 0x15).await;
    super::heard::on_the_infrastructure_vlan(&engine, 0x16).await;
    engine.read_infrastructure().await.unwrap();
    let id = |name: &str| found_items(&engine).into_iter().find(|i| i.spec.name == name).unwrap().id;
    let ids = [id("hall-switch"), id("desk-switch")];
    (engine, mock, bench, ids)
}

async fn two_adopted_switches() -> (Arc<Engine>, Arc<MockHal>, Arc<Bench>, [InfrastructureId; 2]) {
    two_adopted_switches_in(SqliteStore::open_in_memory().unwrap()).await
}

fn ports_of(engine: &Engine, id: &InfrastructureId) -> crate::resources::PortsStatus {
    let adoption = engine.infrastructure_item(id).unwrap().status.adoption.expect("adopted");
    assert_eq!(adoption.state, AdoptionState::Adopted);
    adoption.ports.expect("its ports follow the plan")
}

#[tokio::test]
pub(super) async fn adopted_switches_are_set_to_the_plan_nearest_the_router_first_and_show_it_under_way_till_then() {
    let (engine, _mock, bench, [hall, desk]) = two_adopted_switches().await;
    let vlan = engine.store().state().unwrap().infrastructure_network.expect("picked").vlan;
    assert!(ports_of(&engine, &hall).updating, "never set yet");
    assert!(
        engine.anomalies().unwrap().iter().all(|a| a.status.kind != crate::state::AnomalyKind::VlanSettings),
        "nothing to do by hand while the router sets them: {:?}",
        engine.anomalies().unwrap()
    );

    engine.follow_plan(None).await.unwrap();

    let calls = bench.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].starts_with("192.0.2.21 ") && calls[1].starts_with("192.0.2.22 "), "the hall first: {calls:?}");
    assert!(calls[0].contains("2 Trunk") && calls[0].contains("8 Trunk"), "{calls:?}");
    let set = bench.port(HALL_AT, 2);
    assert_eq!((set.pvid, set.untagged.clone()), (Some(1), [1].into()));
    assert!(set.tagged.contains(&vlan), "{set:?}");
    for id in [&hall, &desk] {
        let ports = ports_of(&engine, id);
        assert_eq!((ports.updating, ports.failure, ports.ports), (false, None, vec![]));
    }
    engine.follow_plan(None).await.unwrap();
    assert_eq!(bench.calls(), Vec::<String>::new(), "nothing differs: nothing is sent");
}

#[tokio::test]
pub(super) async fn a_port_set_by_hand_is_put_back_at_the_next_reading_or_at_its_check() {
    let (engine, _mock, bench, [hall, _desk]) = two_adopted_switches().await;
    engine.follow_plan(None).await.unwrap();
    let set = bench.port(HALL_AT, 2);
    bench.calls();

    // Read back otherwise.
    bench.by_hand(HALL_AT, 2, lan_alone());
    engine.read_infrastructure().await.unwrap();
    assert_eq!(ports_of(&engine, &hall).ports, vec![2], "out of step");
    engine.follow_plan(None).await.unwrap();
    assert_eq!(bench.calls().len(), 1, "the hall switch alone");
    assert_eq!(bench.port(HALL_AT, 2), set, "put back");

    // Changed by hand between two readings: its check sets it to the plan first.
    bench.by_hand(HALL_AT, 2, lan_alone());
    let checked = engine.check(&hall).await.unwrap();
    assert_eq!(checked.status.check, Some(crate::resources::Check::Passed));
    assert_eq!(bench.port(HALL_AT, 2), set, "put back by its check");
}

#[tokio::test]
pub(super) async fn an_un_adopted_switch_is_left_as_the_owner_sets_it_until_it_is_taken_up_again() {
    let (engine, _mock, bench, [hall, _desk]) = two_adopted_switches().await;
    engine.follow_plan(None).await.unwrap();
    let set = bench.port(HALL_AT, 2);
    bench.calls();
    let adopted = |adopted| InfrastructureSpecPatch { adopted: Some(adopted), ..InfrastructureSpecPatch::default() };

    let item = engine.update_infrastructure(&hall, &adopted(false), root()).await.unwrap();
    assert_eq!(item.status.adoption.unwrap().state, AdoptionState::Unadopted);
    assert_eq!(engine.admin_password(&hall).unwrap(), "k7mq2xv9pt4hn3wa", "the switch keeps it");
    bench.by_hand(HALL_AT, 2, lan_alone());
    engine.read_infrastructure().await.unwrap();
    engine.follow_plan(None).await.unwrap();
    assert_eq!(bench.calls(), Vec::<String>::new(), "the owner's to set now");
    let poe = InfrastructureSpecPatch { poe: Some([(2, false)].into()), ..InfrastructureSpecPatch::default() };
    assert!(engine.update_infrastructure(&hall, &poe, root()).await.is_err(), "its PoE too");

    let item = engine.update_infrastructure(&hall, &adopted(true), root()).await.unwrap();
    assert_eq!(item.status.adoption.unwrap().state, AdoptionState::Adopted);
    engine.follow_plan(None).await.unwrap();
    assert_eq!(bench.port(HALL_AT, 2), set, "set to the plan again");
}

#[tokio::test]
pub(super) async fn moving_a_switch_into_the_black_hole_disables_its_port_at_once_and_a_revert_follows_back() {
    let (engine, mock, bench, [hall, desk]) = two_adopted_switches().await;
    engine.follow_plan(None).await.unwrap();
    bench.calls();
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;

    engine.update_infrastructure(&desk, &infrastructure_patch(None, Some(true), None), root()).await.unwrap();
    assert!(engine.confirm_window().unwrap().is_some(), "pending");
    engine.follow_plan(None).await.unwrap();
    let calls = bench.calls();
    assert_eq!(calls.len(), 1, "the hall switch, with nothing to wait on: {calls:?}");
    assert!(calls[0].contains("2 Disabled"), "{calls:?}");
    assert_eq!(bench.port(HALL_AT, 2), PortVlans::default());

    // Nobody confirmed it: it reverts, and the hall switch follows back.
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert_eq!(engine.confirm_window().unwrap(), None, "reverted");
    engine.follow_plan(None).await.unwrap();
    assert!(bench.calls().iter().any(|c| c.starts_with("192.0.2.21 ") && c.contains("2 Trunk")));
    assert_eq!(bench.port(HALL_AT, 2).untagged, [1].into());
    assert!(!ports_of(&engine, &hall).updating);
}

#[tokio::test]
pub(super) async fn one_that_doesnt_answer_shows_its_ports_under_way_and_one_that_fails_makes_each_port_that_differs_an_anomaly()
 {
    let (engine, _mock, bench, [hall, desk]) = two_adopted_switches().await;
    bench.silent.lock().unwrap().insert(DESK_AT);
    engine.follow_plan(None).await.unwrap();
    let ports = ports_of(&engine, &desk);
    assert_eq!((ports.updating, ports.failure), (true, None), "under way, no failure");
    assert_eq!(
        engine.check(&desk).await.unwrap().status.check,
        Some(crate::resources::Check::Passed),
        "no check fails on it"
    );
    assert!(!ports_of(&engine, &hall).updating, "nothing waits on it");

    // It answers, and can't take the change.
    bench.silent.lock().unwrap().clear();
    *bench.fails.lock().unwrap() = Some("its model can't turn port 3 off".into());
    bench.by_hand(DESK_AT, 8, lan_alone());
    engine.read_infrastructure().await.unwrap();
    engine.follow_plan(None).await.unwrap();
    let ports = ports_of(&engine, &desk);
    assert_eq!((ports.updating, ports.failure.as_deref()), (false, Some("Its model can't turn port 3 off.")));
    let anomaly = engine.anomalies().unwrap().into_iter().find(|a| a.id == format!("vlan_settings:{desk}:8"));
    let fix = anomaly.expect("its uplink, by hand").status.fix;
    assert!(fix.is_some_and(|f| f.starts_with("Make port 8 a trunk")));
}

#[tokio::test]
pub(super) async fn an_adopted_switch_unplugged_keeps_its_port_on_the_hall_switch_across_a_restart() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let (engine, _mock, _bench, [hall, desk]) = two_adopted_switches_in(SqliteStore::open(file.path()).unwrap()).await;
    let role = |engine: &Engine| engine.infrastructure_item(&hall).unwrap().status.ports[1].role;
    assert_eq!(role(&engine), Some(PortRole::Trunk));
    // Unplugged: offline, and the hall switch forgets what it learned on its port 2.
    engine.observed(Observation::presence(Presence::offline(DESK))).await.unwrap();
    engine.readings().items.get_mut(&hall).unwrap().learned.retain(|l| l.port != 2);
    // The box keeps what it heard on its port.
    engine.observed(super::wiring::heard(&[(HALL, 3), (DESK, 3), (LAPTOP, 3)])).await.unwrap();
    assert_eq!(role(&engine), Some(PortRole::Trunk), "its port keeps its role");
    drop(engine);

    // The core starts again while it is still unplugged.
    let (engine, _mock, bench, ids) = {
        let store = SqliteStore::open(file.path()).unwrap();
        let bench = Arc::new(Bench::default());
        bench.readings.lock().unwrap().insert(HALL_AT, reading(&[(LAPTOP, 2), (THE_BOX, 8)]));
        let (engine, mock, _) =
            super::heard::hearing_in(store, vec![super::heard::answering(21, 2, false, "hall-switch")]).await;
        engine.adopts_with(Arc::new(Registry::new().with_driver(Arc::new(Follows(bench.clone())))));
        super::heard::hear(&engine, 21).await;
        engine.observed(super::wiring::heard(&[(HALL, 3), (DESK, 3), (LAPTOP, 3)])).await.unwrap();
        super::heard::on_the_infrastructure_vlan(&engine, 0x15).await;
        engine.read_infrastructure().await.unwrap();
        (engine, mock, bench, [hall.clone(), desk.clone()])
    };
    assert_eq!(role(&engine), Some(PortRole::Trunk), "its port keeps its role after the restart");
    engine.follow_plan(None).await.unwrap();
    assert!(bench.calls().iter().all(|c| c.contains("2 Trunk")), "nothing undoes it");
    let up = engine.links().unwrap().into_iter().find(|l| l.status.ends[1].item == ids[1]).expect("still placed");
    assert_eq!((up.status.ends[0].item.clone(), up.status.ends[0].port), (hall.clone(), Some(2)));
}

/// The hall switch goes silent, and the core starts again: it is heard nowhere, though what it passes on
/// still is. Clients see it where it was, with the two behind it, while nothing is set by that; and what
/// is held to those behind it lasts, whichever of them looks like the first on the port meanwhile.
#[tokio::test]
pub(super) async fn a_switch_gone_silent_is_shown_where_it_was_after_a_restart_and_nothing_is_set_by_it() {
    const ATTIC: &str = "02:00:00:00:00:17";
    let file = tempfile::NamedTempFile::new().unwrap();
    let (engine, _mock, _bench, [hall, desk]) = two_adopted_switches_in(SqliteStore::open(file.path()).unwrap()).await;
    drop(engine);

    let store = SqliteStore::open(file.path()).unwrap();
    let bench = Arc::new(Bench::default());
    bench.readings.lock().unwrap().insert(DESK_AT, reading(&[]));
    let answers = ["desk-switch", "attic-switch"];
    let answers = (22..).zip(answers).map(|(n, name)| super::heard::answering(n, 2, false, name)).collect();
    let (engine, _mock, _) = super::heard::hearing_in(store, answers).await;
    engine.adopts_with(Arc::new(Registry::new().with_driver(Arc::new(Follows(bench.clone())))));
    super::heard::hear(&engine, 22).await;
    super::heard::hear(&engine, 23).await;
    let attic = found_items(&engine).into_iter().find(|i| i.spec.name == "attic-switch").unwrap().id;
    {
        let mut store = engine.store();
        let mut state = store.state().unwrap();
        crate::adoption::adopt(&mut state, ATTIC, "r5hk2wm8zc4tj7qe", None);
        store.save_state(&state).unwrap();
    }
    let to_the_attic = {
        let mut link = engine.readings().held[&desk].clone();
        link.ends[0].port = Some(4);
        link.ends[1].item = attic.clone();
        link
    };
    engine.readings().held.insert(attic.clone(), to_the_attic);
    // One after another, as they are heard once the box starts: the desk switch is alone there at first.
    for heard in [&[(DESK, 3)][..], &[(DESK, 3), (ATTIC, 3), (LAPTOP, 3)]] {
        engine.observed(super::wiring::heard(heard)).await.unwrap();
        engine.read_infrastructure().await.unwrap();
    }
    engine.read_infrastructure().await.unwrap();

    let up = |id: &InfrastructureId| {
        let links = engine.links().unwrap();
        let link = links.into_iter().find(|l| l.status.ends[1].item == *id)?;
        Some((link.status.ends[0].item.clone(), link.status.ends[0].port))
    };
    assert!(!engine.infrastructure_item(&hall).unwrap().status.online);
    assert_eq!(up(&hall), Some((crate::wiring::appliance(), Some(3))));
    assert_eq!(up(&desk), Some((hall.clone(), Some(2))));
    assert_eq!(up(&attic), Some((hall.clone(), Some(4))));
    let router = engine.infrastructure().unwrap().into_iter().find(|i| i.id == crate::wiring::appliance()).unwrap();
    assert_eq!(router.status.ports.iter().find(|p| p.port == 3).unwrap().link, Some(hall.clone()));

    engine.follow_plan(None).await.unwrap();
    assert_eq!(bench.calls(), Vec::<String>::new(), "no port is set by where a cable was");
    let held = engine.readings().held.clone();
    assert_eq!(held[&desk].ends[0].item, hall, "still held, though one of the two looks like the first there");
    assert_eq!(held[&attic].ends[0].item, hall);
}
