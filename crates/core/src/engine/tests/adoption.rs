//! The engine's tests: adoption (#205). A switch is offered only when it may be; an adoption runs
//! its steps in order and saves only at its end; one that fails at any step stops there, saves
//! nothing and restarts the switch; and the admin password it picks is kept but never logged. The
//! driver is a fake at the trait: what each step does to a real one is the GS1900 driver's tests'.

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use crate::{
    adoption::{self, DeviceKind, Driver, DriverManifest, Failure, ModelPattern, ModelSpec, Registry, Session, Survey},
    readings::{ItemReading, Learned, ReadPort},
    resources::{AdoptionState, AdoptionStep, JobState},
    state::State,
};

use super::*;

const SWITCH: &str = "02:00:00:00:00:15";
const DESKTOP: &str = "02:00:00:00:00:31";
const TABLET: &str = "02:00:00:00:00:32";
const AT: std::net::Ipv4Addr = std::net::Ipv4Addr::new(192, 0, 2, 21);
const FIRMWARE: &str = "V2.90(AAZI.3) | 10/05/2026";

/// A GS1900 as the engine reads it over SNMP, and as a fake driver sets it up: what it answers, and
/// every call the driver had, in order.
#[derive(Default)]
struct Bench {
    /// The community it answers besides `public`, once the adoption set one; `public` no more then.
    own: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    /// The step it fails at.
    fails_at: Mutex<Option<AdoptionStep>>,
    /// Whether it is at its factory settings.
    fresh: Mutex<bool>,
    engine: OnceLock<std::sync::Weak<Engine>>,
}

impl Bench {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn call(&self, step: Option<AdoptionStep>, what: String) -> Result<(), Failure> {
        self.calls.lock().unwrap().push(what);
        match step.is_some() && *self.fails_at.lock().unwrap() == step {
            true => Err(Failure::new("the switch said no")),
            false => Ok(()),
        }
    }

    fn answers(&self, community: &str) -> bool {
        match &*self.own.lock().unwrap() {
            Some(own) => own == community,
            None => community == wrenway_snmp::PUBLIC,
        }
    }
}

#[async_trait::async_trait]
impl crate::snmp::Reader for Bench {
    async fn read(&self, address: std::net::Ipv4Addr, community: &str) -> Option<crate::snmp::Reading> {
        let (_, mut reading) = super::heard::answering(21, 2, false, "hall-switch");
        reading.description = Some("GS1900-10HP".into());
        reading.interfaces[0].hardware_address = vec![2, 0, 0, 0, 0, 0x15];
        (address == AT && self.answers(community)).then_some(reading)
    }

    async fn writes(&self, _address: std::net::Ipv4Addr, community: &str) -> Option<bool> {
        Some(community == wrenway_snmp::PUBLIC)
    }

    async fn read_wiring(&self, address: std::net::Ipv4Addr, community: &str) -> Option<ItemReading> {
        if address != AT || !self.answers(community) {
            return None;
        }
        let port = |port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false };
        Some(ItemReading {
            ports: (1..=8).map(port).collect(),
            learned: vec![
                Learned { hardware_address: DESKTOP.into(), port: 1 },
                Learned { hardware_address: TABLET.into(), port: 8 },
            ],
            ..ItemReading::default()
        })
    }
}

fn fake_drivers(bench: Arc<Bench>) -> Arc<Registry> {
    Arc::new(Registry::new().with_driver(Arc::new(FakeDriver(bench))).with_reached_within(Duration::from_secs(2)))
}

struct FakeDriver(Arc<Bench>);

#[async_trait::async_trait]
impl Driver for FakeDriver {
    fn manifest(&self) -> DriverManifest {
        let mut model =
            ModelSpec::confirmed(ModelPattern::exact("GS1900-10HP"), DeviceKind::Switch, &["V2.90(AAZI.3)"]);
        model.mac_authentication = adoption::MacAuthSupport::Unsupported;
        model.lldp_numeric_ports = Some(10);
        let mut manifest = DriverManifest::new("fake-switch", vec![model]);
        manifest.admin_user = Some("admin".into());
        manifest
    }

