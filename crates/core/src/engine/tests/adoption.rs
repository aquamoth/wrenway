//! The engine's tests: adoption (#205). A device is offered only when it may be; untested models
//! and firmware are offered with a warning and need an explicit go-ahead; an adoption runs its
//! driver's declared steps in order and commits only at its end; one that fails at any step stops
//! there, saves nothing and recovers; a non-SNMP access point driver fits with no SNMP reader and
//! no switch steps; and the admin password it picks is kept but never logged.

use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};

use crate::{
    adoption::{
        self, AdoptionPlan, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverCheckReason, DriverManifest,
        DriverRead, Failure, FeatureSupport, ModelPattern, ModelSpec, ReadAuth, Recognised, Registry, Session,
        StepOutcome, StepSpec, Survey, WifiCapabilities,
    },
    readings::{ItemReading, Learned, ReadPort},
    resources::{AdoptionState, Check, CheckReason, JobState, UntestedKind, WifiFeatureSupport},
    state::{State, WifiSpec},
};

use super::*;

const SWITCH: &str = "02:00:00:00:00:15";
const DESKTOP: &str = "02:00:00:00:00:31";
const TABLET: &str = "02:00:00:00:00:32";
const AT: std::net::Ipv4Addr = std::net::Ipv4Addr::new(192, 0, 2, 21);
const FIRMWARE: &str = "V2.90(AAZI.3) | 10/05/2026";

fn switch_steps() -> Vec<StepSpec> {
    vec![
        StepSpec::inspect("inspect", "Check settings"),
        StepSpec::configure("vlans", "Configure networks"),
        StepSpec::configure("ports", "Configure ports"),
        StepSpec::configure("password", "Set admin password"),
        StepSpec::configure("snmp", "Enable monitoring"),
        StepSpec::configure("management", "Move to management network"),
        StepSpec::commit("save", "Save settings"),
    ]
}

/// A GS1900 as the engine reads it through its driver, and as a fake driver sets it up: what it
/// answers, and every call the driver had, in order.
#[derive(Default)]
struct Bench {
    /// The community it answers besides `public`, once the adoption set one; `public` no more then.
    own: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    /// The step id it fails at.
    fails_at: Mutex<Option<String>>,
    /// Whether it is at its factory settings.
    fresh: Mutex<bool>,
    /// Firmware reported in its survey.
    firmware: Mutex<String>,
    /// Model reported during SNMP discovery.
    model: Mutex<String>,
    engine: OnceLock<std::sync::Weak<Engine>>,
}

impl Bench {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn call(&self, step: &str, what: String) -> Result<(), Failure> {
        self.calls.lock().unwrap().push(what);
        match self.fails_at.lock().unwrap().as_deref() == Some(step) {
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

    fn wiring_reading() -> ItemReading {
        let port = |port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false };
        ItemReading {
            ports: (1..=8).map(port).collect(),
            learned: vec![
                Learned { hardware_address: DESKTOP.into(), port: 1 },
                Learned { hardware_address: TABLET.into(), port: 8 },
            ],
            ..ItemReading::default()
        }
    }
}

#[async_trait::async_trait]
impl crate::snmp::Reader for Bench {
    async fn read(&self, address: std::net::Ipv4Addr, community: &str) -> Option<crate::snmp::Reading> {
        let (_, mut reading) = super::heard::answering(21, 2, false, "hall-switch");
        reading.description = Some(self.model.lock().unwrap().clone());
        reading.interfaces[0].hardware_address = vec![2, 0, 0, 0, 0, 0x15];
        (address == AT && self.answers(community)).then_some(reading)
    }

    async fn writes(&self, _address: std::net::Ipv4Addr, community: &str) -> Option<bool> {
        Some(community == wrenway_snmp::PUBLIC)
    }

    async fn read_wiring(&self, address: std::net::Ipv4Addr, community: &str) -> Option<ItemReading> {
        (address == AT && self.answers(community)).then(Self::wiring_reading)
    }
}

fn fake_drivers(bench: Arc<Bench>) -> Arc<Registry> {
    Arc::new(Registry::new().with_driver(Arc::new(FakeDriver(bench))).with_reached_within(Duration::from_secs(2)))
}

struct FakeDriver(Arc<Bench>);

#[async_trait::async_trait]
impl Driver for FakeDriver {
    fn manifest(&self) -> DriverManifest {
        let mut confirmed =
            ModelSpec::confirmed(ModelPattern::exact("GS1900-10HP"), DeviceKind::Switch, &["V2.90(AAZI.3)"]);
        confirmed.mac_authentication = adoption::MacAuthSupport::Unsupported;
        confirmed.lldp_numeric_ports = Some(10);
        confirmed.steps = switch_steps();

        let mut sibling = ModelSpec::untested_sibling(ModelPattern::prefix("GS1900"), DeviceKind::Switch);
        sibling.mac_authentication = adoption::MacAuthSupport::Unsupported;
        sibling.steps = switch_steps();

        let mut manifest = DriverManifest::new("fake-switch", vec![confirmed, sibling]);
        manifest.admin_user = Some("admin".into());
        manifest
    }

