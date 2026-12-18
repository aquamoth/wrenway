//! Adoption in the engine (#205, ADR 0005): `POST /infrastructure/{id}/adopt` starts a job that
//! sets a factory-fresh switch up step by step through its model's driver ([`crate::adoption`]),
//! each step read back before the next, and saves it on the switch only once the router reaches it
//! on the Infrastructure VLAN.
//!
//! It is its own confirm, rather than a revision in the confirm window: nothing of it is the
//! router's own configuration but the admin password it keeps, and reverting router revisions
//! can't undo a switch. Each driver knows how to recover from a failed step. A switch that
//! saves every change can still need its new password after a later step fails.

use std::time::Duration;

use super::*;
use crate::{
    adoption::{
        Adoptions, Catalog, Driver, DriverManifest, FactoryProbe, Failure, ModelSpec, Reach, Registry, http::Connector,
    },
    resources::{AdoptionState, AdoptionStep},
};

/// Empty catalog used when no adoption drivers are registered (e.g., unit tests without drivers).
static EMPTY_CATALOG: Catalog = Catalog::empty();

/// How often the router looks whether an adopted switch answers on the Infrastructure VLAN yet.
const REACHED_POLL: Duration = Duration::from_millis(500);

/// What an adoption sets a switch up as, from the plan as it is when the adoption starts.
struct Target {
    /// Lowercase.
    hardware_address: String,
    /// The switch's address when it started: on the LAN, or the factory address it sits at (#213).
    address: std::net::Ipv4Addr,
    /// If it sits at a factory address, the address and port reached through the HAL's relay to it
    /// alone.
    factory: Option<FactoryProbe>,
    /// The certificate or host key it showed when it was found there, pinned for the adoption (#218).
    pin: Option<String>,
    own: String,
    station: std::net::Ipv4Addr,
    infrastructure_vlan: u16,
    vlans: Vec<u16>,
    roles: BTreeMap<u32, crate::resources::PortRole>,
}

impl Engine {
    /// From now on the engine can adopt the models whose drivers `drivers` holds: the compiled-in
    /// drivers on the appliance, or a test's fakes. Only the first naming counts.
    pub fn adopts_with(&self, drivers: Arc<Registry>) {
        let _ = self.drivers.set(drivers);
    }

    /// The catalog of model profiles declared by all registered drivers, or an empty catalog when
    /// no drivers are registered.
    pub(super) fn catalog(&self) -> &Catalog {
        self.drivers.get().map_or(&EMPTY_CATALOG, |drivers| drivers.catalog())
    }

