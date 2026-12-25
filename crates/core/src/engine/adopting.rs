//! Adoption in the engine (#205, ADR 0005): `POST /infrastructure/{id}/adopt` starts a job that
//! sets a factory-fresh switch or access point up step by step through its model's driver
//! ([`crate::adoption`]), running the steps the driver declares and committing only once the router
//! reaches the device on the Infrastructure network, or on the LAN for a model managed there (#291).
//!
//! It is its own confirm, rather than a revision in the confirm window: nothing of it is the
//! router's own configuration but the admin password it keeps, and reverting router revisions
//! can't undo a device. Each driver knows how to recover from a failed step. A device that
//! saves every change can still need its new password after a later step fails.
//!
//! **Try again** (#258): one that failed after it changed the device can be adopted again from where
//! it failed. The retry signs in again ("Sign in again") with the password the failed adoption set,
//! wherever the router knew the device, falling back to its factory credentials only if it was reset,
//! and then starts over. As it was left, each step that reads back as done is skipped and marked so,
//! one that can't be read back runs again only if its driver says that is safe, and the wait on the
//! Infrastructure network runs again. Where it would guess, it stops, and isn't offered again. What
//! it picks up ([`State::retries`](crate::state::State::retries)), the admin password above all, is
//! kept in the store, as an adopted device's is, so it outlives a restart of the core.

use std::time::Duration;

use super::*;
use crate::{
    adoption::{
        AdoptionPlan, Adoptions, Catalog, Driver, DriverManifest, FactoryProbe, Failure, ManagedOn, ModelSpec, Reach,
        ReadAuth, Registry, Resumed, Retry, Running, Session, StepPhase, StepSpec, WifiCapabilities, Work,
        http::Connector,
    },
    resources::{AdoptionState, JobStep},
};

/// Empty catalog used when no adoption drivers are registered (e.g., unit tests without drivers).
static EMPTY_CATALOG: Catalog = Catalog::empty();

/// How often the router looks whether an adopted device answers on the Infrastructure VLAN yet.
const REACHED_POLL: Duration = Duration::from_millis(500);

/// Core-owned step id: verify the path from the router carries the Infrastructure network.
const STEP_WAY_UP: &str = "way_up";
/// Core-owned step id, on Try again alone: sign in to it again, as the failed adoption left it.
const STEP_RESUME: &str = "resume";
/// Core-owned step id: wait until the device answers on the Infrastructure network.
const STEP_REACHED: &str = "reached";
/// Core-owned step id: an access point's first setting of the household Wi-Fi, its adoption's last
/// step once the router is activated.
const STEP_WIFI: &str = "wifi";

/// What an adoption sets a device up as, from the plan as it is when the adoption starts.
struct Target {
    /// Lowercase.
    hardware_address: String,
    /// The device's address when it started: on the LAN, or the factory address it sits at (#213).
    address: std::net::Ipv4Addr,
    /// If it sits at a factory address, the address and port reached through the HAL's relay to it
    /// alone.
    factory: Option<FactoryProbe>,
    /// Where the router hears it now, at a lease: Try again looks for it there too, after `address`,
    /// as one may have left its factory address before the next probe saw it go (#257).
    heard_at: Option<std::net::Ipv4Addr>,
    /// The identity key (TLS certificate or SSH host key) it showed when it was found, pinned for
    /// the adoption (#218).
    pin: Option<String>,
    /// The router's SNMP community, when one has been picked.
    own: Option<String>,
    station: std::net::Ipv4Addr,
    infrastructure_vlan: u16,
    /// Where its model is managed once adopted: where the router waits for it (#291).
    managed_on: ManagedOn,
    vlans: Vec<u16>,
    roles: BTreeMap<u32, crate::resources::PortRole>,
}

/// One step in the full ordered execution plan of an adoption job.
#[derive(Clone)]
enum RunStep {
    WayUp,
    /// Try again's sign-in, where the router knew the device (#258).
    Resume,
    Driver(StepSpec),
    Reached,
    /// The household Wi-Fi set on an access point of a model with these capabilities.
    Wifi(WifiCapabilities),
}

impl RunStep {
    fn id(&self) -> &str {
        match self {
            RunStep::WayUp => STEP_WAY_UP,
            RunStep::Resume => STEP_RESUME,
            RunStep::Driver(s) => &s.id,
            RunStep::Reached => STEP_REACHED,
            RunStep::Wifi(_) => STEP_WIFI,
        }
    }

    fn label(&self) -> &str {
        match self {
            RunStep::WayUp => "Check connection to router",
            RunStep::Resume => "Sign in again",
            RunStep::Driver(s) => &s.label,
            RunStep::Reached => "Wait for device on management network",
            RunStep::Wifi(_) => "Start the household Wi-Fi",
        }
    }

    fn job_step(&self) -> JobStep {
        JobStep { id: self.id().to_string(), label: self.label().to_string(), found_done: false }
    }
}