    async fn survey(&self, reach: &adoption::Reach) -> Option<Survey> {
        let at = reach.at;
        let fresh = *self.0.fresh.lock().unwrap();
        self.0.calls.lock().unwrap().push(format!("survey {at}"));
        Some(Survey {
            firmware: Some(FIRMWARE.into()),
            fresh: if fresh { Ok(()) } else { Err("It isn't at its factory settings.".into()) },
        })
    }

    async fn session(&self, _reach: &adoption::Reach) -> Box<dyn Session> {
        Box::new(FakeSession(self.0.clone()))
    }
}

struct FakeSession(Arc<Bench>);

#[async_trait::async_trait]
impl Session for FakeSession {
    async fn inspect(
        &mut self,
        _context: &crate::adoption::Inspection,
    ) -> Result<Option<crate::readings::ItemReading>, Failure> {
        self.0.call(Some(AdoptionStep::Inspect), "inspect".into()).map(|_| None)
    }

    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<(), Failure> {
        let named: Vec<String> = vlans.iter().map(|(v, name)| format!("{v} {name}")).collect();
        self.0.call(Some(AdoptionStep::Vlans), format!("vlans {}", named.join(", ")))
    }

    async fn ports(&mut self, roles: &BTreeMap<u32, wrenway_adoption::PortRole>, vlans: &[u16]) -> Result<(), Failure> {
        let roles: Vec<String> = roles.iter().map(|(p, r)| format!("{p} {r:?}")).collect();
        self.0.call(Some(AdoptionStep::Ports), format!("ports {} on {vlans:?}", roles.join(", ")))
    }

    async fn admin_password(&mut self, password: &str) -> Result<(), Failure> {
        assert_eq!(password.len(), adoption::PASSWORD_LENGTH);
        self.0.call(Some(AdoptionStep::Password), "admin password".into())
    }

    async fn community(&mut self, own: &str) -> Result<(), Failure> {
        self.0.call(Some(AdoptionStep::Snmp), "community".into())?;
        *self.0.own.lock().unwrap() = Some(own.to_string());
        Ok(())
    }

    async fn management(&mut self, vlan: u16) -> Result<(), Failure> {
        self.0.call(Some(AdoptionStep::Management), format!("management {vlan}"))?;
        // It moves onto the VLAN, and asks for an address there: the box hears it there.
        if *self.0.fails_at.lock().unwrap() != Some(AdoptionStep::Reached)
            && let Some(engine) = self.0.engine.get().and_then(|e| e.upgrade())
        {
            tokio::spawn(async move { super::heard::on_the_infrastructure_vlan(&engine, 0x15).await });
        }
        Ok(())
    }

    async fn answers(&mut self, at: std::net::Ipv4Addr, own: &str) -> bool {
        self.0.answers(own) && at == std::net::Ipv4Addr::new(192, 0, 2, 0x15)
    }

    async fn save(&mut self, at: std::net::Ipv4Addr) -> Result<(), Failure> {
        self.0.call(Some(AdoptionStep::Save), format!("save at {at}"))
    }

    async fn undo(&mut self, _at: std::net::Ipv4Addr) -> bool {
        self.0.calls.lock().unwrap().push("restart".into());
        true
    }
}

/// An engine that found a factory GS1900 on the box's port 3, with a desktop behind it on its port
/// 1 and the tablet alone on the box's port 2 (which it learned on its uplink, port 8), and read it: trusted, reached by cable. Gives the switch's id.
async fn a_factory_gs1900(fresh: bool) -> (Arc<Engine>, Arc<Bench>, InfrastructureId) {
    let bench = Arc::new(Bench { fresh: Mutex::new(fresh), ..Bench::default() });
    let engine = Engine::with_snmp(SqliteStore::open_in_memory().unwrap(), SnmpReader { reader: bench.clone() });
    engine.adopts_with(fake_drivers(bench.clone()));
    let _ = bench.engine.set(Arc::downgrade(&engine));
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.observed(online_at(SWITCH, "192.0.2.21")).await.unwrap();
    engine.asked_all().await;
    engine.observed(super::wiring::heard(&[(SWITCH, 3), (DESKTOP, 3), (TABLET, 2)])).await.unwrap();
    engine.read_infrastructure().await.unwrap();
    let id = found_items(&engine)[0].id.clone();
    (engine, bench, id)
}