    async fn read(&self, reach: &adoption::Reach, creds: &Credentials) -> DriverRead {
        if reach.at != AT {
            return DriverRead::no_answer("wrong address");
        }
        if creds.trusted
            && let Some(own) = creds.snmp_community.as_deref()
            && self.0.answers(own)
        {
            return DriverRead { reading: Some(Bench::wiring_reading()), survey: None, auth: ReadAuth::Own };
        }
        if !self.0.answers(wrenway_snmp::PUBLIC) {
            return DriverRead::no_answer("no public");
        }
        let survey = creds.trusted.then(|| {
            let fresh = *self.0.fresh.lock().unwrap();
            let firmware = self.0.firmware.lock().unwrap().clone();
            self.0.calls.lock().unwrap().push(format!("survey {}", reach.at));
            Survey {
                firmware: Some(firmware),
                deferred: false,
                fresh: if fresh { Ok(()) } else { Err("It isn't at its factory settings.".into()) },
            }
        });
        DriverRead { reading: Some(Bench::wiring_reading()), survey, auth: ReadAuth::Factory }
    }

    async fn check(&self, reach: &adoption::Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        if reach.at != AT {
            return Err(DriverCheckFailure { reason: DriverCheckReason::NoAnswer, why: "no answer".into() });
        }
        let Some(own) = creds.snmp_community.as_deref() else {
            return Err(DriverCheckFailure { reason: DriverCheckReason::NoAnswer, why: "no community".into() });
        };
        if self.0.answers(own) && !self.0.answers(wrenway_snmp::PUBLIC) {
            Ok(())
        } else {
            Err(DriverCheckFailure { reason: DriverCheckReason::Public, why: "public still on".into() })
        }
    }

    async fn session(&self, _reach: &adoption::Reach) -> Box<dyn Session> {
        Box::new(FakeSession(self.0.clone()))
    }
}

struct FakeSession(Arc<Bench>);

#[async_trait::async_trait]
impl Session for FakeSession {
    async fn run_step(
        &mut self,
        step: &str,
        plan: &AdoptionPlan,
        at: std::net::Ipv4Addr,
    ) -> Result<StepOutcome, Failure> {
        match step {
            "inspect" => {
                self.0.call("inspect", "inspect".into())?;
                Ok(StepOutcome::default())
            }
            "vlans" => {
                let named: Vec<String> = plan.vlans.iter().map(|(v, name)| format!("{v} {name}")).collect();
                self.0.call("vlans", format!("vlans {}", named.join(", ")))?;
                Ok(StepOutcome::default())
            }
            "ports" => {
                let vlans: Vec<u16> = plan.vlans.iter().map(|(v, _)| *v).collect();
                let roles: Vec<String> = plan.port_roles.iter().map(|(p, r)| format!("{p} {r:?}")).collect();
                self.0.call("ports", format!("ports {} on {vlans:?}", roles.join(", ")))?;
                Ok(StepOutcome::default())
            }
            "password" => {
                assert_eq!(plan.admin_password.len(), adoption::PASSWORD_LENGTH);
                self.0.call("password", "admin password".into())?;
                Ok(StepOutcome { password_set: true, ..StepOutcome::default() })
            }
            "snmp" => {
                let own = plan.snmp_community.as_deref().ok_or_else(|| Failure::new("no community"))?;
                self.0.call("snmp", "community".into())?;
                *self.0.own.lock().unwrap() = Some(own.to_string());
                Ok(StepOutcome::default())
            }
            "management" => {
                self.0.call("management", format!("management {}", plan.infrastructure_vlan))?;
                // It moves onto the VLAN, and asks for an address there: the box hears it there.
                if self.0.fails_at.lock().unwrap().as_deref() != Some("reached")
                    && let Some(engine) = self.0.engine.get().and_then(|e| e.upgrade())
                {
                    tokio::spawn(async move { super::heard::on_the_infrastructure_vlan(&engine, 0x15).await });
                }
                Ok(StepOutcome::default())
            }
            "save" => {
                self.0.call("save", format!("save at {at}"))?;
                Ok(StepOutcome::default())
            }
            other => Err(Failure::new(format!("unknown step {other}"))),
        }
    }

    async fn answers(&mut self, at: std::net::Ipv4Addr, plan: &AdoptionPlan) -> bool {
        plan.snmp_community.as_deref().is_some_and(|own| self.0.answers(own))
            && at == std::net::Ipv4Addr::new(192, 0, 2, 0x15)
    }