fn build_steps(driver_steps: &[StepSpec], wifi: Option<WifiCapabilities>, retry: bool) -> Vec<RunStep> {
    let mut steps = Vec::with_capacity(driver_steps.len() + 4);
    steps.push(RunStep::WayUp);
    if retry {
        steps.push(RunStep::Resume);
    }
    for step in driver_steps.iter().filter(|s| s.phase == StepPhase::Configure) {
        steps.push(RunStep::Driver(step.clone()));
    }
    steps.push(RunStep::Reached);
    for step in driver_steps.iter().filter(|s| s.phase == StepPhase::Commit) {
        steps.push(RunStep::Driver(step.clone()));
    }
    steps.extend(wifi.map(RunStep::Wifi));
    steps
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

    /// Starts adopting `id` (#205): a job (`kind` `adopt`) that runs on by itself, step by step,
    /// using the steps declared by its driver. Refused for one that doesn't exist (404), one that
    /// waits while the router finds where it, or another on its box port, is cabled (422 `placing`),
    /// one farther from the router than a device not adopted or set up yet, naming that one (422
    /// `out_of_order`, #221), an untested model or firmware without `confirm_untested: true` (422
    /// `confirm_untested`), one not offered for adoption, with why (422 `not_adoptable`), while no
    /// HAL is connected (422 `no_hal`), and while another adoption runs (409 `adopting`).
    pub async fn adopt(
        self: &Arc<Self>,
        id: &InfrastructureId,
        by: Option<Author>,
        confirm_untested: bool,
    ) -> Result<Job, Error> {
        self.adopt_with(id, by, confirm_untested, None).await
    }

    /// As [`Engine::adopt`], with the password on the device's label for a model whose driver asks
    /// for it (`DriverManifest::asks_label_password`), refused without one (422 `label_password`),
    /// and refused at once, without asking the device, when the device refused it already (422
    /// `label_password`, [`Adoptions::refused_labels`]). Handed to the driver once, never kept nor
    /// logged.
    ///
    /// An access point's adoption ends with setting the household Wi-Fi on it once the router is
    /// activated ("Start the household Wi-Fi"): it is adopted only once that runs. Before Activate,
    /// the Wi-Fi starts then.
    ///
    /// Where its last adoption failed after changing it, and Try again is offered
    /// (`status.adoption.retry`, #258), it is Try again: it picks that adoption up where it failed,
    /// without asking again for a go-ahead, nor for the password on its label, which it uses only
    /// should the device turn out reset.
    pub async fn adopt_with(
        self: &Arc<Self>,
        id: &InfrastructureId,
        by: Option<Author>,
        confirm_untested: bool,
        label_password: Option<String>,
    ) -> Result<Job, Error> {
        let item = self.infrastructure_item(id)?;
        let not_adoptable = |why: &str| Refusal::invalid("not_adoptable", why.to_string());
        let retry = item.status.adoption.as_ref().is_some_and(|a| a.retry);
        match &item.status.adoption {
            Some(_) if retry => {}
            Some(adoption) if adoption.state == AdoptionState::Offered => {
                if let Some(untested) = &adoption.untested
                    && !confirm_untested
                {
                    return Err(Refusal::invalid("confirm_untested", untested.warning.clone()).into());
                }
            }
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
                    "Only a trusted device reached by cable, of a model the router adopts and at its factory settings, \
                     can be adopted.",
                )
                .into());
            }
        }
        let (manifest, model_spec, driver) = self
            .driver_for_kind(item.spec.kind, item.status.model.as_deref())
            .ok_or_else(|| not_adoptable("The router has no driver for its model."))?;
        let password_max_length = manifest.password_max_length;
        let label_password =
            match manifest.asks_label_password {
                true if retry => label_password.filter(|p| !p.is_empty()),
                true => Some(label_password.filter(|p| !p.is_empty()).ok_or_else(|| {
                    Refusal::invalid("label_password", "Enter the password on its label.".to_string())
                })?),
                false => None,
            };
        if let Some(label) = &label_password
            && self.adoptions().label_refused(id, label)
        {
            return Err(Refusal::invalid(
                "label_password",
                "That password was already refused. Check the label.".to_string(),
            )
            .into());
        }
        let wifi = match item.spec.kind {
            crate::state::InfrastructureKind::AccessPoint => {
                let state = self.store().state()?;
                let due = state.activated && state.wifi.is_some();
                let caps = self.drivers.get().and_then(|r| r.wifi_driver(item.status.model.as_deref()));
                caps.filter(|_| due).map(|(_, caps, _)| caps.clone())
            }
            _ => None,
        };
        let run_steps = build_steps(&model_spec.steps, wifi, retry);
        let job_steps: Vec<JobStep> = run_steps.iter().map(RunStep::job_step).collect();
        let conn = self.connection.lock().await;
        conn.hal.as_ref().ok_or_else(|| no_hal("it can't adopt a device"))?;
        let at = self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now());
        let at = at.ok_or_else(|| no_hal("it can't adopt a device"))?.timestamp();
        let target = self.target(&item)?;
        // What the store keeps of the last adoption that changed it: what Try again picks up. A fresh
        // one leaves it kept until it changes the device itself, having signed in with its factory
        // credentials, which proves the password kept isn't on it (#309).
        let kept = self.store().state()?.retries.get(&target.hardware_address).cloned();
        let from = kept.clone().filter(|_| retry);
        // Signed in again with the label's password it kept, should it turn out reset (#309).
        let label_password = label_password.or_else(|| from.as_ref().and_then(|from| from.label_password.clone()));
        let before = self.shown()?;
        let job = {
            let mut adoptions = self.adoptions();
            if let Some(running) = adoptions.running.clone() {
                drop(adoptions);
                return Err(self.at_work(&running)?.into());
            }
            let mut job = self.held_jobs().start(JobKind::Adopt, job_steps.len() as u32, by, at);
            adoptions.running = Some(Running { item: id.clone(), job: job.id.clone(), what: Work::Adopts });
            adoptions.surveys.remove(id);
            adoptions.ended.remove(id);
            adoptions.firmware.remove(id);
            adoptions.upgraded.remove(id);
            job.status.item = Some(id.clone());
            job.status.steps = job_steps.clone();
            job
        };
        self.change_job(&job.id, |status| {
            status.item = Some(id.clone());
            status.steps = job_steps;
            false
        });
        tracing::warn!("adopting device {id} at {}: the router sets it up itself", target.address);
        self.announce(Changed::Job(job.clone()));
        self.announce_all(before.changes(self.shown()?));
        drop(conn);
        tokio::spawn(self.clone().run_adoption(
            job.id.clone(),
            id.clone(),
            driver,
            run_steps,
            password_max_length,
            at,
            target,
            label_password,
            from,
            kept,
        ));
        Ok(job)
    }

    /// Refused: the router works on another device, or on this one, which it does with one at a time.
    pub(super) fn at_work(&self, running: &Running) -> Result<Refusal, Error> {
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure_item(&running.item)?)
        };
        let name = seen.map(|seen| derive::infrastructure_spec(&state, &seen).name);
        let code = match running.what {
            Work::Adopts => "adopting",
            Work::Upgrades => "upgrading",
        };
        Ok(Refusal::conflict(code, running.what.wait(name.as_ref().unwrap_or(&running.item.0))))
    }

    /// What adopting `item` sets it up as: the plan's VLANs and its ports by role (if any), the
    /// router's SNMP community (if picked), and the Infrastructure network.
    fn target(&self, item: &Infrastructure) -> Result<Target, Error> {
        let not = |why: &str| Refusal::invalid("not_adoptable", why.to_string());
        let state = self.store().state()?;
        let own = state.snmp_community.clone();
        let setup = item.status.hand_setup.as_ref().ok_or_else(|| not("Its setup isn't worked out yet."))?;
        // From the state, not its steps: a model managed on the LAN has no management VLAN in them (#292).
        let network = state.infrastructure_network.ok_or_else(|| not("The Infrastructure network has no VLAN yet."))?;
        let roles: BTreeMap<u32, crate::resources::PortRole> =
            item.status.ports.iter().filter_map(|p| Some((p.port, p.role?))).collect();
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
        let heard_at = item.status.ip_address.as_deref().and_then(|a| a.parse().ok());
        let address = match factory {
            Some(probe) => probe.address,
            None => heard_at.ok_or_else(|| not("Its address isn't known."))?,
        };
        Ok(Target {
            hardware_address,
            address,
            factory,
            heard_at,
            pin,
            own,
            station: network.subnet.address(),
            infrastructure_vlan: network.vlan,
            managed_on: self.catalog().managed_on(item.status.model.as_deref()),
            vlans: setup.vlans.clone(),
            roles,
        })
    }

    /// Stop at the first failed step. Each driver reports whether it can undo its
    /// changes or needs the owner to restore factory settings.
    ///
    /// Try again (`from`, #258) signs in again first (`RunStep::Resume`). Found as the failed
    /// adoption left it, each driver step that reads back as done is skipped (`found_done`), one that
    /// can't be read back and may have run already (up to the step that failed) runs again only if it
    /// repeats safely, and the core's own steps all run again. Where it stops, it isn't offered again.
    #[expect(clippy::too_many_arguments, reason = "background adoption job context")]
    async fn run_adoption(
        self: Arc<Self>,
        job: JobId,
        id: InfrastructureId,
        driver: Arc<dyn Driver>,
        steps: Vec<RunStep>,
        password_max_length: Option<usize>,
        started: jiff::Timestamp,
        mut target: Target,
        label_password: Option<String>,
        from: Option<Retry>,
        kept: Option<Retry>,
    ) {
        // At a factory address, through the HAL's relay to it alone; at its lease, once it moved,
        // directly; the identity key it showed when it was found pinned throughout.
        let (connector, mut unrelayed) = match target.factory {
            Some(probe) => match self.relay_to(&target.hardware_address, probe.address, probe.port).await {
                Ok(connector) => (connector, None),
                Err(why) => (Connector::direct(), Some(Failure::new(format!("it can't be reached: {why}")))),
            },
            None => (Connector::direct(), None),
        };
        let reach = Reach { at: target.address, connector, pin: target.pin.clone() };
        let mut session = driver.session(&reach).await;
        // Try again signs in with the password the failed adoption set, and keeps it.
        let picked_password = from
            .as_ref()
            .map(|from| from.admin_password.clone())
            .unwrap_or_else(|| crate::adoption::admin_password_for(password_max_length, crate::random::below));
        let named_vlans: Vec<(u16, String)> =
            target.vlans.iter().map(|v| (*v, crate::adoption::vlan_name(*v, target.infrastructure_vlan))).collect();
        let port_roles: BTreeMap<u32, wrenway_adoption::PortRole> =
            target.roles.iter().map(|(&port, &role)| (port, crate::adoption::to_port_role(role))).collect();
        let mut plan = AdoptionPlan {
            hardware_address: target.hardware_address.clone(),
            station: target.station,
            infrastructure_vlan: target.infrastructure_vlan,
            vlans: named_vlans,
            port_roles,
            admin_password: picked_password,
            snmp_community: target.own.clone(),
            started,
            label_password,
        };

        let mut password_set = false;
        let mut password_persists = false;
        // Its driver put it back at its factory settings, its new password with the rest.
        let mut factory_again = false;
        // It was sent the router's password, by this adoption or the one it picks up.
        let mut password_sent = from.as_ref().is_some_and(|from| from.may_have_password);
        let mut mutated = false;
        let mut at = target.address;
        let mut failed: Option<(RunStep, Failure)> = None;
        // Try again: whether it found the device as the failed adoption left it, the last step that
        // may have run then, and whether it stopped where it would guess.
        let mut as_left = false;
        let may_have_run = from.as_ref().map(|from| steps.iter().position(|s| s.id() == from.failed_at));
        let mut stopped = false;
        // Try again found it couldn't sign in for now: what it would pick up stays as it was.
        let mut not_now = false;
        // Where it answered on the Infrastructure network, and what the router saw of it while it waited.
        let mut reached_at: Option<std::net::Ipv4Addr> = None;
        let mut last_seen: Option<String> = None;

        for (index, step) in steps.iter().enumerate() {
            self.change_job(&job, |status| {
                status.step = Some(step.id().to_string());
                status.step_label = Some(step.label().to_string());
                true
            });
            tracing::info!("adopting device {id}: {}", lowered(step.label()));
            if as_left && let RunStep::Driver(spec) = step {
                // Up to the step that failed, it may have run; one not found there, any may have.
                let ran = may_have_run.flatten().is_none_or(|failed_at| index <= failed_at);
                match found_done(session.as_mut(), spec, &plan, at, ran).await {
                    Ok(true) => {
                        tracing::info!("adopting device {id}: {} was done already", lowered(step.label()));
                        self.change_job(&job, |status| {
                            if let Some(shown) = status.steps.get_mut(index) {
                                shown.found_done = true;
                            }
                            status.progress.done = (index + 1) as u32;
                            true
                        });
                        continue;
                    }
                    Ok(false) => {}
                    Err(why) => {
                        stopped = true;
                        failed = Some((step.clone(), why));
                        break;
                    }
                }
            }
            // Before anything that may change it, the store holds what picks it up again, its
            // password above all, should the router stop in the middle of it (#309). Unkept, it
            // isn't run.
            if let RunStep::Driver(spec) = step
                && spec.sets_password
            {
                password_sent = true;
            }
            if mutated || matches!(step, RunStep::Driver(spec) if spec.mutates) {
                let record = Retry {
                    offered: true,
                    failed_at: step.id().to_string(),
                    why: format!("{} didn't finish: the router restarted.", step.label()),
                    places: places(from.as_ref(), &target, reached_at),
                    admin_password: plan.admin_password.clone(),
                    label_password: plan.label_password.clone(),
                    may_have_password: password_sent,
                    pin: session.pinned().or_else(|| target.pin.clone()).or_else(|| from.as_ref()?.pin.clone()),
                    last_seen: last_seen.clone(),
                };
                if let Err(e) = self.keep_retry(&target.hardware_address, Some(record)) {
                    failed = Some((step.clone(), Failure::new(format!("its password couldn't be kept first: {e}"))));
                    break;
                }
            }
            let done = match step {
                RunStep::WayUp => match unrelayed.take() {
                    Some(failure) => Err(failure),
                    None => self.way_up(&id),
                },
                RunStep::Resume => {
                    let from = from.as_ref().expect("Try again's steps alone sign in again");
                    match self.resume(&driver, &target, from, &plan).await {
                        Ok((resumed, place, found)) => {
                            session.close().await;
                            session = resumed;
                            (target.address, target.factory) = place;
                            at = place.0;
                            match found {
                                Resumed::AsLeft { password } => {
                                    as_left = true;
                                    mutated = true;
                                    password_set |= password;
                                    password_sent |= password;
                                    Ok(())
                                }
                                // Its saved password is gone with the rest: it starts over.
                                Resumed::Reset => {
                                    password_sent = false;
                                    Ok(())
                                }
                                Resumed::NotNow { why } => {
                                    not_now = true;
                                    Err(Failure::new(why))
                                }
                            }
                        }
                        Err(why) => {
                            stopped = true;
                            Err(why)
                        }
                    }
                }
                RunStep::Driver(spec) => {
                    if spec.mutates {
                        mutated = true;
                    }
                    match session.run_step(&spec.id, &plan, at).await {
                        Ok(outcome) => {
                            if outcome.password_set {
                                password_set = true;
                            }
                            if outcome.password_persists {
                                password_persists = true;
                            }
                            if let Some(reading) = outcome.reading {
                                self.apply_inspect_reading(&id, &mut target, &mut plan, reading).await
                            } else {
                                Ok(())
                            }
                        }
                        Err(e) => Err(e),
                    }
                }
                RunStep::Reached => match self.reached(&id, &target, &plan, session.as_mut(), &mut last_seen).await {
                    Ok(now) => {
                        at = now;
                        reached_at = Some(now);
                        Ok(())
                    }
                    Err(e) => Err(e),
                },
                RunStep::Wifi(caps) => {
                    // Its own sign-in, as every later setting of it has: the adoption's ends here.
                    session.close().await;
                    let password = if password_set { plan.admin_password.as_str() } else { "" };
                    self.start_wifi(&id, &driver, caps, password, session.pinned(), at).await
                }
            };
            if let Err(why) = done {
                failed = Some((step.clone(), why));
                break;
            }
            self.change_job(&job, |status| {
                status.progress.done = (index + 1) as u32;
                true
            });
        }

        // Keeping the password marks the device adopted. Compare from before that change so
        // clients drop the factory VLAN warnings when the router takes over its ports.
        let before = self.shown();
        if failed.is_none()
            && let Err(why) = self.keep_password(
                &id,
                &target.hardware_address,
                if password_set { &plan.admin_password } else { "" },
                session.pinned(),
            )
            && let Some(last) = steps.last()
        {
            failed = Some((last.clone(), why));
        }

        let error = match &failed {
            None => {
                tracing::warn!("device {id} is adopted: set up and saved, managed on {}", on(&target));
                None
            }
            Some((step, why)) => {
                tracing::warn!("adopting device {id} failed at \"{}\": {why}", lowered(step.label()));
                let back = match step {
                    // Where it would guess: the factory reset is the way out, as before Try again.
                    _ if stopped => "Factory reset it to adopt it again.".to_string(),
                    // Everything else was saved on it already: there is nothing to put back.
                    RunStep::Wifi(_) => "Its settings were saved on it: try again.".to_string(),
                    // Nothing to undo before the first mutating step.
                    _ if !mutated => "Nothing was changed on it.".to_string(),
                    _ => {
                        let undone = session.undo(at).await;
                        // Back at its factory settings, its new password gone with the rest.
                        factory_again = undone && !password_persists;
                        session.recovery(undone)
                    }
                };
                Some(format!("{} failed: {why}. {back}", step.label()))
            }
        };
        session.close().await;
        {
            let mut adoptions = self.adoptions();
            adoptions.running = None;
            adoptions.ended.insert(id.clone(), (job.clone(), error.clone()));
            if let Some(label) = plan.label_password.as_deref()
                && error.is_some()
                && session.label_refused()
            {
                adoptions.refuse_label(&id, label);
            }
            if error.is_none() {
                adoptions.forget_refused_labels(&id);
                // It left its factory address, and its identity key is kept with it now.
                adoptions.at_factory.remove(&target.hardware_address);
                adoptions.pins.remove(&target.hardware_address);
            }
        }
        // What Try again picks up: where it was, and what this one set on it (#258), kept in the
        // store, as the admin password of one adopted is. One that changed nothing leaves what was
        // kept before it (#309).
        let retry = match (&failed, &error) {
            (None, _) => None,
            // Not now: what it picks up is as it was, and why it failed is this one's.
            (_, Some(why)) if not_now => from.clone().map(|from| Retry { why: why.clone(), ..from }),
            (Some((step, _)), Some(why)) if mutated || stopped => Some(Retry {
                offered: !stopped,
                failed_at: step.id().to_string(),
                why: why.clone(),
                places: places(from.as_ref(), &target, reached_at),
                // Set, or being set: it may have taken it even where no answer came back.
                admin_password: plan.admin_password.clone(),
                label_password: plan.label_password.clone(),
                may_have_password: password_sent && !factory_again,
                pin: session.pinned().or_else(|| target.pin.clone()).or_else(|| from.as_ref()?.pin.clone()),
                last_seen,
            }),
            _ => kept,
        };
        if let Err(e) = self.keep_retry(&target.hardware_address, retry) {
            tracing::error!("what Try again needs of device {id} couldn't be kept: {e}");
        }
        self.change_job(&job, |status| {
            status.state = if error.is_some() { JobState::Failed } else { JobState::Done };
            status.error = error.clone();
            true
        });
        if error.is_none()
            && let Err(e) = self.adopted_to_plan(&id)
        {
            tracing::warn!("device {id}'s ports couldn't be kept as set: {e}");
        }
        if let (Ok(before), Ok(now)) = (before, self.shown()) {
            self.announce_all(before.changes(now));
        }
        if error.is_none() {
            // Its check confirms what the router set, as it would a hand setup.
            if let Err(e) = self.check(&id).await {
                tracing::warn!("device {id} couldn't be checked after its adoption: {e}");
            }
        }
        self.wifi_changed.notify_one();
        self.ports_changed();
        self.read_soon();
    }

    /// Try again's sign-in (#258): a session of `driver`, signed in to the device wherever the router
    /// knew it, as `target` has it now and where it is heard, then where the failed adoption `from`
    /// reached it, over the identity key it pinned; with where it answered, and how it was found.
    /// `Err` when it answers nowhere, or as something its driver doesn't recognise.
    async fn resume(
        &self,
        driver: &Arc<dyn Driver>,
        target: &Target,
        from: &Retry,
        plan: &AdoptionPlan,
    ) -> Result<(Box<dyn Session>, (std::net::Ipv4Addr, Option<FactoryProbe>), Resumed), Failure> {
        let mut places = vec![(target.address, target.factory)];
        let heard = target.heard_at.map(|address| state::RetryPlace { address, factory: None });
        for place in heard.iter().chain(&from.places) {
            if !places.contains(&(place.address, place.factory)) {
                places.push((place.address, place.factory));
            }
        }
        let pin = from.pin.clone().or_else(|| target.pin.clone());
        let mut nowhere = Vec::new();
        for (address, factory) in places {
            let connector = match factory {
                Some(probe) => match self.relay_to(&target.hardware_address, probe.address, probe.port).await {
                    Ok(connector) => connector,
                    Err(why) => {
                        nowhere.push(format!("at {address}: it can't be reached: {why}"));
                        continue;
                    }
                },
                None => Connector::direct(),
            };
            let mut session = driver.session(&Reach { at: address, connector, pin: pin.clone() }).await;
            match session.resume(plan).await {
                Ok(found) => {
                    tracing::info!("adopting device at {address} again: found it {found:?}");
                    return Ok((session, (address, factory), found));
                }
                Err(why) => {
                    session.close().await;
                    nowhere.push(format!("at {address}: {why}"));
                }
            }
        }
        Err(Failure::new(nowhere.join("; ")))
    }

    /// Records a wiring reading returned by a driver's inspection step (e.g. a device with no
    /// public forwarding table before sign-in), recomputes the adoption plan from it, and verifies
    /// the device and its path didn't change during inspection.
    async fn apply_inspect_reading(
        &self,
        id: &InfrastructureId,
        target: &mut Target,
        plan: &mut AdoptionPlan,
        reading: crate::readings::ItemReading,
    ) -> Result<(), Failure> {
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
            return Err(Failure::new("the device or its path changed during inspection"));
        }
        self.way_up(id)?;
        target.roles = next.roles;
        plan.port_roles =
            target.roles.iter().map(|(&port, &role)| (port, crate::adoption::to_port_role(role))).collect();
        Ok(())
    }

    /// Whether the way from the router to device `id` carries the Infrastructure VLAN: the router's
    /// own port toward it is a trunk, and no switch or access point between them holds it back
    /// ([`crate::adoption::holds`]): each passed its check, or is an adopted switch whose ports on
    /// that way the router set (#259).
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
        let items = self.shown_in(&state).map_err(failure)?.infrastructure;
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
                        "the router's port {port} toward it doesn't carry the management network"
                    ))),
                    None => Err(Failure::new("the router's port toward it isn't known")),
                };
            }
            let uplink = wiring.links.iter().find(|l| l.ends[1].item == up.item).and_then(|l| l.ends[1].port);
            if items.iter().find(|i| i.id == up.item).is_none_or(|i| crate::adoption::holds(i, &[up.port, uplink])) {
                return Err(Failure::new(format!(
                    "item {} on its way up to the router isn't set up for it yet: set it up first",
                    up.item
                )));
            }
            at = up.item.clone();
        }
        Err(Failure::new("its way up to the router isn't known yet"))
    }

    /// Sets the household Wi-Fi on the access point `id` adopted at `at`, signed in with `password`
    /// over the identity key `pin`, as every later setting of it does (`sync_wifi`); what its radios
    /// show then is kept, so it shows running as it is adopted.
    async fn start_wifi(
        &self,
        id: &InfrastructureId,
        driver: &Arc<dyn Driver>,
        caps: &WifiCapabilities,
        password: &str,
        pin: Option<String>,
        at: std::net::Ipv4Addr,
    ) -> Result<(), Failure> {
        let state =
            self.store().state().map_err(|e| Failure::new(format!("the router's settings couldn't be read: {e}")))?;
        let house =
            self.household_wifi(&state).map_err(|e| Failure::new(format!("the devices couldn't be read: {e}")))?;
        let (Some(spec), Some(house)) = (state.wifi.as_ref().map(crate::state::WifiSpec::for_access_points), house)
        else {
            return Ok(());
        };
        let reach = Reach { pin, ..Reach::direct(at) };
        let applied =
            match tokio::time::timeout(super::wifi::WIFI_WITHIN, driver.configure_wifi(&reach, password, &house)).await
            {
                Err(_) => Err(Failure::new("it took too long")),
                Ok(Err(why)) => Err(why),
                Ok(Ok(None)) => Err(Failure::new("it didn't answer")),
                Ok(Ok(Some(applied))) => Ok(applied),
            }?;
        let status = super::wifi::radio_status(caps, None, &spec, false, Ok(&applied));
        let mut live = self.adoptions();
        live.radios.insert(id.clone(), (spec, status));
        live.wifi_set.insert(id.clone(), house);
        Ok(())
    }

    /// Waits until device `id` answers through the router on the Infrastructure VLAN, or for a model
    /// managed on the LAN (#291) wherever it answers there ([`reached_on`]): the router hears it
    /// there, and its driver session confirms it answers there. Returns its new address.
    /// Should it not, `last_seen` tells what the router saw of it meanwhile (#258).
    async fn reached(
        &self,
        id: &InfrastructureId,
        target: &Target,
        plan: &AdoptionPlan,
        session: &mut dyn crate::adoption::Session,
        last_seen: &mut Option<String>,
    ) -> Result<std::net::Ipv4Addr, Failure> {
        let within = self.drivers.get().map_or(Duration::from_secs(90), |d| d.reached_within());
        let deadline = tokio::time::Instant::now() + within;
        let hardware_address = target.hardware_address.to_ascii_lowercase();
        let mut seen = Seen::default();
        loop {
            let answers_on = self.ports().as_ref().and_then(|p| p.answers_on.get(&hardware_address).copied());
            let heard_on = answers_on.filter(|vlan| reached_on(target, *vlan));
            let address = self.store().seen_infrastructure_item(id).ok().flatten().and_then(|s| s.address());
            seen.heard(answers_on, address);
            if let Some(vlan) = heard_on
                && let Some(address) = address
            {
                if session.answers(address, plan).await {
                    let on = vlan.map_or("the LAN untagged".into(), |vlan| format!("VLAN {vlan}"));
                    tracing::info!("device {id} answers at {address} on {on}");
                    return Ok(address);
                }
                seen.unanswered = true;
            }
            if tokio::time::Instant::now() >= deadline {
                *last_seen = Some(seen.line());
                return Err(Failure::new(format!(
                    "it didn't answer on the management network within {} seconds",
                    within.as_secs()
                )));
            }
            tokio::time::sleep(REACHED_POLL).await;
        }
    }

    /// Keeps the admin password the router gave the device at `hardware_address` (never logged),
    /// and the identity key the adoption pinned, if any (#218).
    fn keep_password(
        &self,
        id: &InfrastructureId,
        hardware_address: &str,
        password: &str,
        pin: Option<String>,
    ) -> Result<(), Failure> {
        let mut store = self.store();
        let mut state = store.state().map_err(|e| Failure::new(format!("its admin password couldn't be kept: {e}")))?;
        crate::adoption::adopt(&mut state, hardware_address, password, pin);
        state.failed_upgrades.remove(&hardware_address.to_ascii_lowercase());
        // One the owner un-adopted before is adopted again (#364).
        if let Some(intent) = state.infrastructure.get_mut(id) {
            intent.unadopted = false;
        }
        store.save_state(&state).map_err(|e| Failure::new(format!("its admin password couldn't be kept: {e}")))?;
        drop(store);
        // Adopted again: the password it refused is gone (#296).
        self.adoptions().shut_out.remove(&hardware_address.to_ascii_lowercase());
        Ok(())
    }

    /// Keeps in the store what Try again picks up of the device at `hardware_address` (#258), or
    /// forgets it (`None`), or says why the store refused.
    pub(super) fn keep_retry(&self, hardware_address: &str, retry: Option<Retry>) -> Result<(), Error> {
        let mut store = self.store();
        store.state().and_then(|mut state| {
            let changed = match retry {
                Some(retry) => state.retries.insert(hardware_address.to_string(), retry.clone()) != Some(retry),
                None => state.retries.remove(hardware_address).is_some(),
            };
            if changed { store.save_state(&state) } else { Ok(()) }
        })?;
        Ok(())
    }

    /// Stops signing in to the adopted device `id`, at `hardware_address`, with the admin password
    /// the router kept for it, which it refused, or locked the router out for (#296), or as it shows
    /// another identity key than the one pinned for it (#314): until it is adopted again, it is
    /// offered as if never adopted. What was kept for it stays until then. It is read again at once,
    /// without that password, for what it tells then, and asked again what it is
    /// ([`Engine::recognise_again`]), since other firmware on it is another model. Nothing more once
    /// it is so already.
    pub(super) fn shut_out(&self, id: &InfrastructureId, hardware_address: &str, why: ShutOut) {
        let hardware_address = hardware_address.to_ascii_lowercase();
        {
            let mut adoptions = self.adoptions();
            // One being upgraded (#416) may answer anything while it restarts: its upgrade tells.
            let upgraded = |r: &Running| r.item == *id && r.what == Work::Upgrades;
            if adoptions.shut_out.contains_key(&hardware_address) || adoptions.running.as_ref().is_some_and(upgraded) {
                return;
            }
            adoptions.shut_out.insert(hardware_address.clone(), why);
            adoptions.own.remove(id);
        }
        let what = match why {
            ShutOut::Refused => "refuses the admin password the router gave it",
            ShutOut::OtherKey => "shows another identity key than the one pinned for it",
        };
        tracing::warn!("device {id} {what}: it is offered for adoption again");
        self.recognise_again(id, &hardware_address);
        self.read_soon();
    }

    /// Records the authentication outcome and optional adoption survey from reading `id`.
    pub(super) fn note_read(&self, id: &InfrastructureId, auth: &ReadAuth, survey: Option<crate::adoption::Survey>) {
        let mut adoptions = self.adoptions();
        match auth {
            ReadAuth::Factory => {
                // At its factory settings again after something else: reset meanwhile, maybe.
                if adoptions.own.contains(id) || adoptions.silent.contains(id) {
                    adoptions.forget_refused_labels(id);
                }
                if let Some(survey) = survey {
                    adoptions.surveys.insert(id.clone(), survey);
                } else {
                    adoptions.surveys.remove(id);
                }
                adoptions.own.remove(id);
                adoptions.silent.remove(id);
                adoptions.refused.remove(id);
            }
            ReadAuth::Own => {
                adoptions.surveys.remove(id);
                adoptions.own.insert(id.clone());
                adoptions.silent.remove(id);
                adoptions.refused.remove(id);
            }
            ReadAuth::Refused(why) => {
                adoptions.surveys.remove(id);
                adoptions.own.remove(id);
                adoptions.silent.insert(id.clone());
                adoptions.refused.insert(id.clone(), why.clone());
            }
            ReadAuth::NoAnswer(_) => {
                adoptions.surveys.remove(id);
                adoptions.own.remove(id);
                adoptions.silent.insert(id.clone());
                adoptions.refused.remove(id);
            }
            ReadAuth::OtherPin => {}
        }
    }
}