fn adoption_of(engine: &Engine, id: &InfrastructureId) -> Option<Box<crate::resources::Adoption>> {
    engine.infrastructure_item(id).unwrap().status.adoption
}

/// Waits for job `id` to end, and gives it.
async fn ended(engine: &Engine, id: &JobId) -> Job {
    for _ in 0..400 {
        let job = engine.job(id).unwrap();
        if job.status.state != JobState::Running {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("job {id} never ended");
}

#[tokio::test]
pub(super) async fn a_trusted_cabled_gs1900_at_its_factory_settings_is_offered_and_one_set_up_is_not() {
    let (engine, bench, id) = a_factory_gs1900(true).await;
    assert!(bench.calls().contains(&format!("survey {AT}")), "read with public for adoption");
    let adoption = adoption_of(&engine, &id).expect("offered");
    assert_eq!((adoption.state, adoption.firmware.as_deref()), (AdoptionState::Offered, Some(FIRMWARE)));
    assert!(engine.infrastructure_item(&id).unwrap().status.adoptable);

    let (engine, _, id) = a_factory_gs1900(false).await;
    let adoption = adoption_of(&engine, &id).expect("said why not");
    assert_eq!(adoption.state, AdoptionState::NeedsFactoryReset);
    assert!(!engine.infrastructure_item(&id).unwrap().status.adoptable);
    let refused = engine.adopt(&id, None).await.unwrap_err();
    assert!(matches!(refused, Error::Refused(r) if r.code() == "not_adoptable"));
}

#[tokio::test]
pub(super) async fn a_switch_in_the_black_hole_is_neither_read_for_adoption_nor_offered() {
    let (engine, bench, id) = a_factory_gs1900(true).await;
    engine
        .update_infrastructure(&id, &super::infrastructure::infrastructure_patch(None, Some(true), None), None)
        .await
        .unwrap();
    bench.calls.lock().unwrap().clear();
    engine.read_infrastructure().await.unwrap();
    assert!(bench.calls().is_empty(), "{:?}", bench.calls());
    assert_eq!(adoption_of(&engine, &id), None);
}

#[tokio::test]
pub(super) async fn an_adoption_runs_every_step_in_order_saves_last_and_keeps_the_password_unlogged() {
    let (engine, bench, id) = a_factory_gs1900(true).await;
    bench.calls.lock().unwrap().clear();
    let vlan = engine.store().state().unwrap().infrastructure_network.unwrap().vlan;

    let (job, log) = logged(async {
        let job = engine.adopt(&id, super::heard::root()).await.unwrap();
        assert_eq!((job.status.kind, job.status.item.as_ref()), (JobKind::Adopt, Some(&id)));
        assert_eq!(adoption_of(&engine, &id).unwrap().state, AdoptionState::Adopting);
        assert!(matches!(engine.adopt(&id, None).await, Err(Error::Refused(r)) if r.code() == "adopting"));
        ended(&engine, &job.id).await
    })
    .await;

    assert_eq!(job.status.state, JobState::Done, "{:?}", job.status.error);
    assert_eq!((job.status.progress.done, job.status.progress.total), (9, 9));
    let calls: Vec<String> = bench.calls().into_iter().filter(|c| !c.starts_with("survey")).collect();
    let vlans = engine.infrastructure_item(&id).unwrap().status.hand_setup.unwrap().vlans;
    let named: Vec<String> = vlans
        .iter()
        .map(|v| if *v == vlan { format!("{v} infrastructure") } else { format!("{v} wrenway-{v}") })
        .collect();
    assert_eq!(
        calls,
        [
            "inspect".to_string(),
            format!("vlans {}", named.join(", ")),
            format!(
                "ports 1 Untagged, 2 Untagged, 3 Untagged, 4 Untagged, 5 Untagged, 6 Untagged, 7 Untagged, 8 Trunk on {vlans:?}"
            ),
            "admin password".into(),
            "community".into(),
            format!("management {vlan}"),
            "save at 192.0.2.21".into(),
        ]
    );
    let password = engine.store().state().unwrap().adopted[SWITCH].admin_password.clone();
    assert_eq!(password.len(), adoption::PASSWORD_LENGTH);
    let adoption = adoption_of(&engine, &id).unwrap();
    assert_eq!(adoption.state, AdoptionState::Adopted);
    assert_eq!(engine.admin_password(&id).unwrap(), password, "handed out on its own, never in the status");
    assert!(!log.contains(&password), "the admin password is never logged: {log}");
    let own = engine.store().state().unwrap().snmp_community.unwrap();
    assert!(!log.contains(&own), "nor the community: {log}");
    assert!(log.contains("is adopted"), "{log}");
}

#[tokio::test]
pub(super) async fn an_adoption_that_fails_at_any_step_stops_there_saves_nothing_and_restarts_the_switch() {
    for step in [
        AdoptionStep::Vlans,
        AdoptionStep::Ports,
        AdoptionStep::Password,
        AdoptionStep::Snmp,
        AdoptionStep::Management,
        AdoptionStep::Reached,
        AdoptionStep::Save,
    ] {
        let (engine, bench, id) = a_factory_gs1900(true).await;
        *bench.fails_at.lock().unwrap() = Some(step);
        bench.calls.lock().unwrap().clear();

        let job = engine.adopt(&id, None).await.unwrap();
        let job = ended(&engine, &job.id).await;

        assert_eq!(job.status.state, JobState::Failed, "{step:?}");
        assert_eq!(job.status.step, Some(step));
        assert_eq!(job.status.progress.done, step.number() - 1, "{step:?}");
        let error = job.status.error.unwrap();
        assert!(error.starts_with(&format!("{} failed: ", step.doing())), "{error}");
        assert!(error.ends_with("Nothing was saved on it: it was restarted, back at its factory settings."), "{error}");
        let calls = bench.calls();
        assert_eq!(calls.last().map(String::as_str), Some("restart"), "{step:?}: {calls:?}");
        assert!(engine.store().state().unwrap().adopted.is_empty(), "{step:?}: no password kept");
        let adoption = adoption_of(&engine, &id).unwrap();
        assert_eq!((adoption.state, adoption.why), (AdoptionState::Failed, Some(error)));
    }
}

#[tokio::test]
pub(super) async fn a_switch_that_isnt_as_its_driver_knows_it_is_left_as_it_was() {
    let (engine, bench, id) = a_factory_gs1900(true).await;
    *bench.fails_at.lock().unwrap() = Some(AdoptionStep::Inspect);
    bench.calls.lock().unwrap().clear();

    let job = engine.adopt(&id, None).await.unwrap();
    let job = ended(&engine, &job.id).await;

    assert_eq!((job.status.state, job.status.step), (JobState::Failed, Some(AdoptionStep::Inspect)));
    assert_eq!(job.status.progress.done, 1, "its way up alone");
    let error = job.status.error.unwrap();
    assert_eq!(error, "Checking its settings failed: the switch said no. Nothing was changed on it.");
    let calls: Vec<String> = bench.calls().into_iter().filter(|c| !c.starts_with("survey")).collect();
    assert_eq!(calls, ["inspect"], "nothing changed, and no restart");
}

#[tokio::test]
pub(super) async fn the_admin_password_outlives_a_rollback_to_before_the_adoption() {
    let (engine, _bench, id) = a_factory_gs1900(true).await;
    let job = engine.adopt(&id, None).await.unwrap();
    assert_eq!(ended(&engine, &job.id).await.status.state, JobState::Done);
    let kept = engine.store().state().unwrap().adopted.clone();
    let state = adoption::kept_from(State::default(), &engine.store().state().unwrap());
    assert_eq!(state.adopted, kept);
}