    pub(super) fn adoptions(&self) -> MutexGuard<'_, Adoptions> {
        lock(&self.adoptions)
    }

    /// The driver for `model`, if a registered driver handles it.
    pub(super) fn driver_for(&self, model: Option<&str>) -> Option<(&DriverManifest, &ModelSpec, Arc<dyn Driver>)> {
        self.drivers.get()?.driver_for(model)
    }

    /// The driver for `model` of `kind`, if a registered driver handles it.
    pub(super) fn driver_for_kind(
        &self,
        kind: state::InfrastructureKind,
        model: Option<&str>,
    ) -> Option<(&DriverManifest, &ModelSpec, Arc<dyn Driver>)> {
        let kind = crate::adoption::to_device_kind(kind)?;
        self.drivers.get()?.driver_for_kind(kind, model)
    }

    /// Starts adopting switch `id` (#205): a job (`kind` `adopt`) that runs on by itself, step by
    /// step ([`AdoptionStep`]). Refused for one that doesn't exist (404), one that waits while the
    /// router finds where it, or another on its box port, is cabled (422 `placing`), one farther from
    /// the router than a switch not adopted or set up yet, naming that one (422 `out_of_order`, #221),
    /// one not offered for adoption, with why (422 `not_adoptable`), while no HAL is connected (422 `no_hal`), and while
    /// another adoption runs (409 `adopting`).
    pub async fn adopt(self: &Arc<Self>, id: &InfrastructureId, by: Option<Author>) -> Result<Job, Error> {
        let item = self.infrastructure_item(id)?;
        let not_adoptable = |why: &str| Refusal::invalid("not_adoptable", why.to_string());
        match &item.status.adoption {
            Some(adoption) if adoption.state == AdoptionState::Offered => {}
            Some(adoption) if adoption.state == AdoptionState::Adopting => {
                return Err(Refusal::conflict("adopting", "It is being adopted already.").into());
            }
            // Nearest the router first, once everything on its box port is placed (#221).
            Some(adoption) if adoption.state == AdoptionState::Placing => {
                let why = adoption.why.clone().unwrap_or_default();
                return Err(Refusal::invalid("placing", why).into());
            }
            Some(adoption) if adoption.state == AdoptionState::AfterAnother => {
                let why = adoption.why.clone().unwrap_or_default();
                return Err(Refusal::invalid("out_of_order", why).into());
            }
            Some(adoption) => {
                return Err(not_adoptable(adoption.why.as_deref().unwrap_or("It isn't offered for adoption.")).into());
            }
            None => {
                return Err(not_adoptable(
                    "Only a trusted switch reached by cable, of a model the router adopts and at its factory settings, \
                     can be adopted.",
                )
                .into());
            }
        }
        let (manifest, _, driver) = self
            .driver_for_kind(item.spec.kind, item.status.model.as_deref())
            .ok_or_else(|| not_adoptable("The router has no driver for its model."))?;
        let password_max_length = manifest.password_max_length;
        let conn = self.connection.lock().await;
        conn.hal.as_ref().ok_or_else(|| no_hal("it can't adopt a switch"))?;
        let at = self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now());
        let at = at.ok_or_else(|| no_hal("it can't adopt a switch"))?.timestamp();
        let target = self.target(&item)?;
        let before = self.shown()?;
        let job = {
            let mut adoptions = self.adoptions();
            if let Some((other, _)) = &adoptions.running {
                return Err(Refusal::conflict(
                    "adopting",
                    format!("The router is adopting switch {other} already: one at a time."),
                )
                .into());
            }
            let mut job = self.held_jobs().start(JobKind::Adopt, AdoptionStep::ALL.len() as u32, by, at);
            adoptions.running = Some((id.clone(), job.id.clone()));
            adoptions.surveys.remove(id);
            adoptions.ended.remove(id);
            job.status.item = Some(id.clone());
            job
        };
        self.change_job(&job.id, |status| {
            status.item = Some(id.clone());
            false
        });
        tracing::warn!("adopting switch {id} at {}: the router sets it up itself", target.address);
        self.announce(Changed::Job(job.clone()));
        self.announce_all(before.changes(self.shown()?));
        drop(conn);
        tokio::spawn(self.clone().run_adoption(job.id.clone(), id.clone(), driver, password_max_length, target));
        Ok(job)
    }

    /// What adopting `item` sets it up as: the plan's VLANs and its ports by role, the router's
    /// community, the Infrastructure VLAN.
    fn target(&self, item: &Infrastructure) -> Result<Target, Error> {
        let not = |why: &str| Refusal::invalid("not_adoptable", why.to_string());
        let state = self.store().state()?;
        let own = state.snmp_community.clone().ok_or_else(|| not("The router has no SNMP community yet."))?;
        let setup = item.status.hand_setup.as_ref().ok_or_else(|| not("Its setup isn't worked out yet."))?;
        let infrastructure_vlan =
            setup.infrastructure_vlan.ok_or_else(|| not("The Infrastructure network has no VLAN yet."))?;
        let roles: BTreeMap<u32, crate::resources::PortRole> =
            item.status.ports.iter().filter_map(|p| Some((p.port, p.role?))).collect();
        let provisional_offer =
            self.catalog().lookup(item.status.model.as_deref()).is_some_and(|(m, _)| m.provisional_offer);
        if roles.is_empty() && !provisional_offer {
            return Err(not("Its ports' roles aren't known yet: its way up to the router isn't known.").into());
        }
        let hardware_address = item
            .status
            .hardware_address
            .as_deref()
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| not("Its hardware address isn't known."))?;
        // One found at a factory address (#213) is reached there, through the HAL's relay to it.
        let (factory, pin) = {
            let adoptions = self.adoptions();
            (adoptions.at_factory.get(&hardware_address).copied(), adoptions.pins.get(&hardware_address).cloned())
        };
        let address = match factory {
            Some(probe) => probe.address,
            None => item
                .status
                .ip_address
                .as_deref()
                .and_then(|a| a.parse().ok())
                .ok_or_else(|| not("Its address isn't known."))?,
        };
        Ok(Target {
            hardware_address,
            address,
            factory,
            pin,
            own,
            station: state
                .infrastructure_network
                .ok_or_else(|| not("The Infrastructure network has no subnet yet."))?
                .subnet
                .address(),
            infrastructure_vlan,
            vlans: setup.vlans.clone(),
            roles,
        })
    }

    /// Stop at the first failed step. Each driver reports whether it can undo its
    /// changes or needs the owner to restore factory settings.
    async fn run_adoption(
        self: Arc<Self>,
        job: JobId,
        id: InfrastructureId,
        driver: Arc<dyn Driver>,
        password_max_length: Option<usize>,
        mut target: Target,
    ) {
        // At a factory address, through the HAL's relay to it alone; at its lease, once it moved,
        // directly; the certificate it showed when it was found pinned throughout.
        let (connector, mut unrelayed) = match target.factory {
            Some(probe) => match self.relay_to(&target.hardware_address, probe.address, probe.port).await {
                Ok(connector) => (connector, None),
                Err(why) => (Connector::direct(), Some(Failure::new(format!("it can't be reached: {why}")))),
            },
            None => (Connector::direct(), None),
        };
        let reach = Reach { at: target.address, connector, pin: target.pin.clone() };
        let mut session = driver.session(&reach).await;
        let mut password = None;
        let mut at = target.address;
        let mut failed = None;
        for step in AdoptionStep::ALL {
            self.change_job(&job, |status| {
                status.step = Some(step);
                true
            });
            tracing::info!("adopting switch {id}: {}", lowered(step.doing()));
            let done = match step {
                AdoptionStep::WayUp => match unrelayed.take() {
                    Some(failure) => Err(failure),
                    None => self.way_up(&id),
                },
                AdoptionStep::Inspect => self.inspect(&id, &mut target, session.as_mut()).await,
                AdoptionStep::Vlans => {
                    let named: Vec<(u16, String)> = target
                        .vlans
                        .iter()
                        .map(|v| (*v, crate::adoption::vlan_name(*v, target.infrastructure_vlan)))
                        .collect();
                    session.vlans(&named).await
                }
                AdoptionStep::Ports => {
                    let roles: BTreeMap<u32, wrenway_adoption::PortRole> =
                        target.roles.iter().map(|(&port, &role)| (port, crate::adoption::to_port_role(role))).collect();
                    session.ports(&roles, &target.vlans).await
                }
                AdoptionStep::Password => {
                    let picked = crate::adoption::admin_password_for(password_max_length, crate::random::below);
                    let set = session.admin_password(&picked).await;
                    if set.is_ok() {
                        password = Some(picked);
                    }
                    set
                }
                AdoptionStep::Snmp => session.community(&target.own).await,
                AdoptionStep::Management => session.management(target.infrastructure_vlan).await,
                AdoptionStep::Reached => match self.reached(&id, &target, session.as_mut()).await {
                    Ok(now) => {
                        at = now;
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
                AdoptionStep::Save => match session.save(at).await {
                    Ok(()) => self.keep_password(
                        &target.hardware_address,
                        password.as_deref().unwrap_or_default(),
                        session.pinned(),
                    ),
                    Err(e) => Err(e),
                },
            };
            if let Err(why) = done {
                failed = Some((step, why));
                break;
            }
            self.change_job(&job, |status| {
                status.progress.done = step.number();
                true
            });
        }
        let error = match failed {
            None => {
                tracing::warn!(
                    "switch {id} is adopted: set up and saved, managed on VLAN {}",
                    target.infrastructure_vlan
                );
                None
            }
            Some((step, why)) => {
                tracing::warn!("adopting switch {id} failed at \"{}\": {why}", lowered(step.doing()));
                // Nothing to undo before its first change.
                let undone = !step.changes_the_switch() || session.undo(at).await;
                let back = if step.changes_the_switch() {
                    session.recovery(undone)
                } else {
                    "Nothing was changed on it.".to_string()
                };
                Some(format!("{} failed: {why}. {back}", step.doing()))
            }
        };
        session.close().await;
        let before = self.shown();
        {
            let mut adoptions = self.adoptions();
            adoptions.running = None;
            adoptions.ended.insert(id.clone(), (job.clone(), error.clone()));
            if error.is_none() {
                adoptions.recovery.remove(&id);
                // It left its factory address, and its certificate is kept with it now.
                adoptions.at_factory.remove(&target.hardware_address);
                adoptions.pins.remove(&target.hardware_address);
            } else if session.password_persists()
                && let Some(admin_password) = password
            {
                let credentials = state::AdoptedSwitch { admin_password, certificate: session.pinned() };
                adoptions.recovery.insert(id.clone(), Arc::new(credentials));
            }
        }
        self.change_job(&job, |status| {
            status.state = if error.is_some() { JobState::Failed } else { JobState::Done };
            status.error = error.clone();
            true
        });
        if let (Ok(before), Ok(now)) = (before, self.shown()) {
            self.announce_all(before.changes(now));
        }
        if error.is_none() {
            // Its check confirms what the router set, as it would a hand setup.
            if let Err(e) = self.check(&id).await {
                tracing::warn!("switch {id} couldn't be checked after its adoption: {e}");
            }
        }
        self.wifi_changed.notify_one();
        self.read_soon();
    }

    /// The GS108T has no public forwarding table. After the owner asks to adopt it, use
    /// its authenticated reading to work out the same plan as for a switch with SNMP.
    async fn inspect(
        &self,
        id: &InfrastructureId,
        target: &mut Target,
        session: &mut dyn crate::adoption::Session,
    ) -> Result<(), Failure> {
        let context = crate::adoption::Inspection {
            hardware_address: target.hardware_address.clone(),
            station: target.station,
            started: self.now().ok_or_else(|| Failure::new("the router's clock isn't available"))?.timestamp(),
        };
        let Some(reading) = session.inspect(&context).await? else { return Ok(()) };
        // A successful factory inspection proves any previous recovery password is stale.
        self.adoptions().recovery.remove(id);
        let _conn = self.connection.lock().await;
        let before = self.shown().map_err(|e| Failure::new(e.to_string()))?;
        self.readings().items.insert(id.clone(), reading);
        self.announce_all(before.changes(self.shown().map_err(|e| Failure::new(e.to_string()))?));
        let item = self.infrastructure_item(id).map_err(|e| Failure::new(e.to_string()))?;
        let next = self.target(&item).map_err(|e| Failure::new(e.to_string()))?;
        if next.address != target.address
            || next.hardware_address != target.hardware_address
            || next.factory != target.factory
            || next.vlans != target.vlans
            || next.infrastructure_vlan != target.infrastructure_vlan
            || next.station != target.station
            || next.own != target.own
            || item.spec.trusted != Some(true)
            || item.status.over_wifi
            || item.spec.black_hole == Some(true)
        {
            return Err(Failure::new("the switch or its path changed during inspection"));
        }
        self.way_up(id)?;
        target.roles = next.roles;
        if !target.roles.values().any(|r| *r == crate::resources::PortRole::Trunk)
            || target.roles.values().any(|r| *r == crate::resources::PortRole::Disabled)
        {
            return Err(Failure::new("its uplink is unknown or a port must be disabled. Check the wiring first"));
        }
        Ok(())
    }

    /// Whether the way from the router to switch `id` carries the Infrastructure VLAN: the router's
    /// own port toward it is a trunk, and every switch or access point between them passed its check.
    fn way_up(&self, id: &InfrastructureId) -> Result<(), Failure> {
        let failure = |e: Error| Failure::new(format!("the router's settings couldn't be read: {e}"));
        let (state, devices, infrastructure) = {
            let store = self.store();
            (
                store.state().map_err(|e| failure(e.into()))?,
                store.seen_devices().map_err(|e| failure(e.into()))?,
                store.seen_infrastructure().map_err(|e| failure(e.into()))?,
            )
        };
        let wiring = self.wiring_in(&state, &devices, &infrastructure);
        let checks = self.checks().clone();
        let mut at = id.clone();
        // At most as many hops as there are items.
        for _ in 0..=infrastructure.len() {
            let Some(link) = wiring.links.iter().find(|l| l.ends[1].item == at) else {
                return Err(Failure::new("its way up to the router isn't known yet"));
            };
            let up = &link.ends[0];
            if up.item == crate::wiring::appliance() {
                return match up.port {
                    Some(port) if wiring.trunks.contains(&port) => Ok(()),
                    Some(port) => Err(Failure::new(format!(
                        "the router's port {port} toward it doesn't carry the Infrastructure VLAN"
                    ))),
                    None => Err(Failure::new("the router's port toward it isn't known")),
                };
            }
            if !matches!(checks.get(&up.item), Some(Ok(()))) {
                return Err(Failure::new(format!(
                    "item {} on its way up to the router hasn't passed its check: set it up first",
                    up.item
                )));
            }
            at = up.item.clone();
        }
        Err(Failure::new("its way up to the router isn't known yet"))
    }

    /// Waits until switch `id` answers through the router on the Infrastructure VLAN: the router hears
    /// it there, and it answers the router's community at its address there. Its new address.
    async fn reached(
        &self,
        id: &InfrastructureId,
        target: &Target,
        session: &mut dyn crate::adoption::Session,
    ) -> Result<std::net::Ipv4Addr, Failure> {
        let within = self.drivers.get().map_or(Duration::from_secs(90), |d| d.reached_within());
        let deadline = tokio::time::Instant::now() + within;
        let hardware_address = target.hardware_address.to_ascii_lowercase();
        loop {
            let on_vlan = self.ports().as_ref().and_then(|p| p.answers_on.get(&hardware_address).copied())
                == Some(Some(target.infrastructure_vlan));
            let address = self.store().seen_infrastructure_item(id).ok().flatten().and_then(|s| s.address());
            if on_vlan
                && let Some(address) = address
                && session.answers(address, &target.own).await
            {
                tracing::info!("switch {id} answers at {address} on VLAN {}", target.infrastructure_vlan);
                return Ok(address);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(Failure::new(format!(
                    "it didn't answer on VLAN {} within {} seconds",
                    target.infrastructure_vlan,
                    within.as_secs()
                )));
            }
            tokio::time::sleep(REACHED_POLL).await;
        }
    }

    /// Keeps the admin password the router gave the switch at `hardware_address` (never logged), and
    /// the certificate the adoption pinned, if any (#218).
    fn keep_password(
        &self,
        hardware_address: &str,
        password: &str,
        certificate: Option<String>,
    ) -> Result<(), Failure> {
        let mut store = self.store();
        let mut state = store.state().map_err(|e| Failure::new(format!("its admin password couldn't be kept: {e}")))?;
        crate::adoption::adopt(&mut state, hardware_address, password, certificate);
        store.save_state(&state).map_err(|e| Failure::new(format!("its admin password couldn't be kept: {e}")))?;
        Ok(())
    }

    /// Takes what the reading of `id` found for adoption: with `public` and a driver, what `survey`
    /// read; with the router's own community, that it is set up already.
    pub(super) fn note_surveyed(
        &self,
        id: &InfrastructureId,
        answered: Option<crate::snmp::Community>,
        survey: Option<crate::adoption::Survey>,
    ) {
        let mut adoptions = self.adoptions();
        match (answered, survey) {
            (Some(crate::snmp::Community::Public), Some(survey)) => {
                adoptions.surveys.insert(id.clone(), survey);
                adoptions.own.remove(id);
                adoptions.silent.remove(id);
            }
            (Some(crate::snmp::Community::Own), _) => {
                adoptions.surveys.remove(id);
                adoptions.own.insert(id.clone());
                adoptions.silent.remove(id);
            }
            (None, _) => {
                adoptions.surveys.remove(id);
                adoptions.own.remove(id);
                adoptions.silent.insert(id.clone());
            }
            _ => {}
        }
    }
}

/// `text` with its first letter lowercase, to go mid-sentence: "Setting its SNMP community" as
/// "setting its SNMP community".
fn lowered(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}