/// Whether Try again skips the driver step `spec`, found done on the device (#258): `Ok(true)` when it
/// reads back as done, `Ok(false)` to run it, and `Err` to stop there, where it neither reads back
/// nor repeats safely and may have run already (`ran`).
async fn found_done(
    session: &mut dyn Session,
    spec: &StepSpec,
    plan: &AdoptionPlan,
    at: std::net::Ipv4Addr,
    ran: bool,
) -> Result<bool, Failure> {
    if spec.reads_back {
        return session.done(&spec.id, plan, at).await;
    }
    if spec.repeats || !ran {
        return Ok(false);
    }
    Err(Failure::new("it can't be told whether it was done, and it isn't safe to do again"))
}

/// What the router saw of a device while it waited for it on the Infrastructure network (#258): the
/// VLANs it answered the box on (none: the LAN untagged), its last address, and whether it was there
/// but didn't answer its driver.
#[derive(Debug, Default)]
struct Seen {
    vlans: Vec<Option<u16>>,
    address: Option<std::net::Ipv4Addr>,
    unanswered: bool,
}

impl Seen {
    fn heard(&mut self, answers_on: Option<Option<u16>>, address: Option<std::net::Ipv4Addr>) {
        if let Some(vlan) = answers_on
            && !self.vlans.contains(&vlan)
        {
            self.vlans.push(vlan);
        }
        if answers_on.is_some() {
            self.address = address.or(self.address);
        }
    }