    async fn undo(&mut self, _at: std::net::Ipv4Addr) -> bool {
        self.0.calls.lock().unwrap().push("restart".into());
        true
    }
}

/// An engine that found a factory GS1900 on the box's port 3, with a desktop behind it on its port
/// 1 and the tablet alone on the box's port 2 (which it learned on its uplink, port 8), and read it:
/// trusted, reached by cable. Gives the switch's id.
async fn a_factory_switch(fresh: bool, model: &str, firmware: &str) -> (Arc<Engine>, Arc<Bench>, InfrastructureId) {
    let bench = Arc::new(Bench {
        fresh: Mutex::new(fresh),
        firmware: Mutex::new(firmware.into()),
        model: Mutex::new(model.into()),
        ..Bench::default()
    });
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

async fn a_factory_gs1900(fresh: bool) -> (Arc<Engine>, Arc<Bench>, InfrastructureId) {
    a_factory_switch(fresh, "GS1900-10HP", FIRMWARE).await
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
    assert_eq!(adoption.untested, None);
    assert!(engine.infrastructure_item(&id).unwrap().status.adoptable);

    let (engine, _, id) = a_factory_gs1900(false).await;
    let adoption = adoption_of(&engine, &id).expect("said why not");
    assert_eq!(adoption.state, AdoptionState::NeedsFactoryReset);
    assert!(!engine.infrastructure_item(&id).unwrap().status.adoptable);
    let refused = engine.adopt(&id, None, false).await.unwrap_err();
    assert!(matches!(refused, Error::Refused(r) if r.code() == "not_adoptable"));
}

#[tokio::test]
pub(super) async fn untested_model_and_firmware_require_explicit_go_ahead_then_adopt() {
    for (model, firmware, kind) in [
        ("GS1900-10HP", "V2.80(AAZI.1) | 01/02/2024", UntestedKind::UntestedFirmware),
        ("GS1900-24", FIRMWARE, UntestedKind::UntestedModel),
    ] {
        let (engine, _, id) = a_factory_switch(true, model, firmware).await;
        let adoption = adoption_of(&engine, &id).expect("offered with warning");
        assert_eq!(adoption.state, AdoptionState::Offered);
        assert_eq!(adoption.untested.as_ref().map(|u| u.kind), Some(kind));

        let refused = engine.adopt(&id, None, false).await.unwrap_err();
        assert!(matches!(refused, Error::Refused(ref r) if r.code() == "confirm_untested"), "{refused:?}");

        let job = engine.adopt(&id, None, true).await.unwrap();
        let job = ended(&engine, &job.id).await;
        assert_eq!(job.status.state, JobState::Done, "{:?}", job.status.error);
        assert_eq!(adoption_of(&engine, &id).unwrap().state, AdoptionState::Adopted);
    }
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
        let job = engine.adopt(&id, super::heard::root(), false).await.unwrap();
        assert_eq!((job.status.kind, job.status.item.as_ref()), (JobKind::Adopt, Some(&id)));
        assert_eq!(job.status.steps.len(), 9);
        assert_eq!(job.status.steps[0].id, "way_up");
        assert_eq!(job.status.steps[7].id, "reached");
        assert_eq!(job.status.steps[8].id, "save");
        assert_eq!(adoption_of(&engine, &id).unwrap().state, AdoptionState::Adopting);
        assert!(matches!(engine.adopt(&id, None, false).await, Err(Error::Refused(r)) if r.code() == "adopting"));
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
    let cases = [
        ("vlans", "Configure networks", 2),
        ("ports", "Configure ports", 3),
        ("password", "Set admin password", 4),
        ("snmp", "Enable monitoring", 5),
        ("management", "Move to management network", 6),
        ("reached", "Wait for device on management network", 7),
        ("save", "Save settings", 8),
    ];
    for (step, label, done_before) in cases {
        let (engine, bench, id) = a_factory_gs1900(true).await;
        *bench.fails_at.lock().unwrap() = Some(step.into());
        bench.calls.lock().unwrap().clear();

        let job = engine.adopt(&id, None, false).await.unwrap();
        let job = ended(&engine, &job.id).await;

        assert_eq!(job.status.state, JobState::Failed, "{step}");
        assert_eq!(job.status.step.as_deref(), Some(step));
        assert_eq!(job.status.step_label.as_deref(), Some(label));
        assert_eq!(job.status.progress.done, done_before, "{step}");
        let error = job.status.error.unwrap();
        assert!(error.starts_with(&format!("{label} failed: ")), "{error}");
        assert!(error.ends_with("Nothing was saved on it: it was restarted, back at its factory settings."), "{error}");
        let calls = bench.calls();
        assert_eq!(calls.last().map(String::as_str), Some("restart"), "{step}: {calls:?}");
        assert!(engine.store().state().unwrap().adopted.is_empty(), "{step}: no password kept");
        let adoption = adoption_of(&engine, &id).unwrap();
        assert_eq!((adoption.state, adoption.why), (AdoptionState::Failed, Some(error)));
    }
}

#[tokio::test]
pub(super) async fn a_switch_that_isnt_as_its_driver_knows_it_is_left_as_it_was() {
    let (engine, bench, id) = a_factory_gs1900(true).await;
    *bench.fails_at.lock().unwrap() = Some("inspect".into());
    bench.calls.lock().unwrap().clear();

    let job = engine.adopt(&id, None, false).await.unwrap();
    let job = ended(&engine, &job.id).await;

    assert_eq!(job.status.state, JobState::Failed);
    assert_eq!(job.status.step.as_deref(), Some("inspect"));
    assert_eq!(job.status.step_label.as_deref(), Some("Check settings"));
    assert_eq!(job.status.progress.done, 1, "its way up alone");
    let error = job.status.error.unwrap();
    assert_eq!(error, "Check settings failed: the switch said no. Nothing was changed on it.");
    let calls: Vec<String> = bench.calls().into_iter().filter(|c| !c.starts_with("survey")).collect();
    assert_eq!(calls, ["inspect"], "nothing changed, and no restart");
}

#[tokio::test]
pub(super) async fn the_admin_password_outlives_a_rollback_to_before_the_adoption() {
    let (engine, _bench, id) = a_factory_gs1900(true).await;
    let job = engine.adopt(&id, None, false).await.unwrap();
    assert_eq!(ended(&engine, &job.id).await.status.state, JobState::Done);
    let kept = engine.store().state().unwrap().adopted.clone();
    let state = adoption::kept_from(State::default(), &engine.store().state().unwrap());
    assert_eq!(state.adopted, kept);
}

/// A synthetic SSH-managed AP driver with NO SNMP, NO switch ports, a non-empty factory password
/// owned by the driver, an SSH host-key pin, and declared `WifiCapabilities`. Proves the core fits
/// an AP like the Zyxel NWA50AX PRO without any special cases or SNMP reader.
struct SshApState {
    host_key: Mutex<String>,
    password: Mutex<String>,
    steps_run: Mutex<Vec<String>>,
    engine: OnceLock<std::sync::Weak<Engine>>,
}

struct SshApDriver(Arc<SshApState>);

const SSH_AP_MAC: &str = "02:00:00:00:00:66";
const SSH_AP_IP: std::net::Ipv4Addr = std::net::Ipv4Addr::new(127, 0, 9, 66);
const SSH_AP_FACTORY_PW: &str = "1234";

#[async_trait::async_trait]
impl Driver for SshApDriver {
    fn manifest(&self) -> DriverManifest {
        let mut ap = ModelSpec::confirmed(ModelPattern::exact("Example SSH AP"), DeviceKind::AccessPoint, &["7.00"]);
        ap.steps = vec![
            StepSpec::inspect("inspect", "Check settings"),
            StepSpec::configure("password", "Set admin password"),
            StepSpec::configure("management", "Move to management network"),
            StepSpec::commit("save", "Save settings"),
        ];
        ap.wifi = Some(WifiCapabilities {
            group_vlans: FeatureSupport::Unsupported,
            fast_handover: FeatureSupport::Unsupported,
            restores_hand_edits: false,
            reads_clients: false,
        });
        DriverManifest {
            admin_user: Some("admin".into()),
            probes_lan: true,
            requires_pin: true,
            ..DriverManifest::new("example-ssh-ap", vec![ap])
        }
    }

    async fn recognise(&self, reach: &adoption::Reach) -> Result<Recognised, String> {
        if reach.at != SSH_AP_IP {
            return Err("not our AP".into());
        }
        Ok(Recognised {
            model: "Example SSH AP".into(),
            kind: DeviceKind::AccessPoint,
            pin: Some(self.0.host_key.lock().unwrap().clone()),
            name_prefix: Some("Example AP".into()),
        })
    }

    async fn read(&self, reach: &adoption::Reach, creds: &Credentials) -> DriverRead {
        let host_key = self.0.host_key.lock().unwrap().clone();
        if reach.pin.as_deref().is_some_and(|p| p != host_key) {
            return DriverRead { reading: None, survey: None, auth: ReadAuth::OtherPin };
        }
        let current_pw = self.0.password.lock().unwrap().clone();
        if let Some(own_pw) = creds.admin_password.as_deref() {
            if own_pw == current_pw {
                return DriverRead { reading: None, survey: None, auth: ReadAuth::Own };
            }
            return DriverRead { reading: None, survey: None, auth: ReadAuth::Refused("wrong password".into()) };
        }
        if current_pw == SSH_AP_FACTORY_PW {
            return DriverRead {
                reading: None,
                survey: Some(Survey { firmware: Some("7.00".into()), deferred: false, fresh: Ok(()) }),
                auth: ReadAuth::Factory,
            };
        }
        DriverRead { reading: None, survey: None, auth: ReadAuth::Refused("factory password changed".into()) }
    }

    async fn check(&self, reach: &adoption::Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        let host_key = self.0.host_key.lock().unwrap().clone();
        if reach.pin.as_deref() != Some(host_key.as_str()) {
            return Err(DriverCheckFailure {
                reason: DriverCheckReason::Pin,
                why: "It shows another identity key than the device that was adopted: replaced or reset?".into(),
            });
        }
        let current_pw = self.0.password.lock().unwrap().clone();
        if creds.admin_password.as_deref() == Some(current_pw.as_str()) {
            Ok(())
        } else {
            Err(DriverCheckFailure { reason: DriverCheckReason::Password, why: "password refused".into() })
        }
    }

    async fn session(&self, _reach: &adoption::Reach) -> Box<dyn Session> {
        Box::new(SshApSession { state: self.0.clone(), pinned: self.0.host_key.lock().unwrap().clone() })
    }
}

struct SshApSession {
    state: Arc<SshApState>,
    pinned: String,
}

#[async_trait::async_trait]
impl Session for SshApSession {
    async fn run_step(
        &mut self,
        step: &str,
        plan: &AdoptionPlan,
        _at: std::net::Ipv4Addr,
    ) -> Result<StepOutcome, Failure> {
        self.state.steps_run.lock().unwrap().push(step.into());
        match step {
            "inspect" => Ok(StepOutcome::default()),
            "password" => {
                *self.state.password.lock().unwrap() = plan.admin_password.clone();
                Ok(StepOutcome { password_set: true, ..StepOutcome::default() })
            }
            "management" => {
                if let Some(engine) = self.state.engine.get().and_then(|e| e.upgrade()) {
                    let vlan = plan.infrastructure_vlan;
                    tokio::spawn(async move {
                        let at =
                            wrenway_hal::Presence::online(SSH_AP_MAC, Some(SSH_AP_IP.to_string())).on_vlan(Some(vlan));
                        let _ = engine.observed(wrenway_hal::Observation::presence(at)).await;
                    });
                }
                Ok(StepOutcome::default())
            }
            "save" => Ok(StepOutcome::default()),
            other => Err(Failure::new(format!("unexpected step {other}"))),
        }
    }

    async fn answers(&mut self, at: std::net::Ipv4Addr, plan: &AdoptionPlan) -> bool {
        at == SSH_AP_IP && *self.state.password.lock().unwrap() == plan.admin_password
    }

    async fn undo(&mut self, _at: std::net::Ipv4Addr) -> bool {
        true
    }

    fn pinned(&self) -> Option<String> {
        Some(self.pinned.clone())
    }
}

#[tokio::test]
pub(super) async fn an_ssh_ap_with_no_snmp_or_switch_ports_discovers_adopts_checks_and_exposes_capabilities() {
    let ap = Arc::new(SshApState {
        host_key: Mutex::new("ssh-ed25519-sha256:aaa".into()),
        password: Mutex::new(SSH_AP_FACTORY_PW.into()),
        steps_run: Mutex::new(Vec::new()),
        engine: OnceLock::new(),
    });
    // No SNMP reader configured at all.
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    engine.adopts_with(Arc::new(
        Registry::new().with_driver(Arc::new(SshApDriver(ap.clone()))).with_reached_within(Duration::from_secs(2)),
    ));
    let _ = ap.engine.set(Arc::downgrade(&engine));
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.observed(online_at(SSH_AP_MAC, &SSH_AP_IP.to_string())).await.unwrap();
    engine.asked_all().await;
    engine.observed(super::wiring::heard(&[(SSH_AP_MAC, 2)])).await.unwrap();
    engine.read_infrastructure().await.unwrap();

    let items = found_items(&engine);
    assert_eq!(items.len(), 1, "discovered via LAN probe without SNMP");
    let id = items[0].id.clone();
    let adoption = adoption_of(&engine, &id).expect("offered");
    assert_eq!(adoption.state, AdoptionState::Offered);

    let job = engine.adopt(&id, None, false).await.unwrap();
    assert_eq!(
        job.status.steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["way_up", "inspect", "password", "management", "reached", "save"],
        "only the AP's declared steps plus core way_up and reached — no VLAN/port/SNMP steps"
    );
    let job = ended(&engine, &job.id).await;
    assert_eq!(job.status.state, JobState::Done, "{:?}", job.status.error);
    assert_eq!(*ap.steps_run.lock().unwrap(), ["inspect", "password", "management", "save"]);

    // Pin saved in state, and check passes.
    let saved = engine.store().state().unwrap().adopted[SSH_AP_MAC].clone();
    assert_eq!(saved.pin.as_deref(), Some("ssh-ed25519-sha256:aaa"));
    assert_eq!(engine.infrastructure_item(&id).unwrap().status.check, Some(Check::Passed));

    // Activate: RadioStatus immediately reflects declared WifiCapabilities (unsupported group_vlans/fast_handover).
    {
        let mut store = engine.store();
        let mut state = store.state().unwrap();
        state.activated = true;
        state.wifi = Some(WifiSpec {
            name: "Home".into(),
            password: "long enough password".into(),
            country: None,
            on_screen: true,
        });
        store.save_state(&state).unwrap();
    }
    let radio = adoption_of(&engine, &id).unwrap().radio.expect("radio status after activate");
    assert_eq!(radio.group_vlans, Some(false));
    assert_eq!(radio.fast_handover, Some(false));
    let caps = radio.capabilities.expect("capabilities");
    assert_eq!(caps.group_vlans, WifiFeatureSupport::Unsupported);
    assert_eq!(caps.fast_handover, WifiFeatureSupport::Unsupported);
    assert!(!caps.restores_hand_edits);
    assert!(!caps.reads_clients);

    // Rotate SSH host key: check fails with CheckReason::Pin and non-certificate wording.
    *ap.host_key.lock().unwrap() = "ssh-ed25519-sha256:bbb".into();
    let checked = engine.check(&id).await.unwrap();
    assert_eq!(checked.status.check, Some(Check::Failed));
    let failure = checked.status.check_failure.expect("pin failure");
    assert_eq!(failure.reason, CheckReason::Pin);
    assert!(!failure.why.to_ascii_lowercase().contains("certificate"), "{}", failure.why);
    // Read as one never adopted from then on (#314), what was kept for it still in the state.
    assert!(engine.adoptions().shut_out.get(SSH_AP_MAC) == Some(&ShutOut::OtherKey));
    assert_eq!(engine.store().state().unwrap().adopted[SSH_AP_MAC], saved);
    assert!(adoption_of(&engine, &id).unwrap().radio.is_none(), "its Wi-Fi is set no more");
}

/// The same access point, whose Wi-Fi puts each device on its group's VLAN by the list the router
/// hands it (#434), as an OpenWrt with its factory packages does: every Wi-Fi it was set to, the
/// stations it was last told to take off, as one that asks RADIUS does, and whether a hand changed
/// it since the last.
struct ListApDriver {
    ap: SshApDriver,
    set_to: Mutex<Vec<adoption::HouseholdWifi>>,
    take_off: Mutex<Vec<String>>,
    by_hand: std::sync::atomic::AtomicBool,
}

#[async_trait::async_trait]
impl Driver for ListApDriver {
    fn manifest(&self) -> DriverManifest {
        let mut manifest = self.ap.manifest();
        manifest.models[0].wifi = Some(WifiCapabilities {
            group_vlans: FeatureSupport::Supported,
            fast_handover: FeatureSupport::Supported,
            restores_hand_edits: true,
            reads_clients: false,
        });
        manifest
    }

    async fn recognise(&self, reach: &adoption::Reach) -> Result<Recognised, String> {
        self.ap.recognise(reach).await
    }

    async fn read(&self, reach: &adoption::Reach, creds: &Credentials) -> DriverRead {
        self.ap.read(reach, creds).await
    }

    async fn check(&self, reach: &adoption::Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        self.ap.check(reach, creds).await
    }

    async fn session(&self, reach: &adoption::Reach) -> Box<dyn Session> {
        self.ap.session(reach).await
    }

    async fn configure_wifi(
        &self,
        _reach: &adoption::Reach,
        _password: &str,
        house: &adoption::HouseholdWifi,
    ) -> Result<Option<adoption::WifiApplied>, Failure> {
        let mut set_to = self.set_to.lock().unwrap();
        *self.take_off.lock().unwrap() = house.moved_stations.iter().map(|s| s.hardware_address.clone()).collect();
        let house = adoption::HouseholdWifi { moved_stations: vec![], ..house.clone() };
        let changed = self.by_hand.swap(false, std::sync::atomic::Ordering::SeqCst) || set_to.last() != Some(&house);
        if changed {
            set_to.push(house);
        }
        Ok(Some(adoption::WifiApplied { changed, group_vlans: true, fast_handover: true }))
    }
}

/// An activated engine with that access point adopted, household Wi-Fi, and the tablet in Untrusted.
async fn with_an_ap_by_the_list() -> (Arc<Engine>, Arc<ListApDriver>, InfrastructureId) {
    let ap = Arc::new(SshApState {
        host_key: Mutex::new("ssh-ed25519-sha256:aaa".into()),
        password: Mutex::new(SSH_AP_FACTORY_PW.into()),
        steps_run: Mutex::new(Vec::new()),
        engine: OnceLock::new(),
    });
    let driver = Arc::new(ListApDriver {
        ap: SshApDriver(ap.clone()),
        set_to: Mutex::default(),
        take_off: Mutex::default(),
        by_hand: Default::default(),
    });
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    engine
        .adopts_with(Arc::new(Registry::new().with_driver(driver.clone()).with_reached_within(Duration::from_secs(2))));
    let _ = ap.engine.set(Arc::downgrade(&engine));
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.observed(online_at(SSH_AP_MAC, &SSH_AP_IP.to_string())).await.unwrap();
    engine.asked_all().await;
    engine.observed(super::wiring::heard(&[(SSH_AP_MAC, 2)])).await.unwrap();
    engine.read_infrastructure().await.unwrap();
    let id = found_items(&engine)[0].id.clone();
    let job = engine.adopt(&id, None, false).await.unwrap();
    assert_eq!(ended(&engine, &job.id).await.status.state, JobState::Done);
    engine.activate(root()).await.unwrap();
    engine.observed(lease(TABLET, "tablet")).await.unwrap();
    {
        let mut store = engine.store();
        let mut state = store.state().unwrap();
        state.wifi = Some(WifiSpec {
            name: "Example Home".into(),
            password: "long enough password".into(),
            country: None,
            on_screen: true,
        });
        store.save_state(&state).unwrap();
    }
    (engine, driver, id)
}

#[tokio::test]
pub(super) async fn an_adopted_ap_is_handed_each_devices_vlan_again_when_one_moves_and_only_a_hand_edit_is_restored() {
    let (engine, driver, id) = with_an_ap_by_the_list().await;
    let vlan = |id: GroupId| engine.store().state().unwrap().groups[&id].vlan.unwrap();
    let (home, untrusted) = (vlan(GroupId::home()), vlan(GroupId::untrusted()));
    let tablets =
        |house: &adoption::HouseholdWifi| house.stations.iter().find(|s| s.hardware_address == TABLET).map(|s| s.vlan);
    let radio = || adoption_of(&engine, &id).unwrap().radio.unwrap();

    engine.sync_wifi().await.unwrap();
    let first = driver.set_to.lock().unwrap().last().cloned().unwrap();
    assert_eq!((tablets(&first), first.default_vlan), (Some(untrusted), Some(untrusted)));
    assert_eq!((radio().current, radio().group_vlans), (true, Some(true)));

    let tablet = engine.devices().unwrap().into_iter().find(|d| d.spec.name == "tablet").unwrap().id;
    engine.update_device(&tablet, &move_to(GroupId::home()), root(), None).await.unwrap();
    engine.sync_wifi().await.unwrap();
    assert_eq!(tablets(driver.set_to.lock().unwrap().last().unwrap()), Some(home));
    assert!(!radio().restored, "the router's own change");

    driver.by_hand.store(true, std::sync::atomic::Ordering::SeqCst);
    engine.sync_wifi().await.unwrap();
    assert!(radio().restored, "somebody else's");

    // A device that connects on it is no evidence against it: it never asks RADIUS.
    let at = "2030-01-01T00:00:00Z".parse().unwrap();
    engine.store().record_connected_unasked(&id, at).unwrap();
    assert!(engine.anomalies().unwrap().is_empty());
}

/// An adopted access point that shows another host key at a reading (#314), as one reset to another
/// key or replaced: never signed in to with the password kept for it, which stays in the state, it is
/// read as one never adopted, offered again, and adopted again under its new key.
#[tokio::test]
pub(super) async fn an_adopted_ap_that_shows_another_host_key_is_offered_again_and_adopted_under_the_new_one() {
    let ap = Arc::new(SshApState {
        host_key: Mutex::new("ssh-ed25519-sha256:aaa".into()),
        password: Mutex::new(SSH_AP_FACTORY_PW.into()),
        steps_run: Mutex::new(Vec::new()),
        engine: OnceLock::new(),
    });
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    engine.adopts_with(Arc::new(
        Registry::new().with_driver(Arc::new(SshApDriver(ap.clone()))).with_reached_within(Duration::from_secs(2)),
    ));
    let _ = ap.engine.set(Arc::downgrade(&engine));
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.observed(online_at(SSH_AP_MAC, &SSH_AP_IP.to_string())).await.unwrap();
    engine.asked_all().await;
    engine.observed(super::wiring::heard(&[(SSH_AP_MAC, 2)])).await.unwrap();
    engine.read_infrastructure().await.unwrap();
    let id = found_items(&engine)[0].id.clone();
    let job = engine.adopt(&id, None, false).await.unwrap();
    assert_eq!(ended(&engine, &job.id).await.status.state, JobState::Done);
    let kept = engine.store().state().unwrap().adopted[SSH_AP_MAC].clone();
    assert_eq!(kept.pin.as_deref(), Some("ssh-ed25519-sha256:aaa"));

    // Reset to its factory settings and another host key.
    *ap.host_key.lock().unwrap() = "ssh-ed25519-sha256:bbb".into();
    *ap.password.lock().unwrap() = SSH_AP_FACTORY_PW.into();
    engine.read_infrastructure().await.unwrap();
    assert!(engine.adoptions().shut_out.get(SSH_AP_MAC) == Some(&ShutOut::OtherKey));
    // Asked again what it is, and read as one never adopted.
    engine.asked_all().await;
    engine.read_infrastructure().await.unwrap();
    let adoption = adoption_of(&engine, &id).expect("offered");
    assert_eq!((adoption.state, adoption.why.as_deref()), (AdoptionState::Offered, Some("Adopt it again.")));
    assert_eq!(engine.store().state().unwrap().adopted[SSH_AP_MAC], kept, "kept until it is adopted again");

    let job = engine.adopt(&id, None, false).await.unwrap();
    let job = ended(&engine, &job.id).await;
    assert_eq!(job.status.state, JobState::Done, "{:?}", job.status.error);
    let adopted = engine.store().state().unwrap().adopted[SSH_AP_MAC].clone();
    assert_eq!(adopted.pin.as_deref(), Some("ssh-ed25519-sha256:bbb"), "its new key pinned");
    assert_ne!(adopted.admin_password, kept.admin_password);
    assert!(engine.adoptions().shut_out.is_empty());
    engine.read_infrastructure().await.unwrap();
    assert_eq!(adoption_of(&engine, &id).unwrap().state, AdoptionState::Adopted);
}

/// An access point at its factory settings that hands out addresses on the box's port 2 (#318):
/// found, trusted and adopted as on the box's own LAN, the warning on it meanwhile and Activate
/// refused; adopted, its DHCP is off, the HAL hears no offer from it any more, and Activate goes
/// through.
#[tokio::test]
pub(super) async fn an_access_point_handing_out_addresses_before_activate_is_found_and_adopted_and_activate_waits_for_it()
 {
    let ap = Arc::new(SshApState {
        host_key: Mutex::new("ssh-ed25519-sha256:aaa".into()),
        password: Mutex::new(SSH_AP_FACTORY_PW.into()),
        steps_run: Mutex::new(Vec::new()),
        engine: OnceLock::new(),
    });
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    engine.adopts_with(Arc::new(
        Registry::new().with_driver(Arc::new(SshApDriver(ap.clone()))).with_reached_within(Duration::from_secs(2)),
    ));
    let _ = ap.engine.set(Arc::downgrade(&engine));
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    listened_on_every_port(&engine).await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    let mut serving = upstream(2, 1, None, false);
    serving.upstream.as_mut().unwrap().lease.as_mut().unwrap().server_hardware_address = Some(SSH_AP_MAC.into());
    engine.observed(serving).await.unwrap();
    engine.observed(online_at(SSH_AP_MAC, &SSH_AP_IP.to_string())).await.unwrap();
    engine.asked_all().await;
    engine.observed(super::wiring::heard(&[(SSH_AP_MAC, 2)])).await.unwrap();
    engine.read_infrastructure().await.unwrap();

    let id = found_items(&engine)[0].id.clone();
    let item = engine.infrastructure_item(&id).unwrap();
    assert!(item.status.dhcp_server, "the warning is on it");
    assert!(item.status.adoptable, "adopted as on the box's own LAN");
    let refused = activate::refusal(engine.activate(activate::root_on_the_web()).await);
    assert_eq!(refused.code(), "dhcp_server_on_the_lan");
    assert!(refused.message().starts_with(&format!("{} hands out addresses", item.spec.name)), "{}", refused.message());
    let job = engine.adopt(&id, None, false).await.unwrap();
    assert_eq!(ended(&engine, &job.id).await.status.state, JobState::Done);

    // Adopted, its DHCP is off: no offer from it for a while.
    engine.observed(quiet(2)).await.unwrap();
    assert!(!engine.infrastructure_item(&id).unwrap().status.dhcp_server);
    assert!(engine.activate(activate::root_on_the_web()).await.is_ok());
}

#[tokio::test]
pub(super) async fn a_device_the_open_door_lets_in_is_taken_off_the_ap_only_when_it_joined_on_another_vlan() {
    let (engine, driver, _) = with_an_ap_by_the_list().await;
    let state = engine.store().state().unwrap();
    let address_in = |id: GroupId| {
        std::net::Ipv4Addr::from_bits(state.groups[&id].subnet.unwrap().network.to_bits() + 20).to_string()
    };
    let taken_off = || driver.take_off.lock().unwrap().clone();
    let spec = crate::resources::OpenDoorSpec { group: GroupId::visitors() };
    engine.open_the_door(&spec, activate::root_on_the_web()).await.unwrap();

    // Its access point asked RADIUS, so it has the group's address already.
    let (phone, late) = ("02:00:00:00:00:51", "02:00:00:00:00:52");
    let joined = door::just_granted(merge::leased(phone, "phone", &address_in(GroupId::visitors())));
    engine.observed(joined).await.unwrap();
    engine.sync_wifi().await.unwrap();
    assert_eq!(engine.open_door().unwrap().status.let_in.len(), 1);
    assert_eq!(taken_off(), Vec::<String>::new());

    let joined = door::just_granted(merge::leased(late, "late-phone", &address_in(GroupId::untrusted())));
    engine.observed(joined).await.unwrap();
    engine.sync_wifi().await.unwrap();
    assert_eq!(engine.open_door().unwrap().status.let_in.len(), 2);
    assert_eq!(taken_off(), [late], "it joined in Untrusted, so it has to join again");
}