    /// In one line, for people.
    fn line(&self) -> String {
        if self.vlans.is_empty() {
            return "Not seen while the router waited.".into();
        }
        let on: Vec<String> = self
            .vlans
            .iter()
            .map(|vlan| match vlan {
                None => "the LAN untagged".to_string(),
                Some(vlan) => format!("VLAN {vlan}"),
            })
            .collect();
        let at = self.address.map(|a| format!(", at {a}")).unwrap_or_default();
        let unanswered = if self.unanswered { ", not answering the router there" } else { "" };
        format!("Last seen on {}{at}{unanswered}.", on.join(" and "))
    }
}

/// Whether `target`, heard answering on `vlan` (`None`: the LAN untagged), is where the router waits
/// for it. One managed on the Infrastructure VLAN, there alone. One managed on the LAN (#291),
/// untagged or on the Infrastructure VLAN: a GS108T served from the Infrastructure subnet answers
/// on both, and the HAL reports the VLAN whose subnet holds its address (#358).
fn reached_on(target: &Target, vlan: Option<u16>) -> bool {
    match target.managed_on {
        ManagedOn::InfrastructureVlan => vlan == Some(target.infrastructure_vlan),
        ManagedOn::Lan => vlan.is_none_or(|vlan| vlan == target.infrastructure_vlan),
    }
}

/// Where `target` is managed, for the log: `VLAN 99`, or `the LAN untagged` (#291).
fn on(target: &Target) -> String {
    match target.managed_on {
        ManagedOn::InfrastructureVlan => format!("VLAN {}", target.infrastructure_vlan),
        ManagedOn::Lan => "the LAN untagged".into(),
    }
}

/// `text` with its first letter lowercase, to go mid-sentence: "Set admin password" as
/// "set admin password".
fn lowered(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

/// Where Try again may find the device: where `from`, the adoption it picks up, did, where this one
/// started, and where it answered on the Infrastructure network (`reached_at`), once it did.
fn places(from: Option<&Retry>, target: &Target, reached_at: Option<std::net::Ipv4Addr>) -> Vec<state::RetryPlace> {
    let mut places = from.map(|from| from.places.clone()).unwrap_or_default();
    let reached = reached_at.map(|address| state::RetryPlace { address, factory: None });
    for place in [state::RetryPlace { address: target.address, factory: target.factory }].into_iter().chain(reached) {
        if !places.contains(&place) {
            places.push(place);
        }
    }
    places
}
