//! Adoption (#205): the appliance sets up a factory-fresh switch or access point itself, rather
//! than the owner by hand, once the owner chooses to (`POST /infrastructure/{id}/adopt`). ADR 0005
//! says why it is shaped so.
//!
//! The core knows no model. Every driver lives in a crate of its own behind [`wrenway_adoption`],
//! declares its confirmed and untested models and its capabilities in a [`DriverManifest`], and is
//! registered in a [`Registry`] at startup. This module holds only what every adoption shares:
//!
//! - **Live state** ([`Adoptions`]): surveys, running/ended jobs, factory
//!   probes, certificate/host-key pins, and radio reconciliation status.
//! - **Eligibility & ordering** ([`annotate`]): trusted cabled items whose model has a registered
//!   driver, nearest the router first, waiting while wiring is unresolved.
//! - **Credentials** ([`admin_password`], [`admin_password_for`], [`kept_from`], [`adopt`]): the
//!   admin password the core picks and keeps across rollbacks, reverts and restores.
//! - **Household Wi-Fi spec** ([`household_wifi`]): generic data built from [`State`] for access
//!   point reconciliation, assuming neither RADIUS nor UCI.

use std::collections::{BTreeMap, BTreeSet};

pub use wrenway_adoption::{
    AdoptionPlan, Catalog, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverCheckReason, DriverManifest,
    DriverRead, Factory, FactoryProbe, FactorySigns, Failure, FeatureSupport, HouseholdWifi, MacAuthSupport, ManagedOn,
    ModelPattern, ModelSpec, ModelSupport, MovedStation, PlacedStation, PortsApplied, PortsPlan, PortsSupport,
    RadiusServer, Reach, ReadAuth, Recognised, Registry, Resumed, Session, StepOutcome, StepPhase, StepSpec, Survey,
    Timing, Unread, Watch, WebPorts, WifiApplied, WifiCapabilities, form, http,
};

use crate::{
    derive,
    plan::Plan,
    resources::{
        Adoption, AdoptionState, Infrastructure, JobId, MacAuthentication, PortRole, PortsStatus, RadioStatus,
        UntestedAdoption, UntestedKind, WifiCapabilities as ResourceWifiCapabilities, WifiFeatureSupport,
    },
    state::{AdoptedSwitch, AdoptionRetry, InfrastructureId, InfrastructureKind, State, WifiSpec},
    wiring::Wiring,
};

/// The VLAN the LAN is on untagged.
const LAN: u16 = 1;

/// Converts a core [`InfrastructureKind`] into a driver [`DeviceKind`], if it is a switch or
/// access point.
pub fn to_device_kind(kind: InfrastructureKind) -> Option<DeviceKind> {
    match kind {
        InfrastructureKind::Switch => Some(DeviceKind::Switch),
        InfrastructureKind::AccessPoint => Some(DeviceKind::AccessPoint),
        InfrastructureKind::Appliance | InfrastructureKind::InferredSwitch => None,
    }
}

/// Converts a driver [`DeviceKind`] into a core [`InfrastructureKind`].
pub fn from_device_kind(kind: DeviceKind) -> InfrastructureKind {
    match kind {
        DeviceKind::Switch => InfrastructureKind::Switch,
        DeviceKind::AccessPoint => InfrastructureKind::AccessPoint,
    }
}

/// Converts a core [`PortRole`] into a driver [`wrenway_adoption::PortRole`].
pub fn to_port_role(role: PortRole) -> wrenway_adoption::PortRole {
    match role {
        PortRole::Trunk => wrenway_adoption::PortRole::Trunk,
        PortRole::Mab => wrenway_adoption::PortRole::Mab,
        PortRole::Untagged => wrenway_adoption::PortRole::Untagged,
        PortRole::Disabled => wrenway_adoption::PortRole::Disabled,
    }
}

/// Converts a driver [`MacAuthSupport`] into a core [`MacAuthentication`].
pub fn from_mac_auth(support: MacAuthSupport) -> MacAuthentication {
    match support {
        MacAuthSupport::Unknown => MacAuthentication::Unknown,
        MacAuthSupport::Unsupported => MacAuthentication::Unsupported,
    }
}

/// Converts a driver [`FeatureSupport`] into a core [`WifiFeatureSupport`].
pub fn from_feature_support(support: FeatureSupport) -> WifiFeatureSupport {
    match support {
        FeatureSupport::Supported => WifiFeatureSupport::Supported,
        FeatureSupport::DependsOnDevice => WifiFeatureSupport::DependsOnDevice,
        FeatureSupport::Unsupported => WifiFeatureSupport::Unsupported,
    }
}

/// Converts a driver [`WifiCapabilities`] into a core [`ResourceWifiCapabilities`].
pub fn from_wifi_capabilities(caps: &WifiCapabilities) -> ResourceWifiCapabilities {
    ResourceWifiCapabilities {
        group_vlans: from_feature_support(caps.group_vlans),
        fast_handover: from_feature_support(caps.fast_handover),
        restores_hand_edits: caps.restores_hand_edits,
        reads_clients: caps.reads_clients,
    }
}

/// Builds the generic household Wi-Fi specification from `state` for access point reconciliation, each
/// device placed as the appliance's own RADIUS server answers (`placed`, [`derive::radius`]).
pub fn household_wifi(state: &State, placed: &wrenway_hal::Radius) -> Option<HouseholdWifi> {
    let wifi = state.wifi.as_ref()?;
    let infra_vlan = state.infrastructure_network.map(|n| n.vlan);
    let group_vlans = derive::groups(state, None)
        .into_iter()
        .filter_map(|group| group.spec.vlan)
        .filter(|&v| v != LAN && Some(v) != infra_vlan)
        .collect();
    let stations = placed.devices.iter().filter_map(|device| {
        Some(PlacedStation { hardware_address: device.hardware_address.to_ascii_lowercase(), vlan: device.vlan? })
    });
    let radius = state
        .infrastructure_network
        .zip(state.radius_secret.as_ref())
        .map(|(network, secret)| RadiusServer { address: network.subnet.address(), secret: secret.clone() });
    Some(HouseholdWifi {
        name: wifi.name.clone(),
        password: wifi.password.clone(),
        active: state.activated,
        group_vlans,
        radius,
        stations: stations.collect(),
        default_vlan: placed.default_vlan,
        moved_stations: Vec::new(),
    })
}

/// Default display name for a discovered device that reported no system name, using `prefix` and
/// the last five characters of `hardware_address`.
pub fn default_name_with(prefix: &str, hardware_address: &str) -> String {
    let tail = hardware_address.get(hardware_address.len().saturating_sub(5)..).unwrap_or(hardware_address);
    format!("{prefix} {tail}")
}

/// What the engine read and did for adoption since it started: live state, in memory.
#[derive(Debug, Clone, Default)]
pub struct Adoptions {
    /// Stations that moved access groups recently, per adopted AP, with the deadline until which
    /// rejoin on the old group should be prevented.
    pub moved_stations: BTreeMap<InfrastructureId, BTreeMap<String, tokio::time::Instant>>,
    /// An AP answered but could not verify the new credentials.
    pub rejected_wifi: BTreeSet<InfrastructureId>,
    /// The access points whose last try to set the shared Wi-Fi failed: only a second failure in a
    /// row shows (#297).
    pub missed_wifi: BTreeSet<InfrastructureId>,
    /// The passwords on its label each device refused, as salted digests ([`Adoptions::label_digest`]):
    /// one refused again is refused at once, without asking the device, so retyping it never counts
    /// toward the device's own lockout. A different one is always sent. Forgotten whenever the
    /// device may have changed: restarted, back after dropping off, at its factory settings again,
    /// or adopted. Kept in memory only.
    pub refused_labels: BTreeMap<InfrastructureId, BTreeSet<[u8; 32]>>,
    /// The salt of those digests, drawn once per run of the core.
    pub label_salt: Option<[u8; 16]>,
    pub radios: BTreeMap<InfrastructureId, (WifiSpec, RadioStatus)>,
    /// What the router last set each access point's Wi-Fi to, and it took: one that differs from the
    /// same again was changed by hand.
    pub wifi_set: BTreeMap<InfrastructureId, HouseholdWifi>,
    /// What the router last set each adopted switch whose ports it sets itself to (#259), and how
    /// that went: `Err` with why, when it answered and failed.
    pub switches: BTreeMap<InfrastructureId, (PortsPlan, Result<(), String>)>,
    /// The adopted switches to set to the plan at the next round even where nothing seems to differ:
    /// each back online, which may have been changed meanwhile (#259).
    pub follow_again: BTreeSet<InfrastructureId>,
    /// What each device it can adopt told when last surveyed at its factory settings.
    pub surveys: BTreeMap<InfrastructureId, Survey>,
    /// The adoption or the upgrade of a device under way, if any: one at a time. Nothing else signs in
    /// to that device meanwhile.
    pub running: Option<Running>,
    /// The last adoption of each item that ended, with why it failed, if it did.
    pub ended: BTreeMap<InfrastructureId, (JobId, Option<String>)>,
    /// The items that answered the router's own credentials when last read: set up already.
    pub own: BTreeSet<InfrastructureId>,
    /// The items whose credentials were explicitly refused when last read, with the driver's reason.
    pub refused: BTreeMap<InfrastructureId, String>,
    /// The items that answered neither their factory credentials nor the router's when last read.
    pub silent: BTreeSet<InfrastructureId>,
    /// The hardware addresses (lowercase) recognised at a factory address by the latest probe of
    /// it (#213), each with its factory address and relay port.
    pub at_factory: BTreeMap<String, FactoryProbe>,
    /// Each device that answered at a factory address but wasn't recognised (#213), by hardware
    /// address, with why: logged once, and left alone.
    pub left_alone: BTreeMap<String, String>,
    /// The certificate or host-key fingerprint each device found at a factory address showed when
    /// it was first recognised, by hardware address: pinned until its adoption keeps it (#218).
    pub pins: BTreeMap<String, String>,
    /// The adopted devices that refused the admin password the router kept for them, or locked the
    /// router out for its wrong tries (#296), or show another identity key than the one pinned for
    /// them (#314), by hardware address (lowercase): reset, replaced or on other firmware, as like as
    /// not. The router signs in to none with that password again, nor counts it adopted ([`kept`]),
    /// until it is adopted again; what it kept stays in the state until then. A restart doesn't lift
    /// it, since the password kept is the same after one. Kept in memory only: after the core
    /// restarts, one more try tells it again. With why, which its check tells.
    pub shut_out: BTreeMap<String, ShutOut>,
    /// What the router found of each adopted one's newer firmware (#416).
    pub firmware: BTreeMap<InfrastructureId, crate::device_firmware::Found>,
    /// The last upgrade of each item that ended, with why it failed, if it did (#416).
    pub upgraded: BTreeMap<InfrastructureId, (JobId, Option<String>)>,
}

/// What the router does with a device alone ([`Adoptions::running`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub item: InfrastructureId,
    pub job: JobId,
    pub what: Work,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    /// It is adopted (#205).
    Adopts,
    /// Its firmware is upgraded (#416).
    Upgrades,
}

impl Work {
    /// What another has to wait for, while this is done with the one called `name`.
    pub fn wait(self, name: &str) -> String {
        match self {
            Work::Adopts => format!("Wait while the router adopts {name}."),
            Work::Upgrades => format!("Wait while the router upgrades {name}."),
        }
    }
}

/// Why the router stops signing in to an adopted device with what it kept for it
/// ([`Adoptions::shut_out`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutOut {
    /// It refused the admin password the router kept for it, or locked the router out (#296).
    Refused,
    /// It shows another identity key than the one pinned for it (#314).
    OtherKey,
}

/// What Try again needs of a device, as the state keeps it (#258).
pub type Retry = AdoptionRetry;

impl Adoptions {
    /// The salted digest a refused label password is kept as.
    pub fn label_digest(&mut self, password: &str) -> [u8; 32] {
        let salt = *self.label_salt.get_or_insert_with(crate::random::bytes);
        let mut context = ring::digest::Context::new(&ring::digest::SHA256);
        context.update(&salt);
        context.update(password.as_bytes());
        context.finish().as_ref().try_into().expect("SHA-256 is 32 bytes")
    }

    /// Whether the device `id` refused `password` already.
    pub fn label_refused(&mut self, id: &InfrastructureId, password: &str) -> bool {
        let digest = self.label_digest(password);
        self.refused_labels.get(id).is_some_and(|refused| refused.contains(&digest))
    }

    /// Keeps that the device `id` refused `password`.
    pub fn refuse_label(&mut self, id: &InfrastructureId, password: &str) {
        let digest = self.label_digest(password);
        self.refused_labels.entry(id.clone()).or_default().insert(digest);
    }

    /// The adopted switches the router failed to set to the plan though they answered (#259).
    pub fn failed_switches(&self) -> BTreeSet<InfrastructureId> {
        self.switches.iter().filter(|(_, (_, outcome))| outcome.is_err()).map(|(id, _)| id.clone()).collect()
    }

    /// Forgets the label passwords the device `id` refused, as it may have changed.
    pub fn forget_refused_labels(&mut self, id: &InfrastructureId) {
        self.refused_labels.remove(id);
    }
}

/// What the router kept for the device `id`, at `hardware_address`, when it adopted it: none once
/// the owner un-adopted it (#364), so that the router sets nothing on it and signs in to it no more.
pub fn adopted<'a>(state: &'a State, id: &InfrastructureId, hardware_address: &str) -> Option<&'a AdoptedSwitch> {
    state.adopted.get(&hardware_address.to_ascii_lowercase()).filter(|_| !unadopted(state, id))
}

/// Whether the owner un-adopted the device `id` (#364).
fn unadopted(state: &State, id: &InfrastructureId) -> bool {
    state.infrastructure.get(id).is_some_and(|intent| intent.unadopted)
}

/// What the router kept for the [`adopted`] device `id`, at `hardware_address`: none once it refused
/// that, or showed another identity key (#296, #314, [`Adoptions::shut_out`]), so that the router
/// signs in with it no more.
pub fn kept<'a>(
    state: &'a State,
    adoptions: &Adoptions,
    id: &InfrastructureId,
    hardware_address: &str,
) -> Option<&'a AdoptedSwitch> {
    adopted(state, id, hardware_address)
        .filter(|_| !adoptions.shut_out.contains_key(&hardware_address.to_ascii_lowercase()))
}

/// What the adopted switch `id` is set to by the plan (#259): every VLAN a trunk carries, named as
/// its adoption named them ([`vlan_name`]), and each port's role; `None` while the plan has no roles
/// for it, its way up isn't known, or the Infrastructure network has no VLAN yet.
pub fn ports_plan(state: &State, plan: &Plan, wiring: &Wiring, id: &InfrastructureId) -> Option<PortsPlan> {
    let item = plan.items.get(id)?;
    let infrastructure = state.infrastructure_network?.vlan;
    let uplink = wiring.links.iter().find(|l| l.ends[1].item == *id)?.ends[1].port?;
    Some(PortsPlan {
        vlans: item.hand_setup.vlans.iter().map(|v| (*v, vlan_name(*v, infrastructure))).collect(),
        infrastructure_vlan: infrastructure,
        port_roles: item.roles.iter().map(|(port, role)| (*port, to_port_role(*role))).collect(),
        uplink,
        poe_off: state.infrastructure.get(id).map(|intent| intent.poe_off.clone()).unwrap_or_default(),
    })
}

/// How the adopted switch `id`'s ports follow the plan (#259), from what the router last set it to,
/// and its ports `out_of_step` as read back: under way while the router hasn't set it to `target`,
/// or one differs, until it fails on it.
fn ports_status(
    adoptions: &Adoptions,
    id: &InfrastructureId,
    target: Option<&PortsPlan>,
    out_of_step: Vec<u32>,
) -> PortsStatus {
    let last = adoptions.switches.get(id).filter(|(set, _)| Some(set) == target).map(|(_, outcome)| outcome);
    let failure = last.and_then(|outcome| outcome.clone().err());
    let set = last.is_some_and(Result::is_ok);
    PortsStatus { updating: failure.is_none() && (!set || !out_of_step.is_empty()), failure, ports: out_of_step }
}

/// Whether `up`, on the way up to another, holds it back, by its ports on that way (`way`: towards
/// it, and up): an adopted switch whose ports the router sets (#259) while it sets one of those, or
/// hasn't read them back, and once it failed to, while one of them differs; any other while it
/// hasn't passed its check ([`failed_off_the_way`]), but one adopted, which confirmed itself then,
/// only once a check of it fails: the appliance forgets its checks as it restarts, and an adopted
/// one's sheet asks for none (#364).
pub fn holds(up: &Infrastructure, way: &[Option<u32>; 2]) -> bool {
    use crate::resources::Check;
    let Some(ports) = up.status.adoption.as_ref().and_then(|a| a.ports.as_ref()) else {
        let adopted = up.status.adoption.as_ref().is_some_and(|a| a.state == AdoptionState::Adopted);
        let confirmed = up.status.check == Some(Check::Passed) || (adopted && up.status.check != Some(Check::Failed));
        return !confirmed && !failed_off_the_way(up, way);
    };
    let on_the_way = way.iter().any(|port| match port {
        Some(port) => ports.ports.contains(port),
        None => !ports.ports.is_empty(),
    });
    match &ports.failure {
        Some(_) => on_the_way,
        None => ports.updating && (ports.ports.is_empty() || on_the_way),
    }
}

/// Annotates each trusted, cabled switch or access point whose model has a registered driver in
/// `catalog` with its adoption status (`status.adoption`, and `status.adoptable` while offered).
///
/// **The order** (#221): devices are adopted nearest the router first. One offered waits
/// ([`AdoptionState::Placing`]) while `wiring` places it, or another item on its box port,
/// nowhere, and comes after another ([`AdoptionState::AfterAnother`]) while an item between it and
/// the router hasn't passed its check, named nearest the router first.
///
/// Waiting must be able to settle it (#260): another placed nowhere makes none wait while it is
/// offline, since one between the router and this one would cut it off too, nor once it passed its
/// check, as it would make none wait where it placed. And one the readings place no further than a
/// port where a switch the router can't read is comes after that switch. A switch whose check failed
/// only on the settings of ports off its way, as where one was unplugged, holds it not: that failure
/// shows on the switch alone. An adopted switch whose ports the router sets itself (#259) holds it
/// only while one of its ports on the way isn't set yet ([`holds`]), never on its check.
///
/// Offline, one offered shows no adoption, waiting or not: it is offered once it is back (#288).
pub fn annotate(
    items: &mut [Infrastructure],
    state: &State,
    adoptions: &Adoptions,
    tagged: &BTreeSet<String>,
    wiring: &crate::wiring::Wiring,
    plan: &Plan,
    catalog: &Catalog,
) {
    for item in items.iter_mut() {
        let follows = catalog.ports_support(item.status.model.as_deref()) == PortsSupport::Follows;
        let target = follows.then(|| ports_plan(state, plan, wiring, &item.id)).flatten();
        let ports = follows.then(|| {
            let out_of_step = plan.items.get(&item.id).map(|p| p.out_of_step.iter().copied().collect());
            ports_status(adoptions, &item.id, target.as_ref(), out_of_step.unwrap_or_default())
        });
        item.status.adoption = adoption_of(item, state, adoptions, tagged, ports, catalog).map(Box::new);
        if let Some(adoption) = item.status.adoption.as_mut()
            && adoption.state == AdoptionState::Adopted
        {
            adoption.sets_poe = follows && catalog.sets_poe(item.status.model.as_deref());
            use wrenway_adoption::reading::Guard;
            match wiring.guards.get(&item.id) {
                Some(Guard::Trusted(port))
                    if item.status.online && target.is_some_and(|target| target.uplink == *port) =>
                {
                    adoption.guarded_uplink = Some(*port)
                }
                Some(Guard::Unavailable) => adoption.guard_unavailable = true,
                _ => {}
            }
        }
    }
    let waits: Vec<Option<(AdoptionState, String)>> = items
        .iter()
        .map(|item| match &item.status.adoption {
            Some(a) if a.state == AdoptionState::Offered => in_order(item, items, wiring),
            _ => None,
        })
        .collect();
    // One at a time (#354): each other that Adopt or Try again would start waits for it, by name.
    let running = adoptions.running.as_ref().map(|running| {
        let name = items.iter().find(|i| i.id == running.item).map_or(&running.item.0, |i| &i.spec.name);
        (running.item.clone(), running.what.wait(name))
    });
    for (item, waits) in items.iter_mut().zip(waits) {
        if let (Some(adoption), Some((state, why))) = (item.status.adoption.as_mut(), waits) {
            adoption.state = state;
            adoption.why = Some(why);
        }
        if let (Some(adoption), Some((running, wait))) = (item.status.adoption.as_mut(), &running)
            && item.id != *running
            && (adoption.state == AdoptionState::Offered || adoption.retry)
        {
            adoption.waits = Some(wait.clone());
        }
        // Offline, one offered shows no adoption at all: it is offered once it is back (#288).
        let offered = |a: &Adoption| {
            matches!(a.state, AdoptionState::Offered | AdoptionState::Placing | AdoptionState::AfterAnother)
        };
        if !item.status.online && item.status.adoption.as_deref().is_some_and(offered) {
            item.status.adoption = None;
        }
        item.status.adoptable = item.status.adoption.as_ref().is_some_and(|a| a.state == AdoptionState::Offered);
    }
}

/// Whether `item`, offered, waits: while it or another on its box port isn't placed, or a switch
/// between it and the router hasn't passed its check; `None` when it may be adopted now.
fn in_order(
    item: &Infrastructure,
    items: &[Infrastructure],
    wiring: &crate::wiring::Wiring,
) -> Option<(AdoptionState, String)> {
    use crate::resources::Check;
    let named = |id: &InfrastructureId| {
        items.iter().find(|i| i.id == *id).map_or_else(|| format!("item {id}"), |i| i.spec.name.clone())
    };
    let placing =
        |what: String| Some((AdoptionState::Placing, format!("Wait while the router finds where {what} is cabled.")));
    // Another placed nowhere matters only while it is online and hasn't passed its check.
    let in_the_way = |id: &InfrastructureId| {
        items.iter().find(|i| i.id == *id).is_none_or(|i| i.status.online && i.status.check != Some(Check::Passed))
    };
    // Both switches can be heard on one router port without knowing their
    // order. If a previously configured switch hides its forwarding table,
    // waiting alone won't settle it. Don't guess which switch is upstream.
    for (unplaced, port) in &wiring.unplaced {
        let Some(link) =
            wiring.links.iter().find(|l| l.ends[0].item == crate::wiring::appliance() && l.ends[0].port == Some(*port))
        else {
            continue;
        };
        let root = &link.ends[1].item;
        let other = if unplaced == &item.id {
            root
        } else if root == &item.id {
            unplaced
        } else {
            continue;
        };
        if !in_the_way(other) {
            continue;
        }
        if let Some(switch) = items.iter().find(|i| i.id == *other)
            && switch.status.ports.is_empty()
            && switch.status.adoption.as_ref().is_some_and(|a| a.state == AdoptionState::NeedsFactoryReset)
        {
            return Some((
                AdoptionState::Placing,
                format!("Check {}'s setup so the router can locate this device on port {port}.", switch.spec.name),
            ));
        }
    }
    // Its way up, nearest it first, each with its ports on that way (towards it, and up), and the box
    // port at its end.
    let mut way: Vec<(InfrastructureId, [Option<u32>; 2])> = Vec::new();
    let mut at = item.id.clone();
    let port = loop {
        let Some(link) = wiring.links.iter().find(|l| l.ends[1].item == at) else {
            return match unread_before(item, items, wiring) {
                Some(first) if at == item.id => Some((AdoptionState::AfterAnother, first_do(first))),
                _ => placing("it".into()),
            };
        };
        if let Some((_, [_, up])) = way.last_mut() {
            *up = link.ends[1].port;
        }
        let up = &link.ends[0];
        if up.item == crate::wiring::appliance() {
            break up.port;
        }
        if way.iter().any(|(id, _)| *id == up.item) || way.len() > items.len() {
            return placing("it".into());
        }
        way.push((up.item.clone(), [up.port, None]));
        at = up.item.clone();
    };
    if let Some((other, _)) = wiring.unplaced.iter().find(|(other, on)| Some(*on) == port && in_the_way(other)) {
        return placing(named(other));
    }
    let first = way.iter().rev().find_map(|(id, ports)| {
        let up = items.iter().find(|i| i.id == *id)?;
        holds(up, ports).then_some(up)
    })?;
    Some((AdoptionState::AfterAnother, first_do(first)))
}

/// Whether `up`'s check failed only on ports other than `ports`, its two on the way (#260): its
/// port settings, on ports that are neither. One that failed for another reason, or where a port on
/// the way isn't known, holds what is behind it.
fn failed_off_the_way(up: &Infrastructure, ports: &[Option<u32>; 2]) -> bool {
    use crate::resources::{Check, CheckReason};
    let Some(failure) = up.status.check_failure.as_ref().filter(|_| up.status.check == Some(Check::Failed)) else {
        return false;
    };
    failure.reason == CheckReason::Ports
        && ports.iter().all(|port| port.is_some_and(|port| !failure.ports.contains(&port)))
}

/// The switch the router can't read on the port furthest from the router that `wiring` places `item`
/// at, while no link reaches `item` ([`crate::wiring::Wiring::learned_at`]): linked from that port,
/// or placed there too.
fn unread_before<'a>(
    item: &Infrastructure,
    items: &'a [Infrastructure],
    wiring: &crate::wiring::Wiring,
) -> Option<&'a Infrastructure> {
    let point = wiring.learned_at.get(&item.id)?;
    items.iter().find(|other| {
        other.id != item.id
            && other.spec.kind == InfrastructureKind::Switch
            && other.status.ports.is_empty()
            && (wiring.links.iter().any(|l| l.ends[0] == *point && l.ends[1].item == other.id)
                || wiring.learned_at.get(&other.id) == Some(point))
    })
}

/// What to do about `first`, which another comes after, by its adoption state: of an adopted switch
/// whose ports the router sets (#259), wait while it does, or set them by hand once it failed to.
fn first_do(first: &Infrastructure) -> String {
    let name = &first.spec.name;
    match first.status.adoption.as_ref().and_then(|a| a.ports.as_ref()) {
        Some(ports) if ports.failure.is_some() => return format!("Set {name}'s ports as its steps say first."),
        Some(_) => return format!("Wait while the router sets {name}'s ports."),
        None => {}
    }
    let what = match first.status.adoption.as_ref().map(|a| a.state) {
        Some(AdoptionState::Adopted) => "Check",
        Some(
            AdoptionState::Offered
            | AdoptionState::Adopting
            | AdoptionState::Failed
            | AdoptionState::Placing
            | AdoptionState::AfterAnother,
        ) => "Adopt",
        _ => "Set up",
    };
    format!("{what} {} first.", first.spec.name)
}

/// `tagged`: the hardware addresses the box drops tagged frames from now (#192), lowercase. `ports`:
/// how its ports follow the plan, should it be adopted and its model's driver set them (#259).
fn adoption_of(
    item: &Infrastructure,
    state: &State,
    adoptions: &Adoptions,
    tagged: &BTreeSet<String>,
    ports: Option<PortsStatus>,
    catalog: &Catalog,
) -> Option<Adoption> {
    let kind = to_device_kind(item.spec.kind)?;
    if item.spec.trusted != Some(true) || item.spec.black_hole == Some(true) || item.status.over_wifi {
        return None;
    }
    let matched = catalog.lookup_for_kind(kind, item.status.model.as_deref());
    // One nothing could read, of a model nobody knows: heard on its port by its LLDP or its tagged
    // frames alone, at no address (#207), or silent at one. It may be one the router adopts.
    let unread = kind == DeviceKind::Switch
        && item.status.model.is_none()
        && (item.status.ip_address.is_none() || (adoptions.silent.contains(&item.id) && item.status.online));
    if matched.is_none() && !unread {
        return None;
    }
    let hardware_address = item.status.hardware_address.as_deref()?.to_ascii_lowercase();
    // One that refused the password kept for it (#296), or showed another identity key (#314), is
    // offered as if never adopted.
    let adopted = kept(state, adoptions, &item.id, &hardware_address);
    let again = adoptions.shut_out.contains_key(&hardware_address).then(|| {
        match matched.is_some_and(|(manifest, _)| manifest.asks_label_password) {
            true => "Adopt it again with the password on its label.",
            false => "Adopt it again.",
        }
        .to_string()
    });
    let survey = adoptions.surveys.get(&item.id);
    let ended = adoptions.ended.get(&item.id);
    let failed = ended.and_then(|(_, why)| why.clone());
    let running = adoptions.running.as_ref().filter(|r| r.item == item.id && r.what == Work::Adopts);
    let running = running.map(|running| running.job.clone());
    let wifi_caps = matched.and_then(|(_, spec)| spec.wifi.as_ref());
    // Offline, it has no Wi-Fi to tell of, and the Wi-Fi loop leaves it until it is back (#260).
    let radio = wifi_caps.filter(|_| adopted.is_some() && state.activated && item.status.online).map(|caps| {
        let last = adoptions.radios.get(&item.id);
        let mut status = last.map(|(_, s)| s.clone()).unwrap_or(RadioStatus {
            current: false,
            updating: true,
            failure: None,
            group_vlans: None,
            fast_handover: None,
            restored: false,
            capabilities: None,
        });
        status.capabilities = Some(from_wifi_capabilities(caps));
        if caps.group_vlans == FeatureSupport::Unsupported {
            status.group_vlans = Some(false);
        }
        if caps.fast_handover == FeatureSupport::Unsupported {
            status.fast_handover = Some(false);
        }
        if !caps.restores_hand_edits {
            status.restored = false;
        }
        // A new name or password is set on it next: under way, not failed.
        if last.map(|(spec, _)| spec.clone()) != state.wifi.as_ref().map(WifiSpec::for_access_points) {
            status.current = false;
            status.restored = false;
            status.updating = true;
            status.failure = None;
        }
        status
    });
    let ports = ports.filter(|_| adopted.is_some());
    // Kept across a restart, with why it failed, which only the job tells until then (#258).
    let kept_retry = state.retries.get(&hardware_address);
    let failed = match ended {
        Some(_) => failed,
        None => kept_retry.map(|retry| retry.why.clone()),
    };
    let retry = kept_retry.filter(|_| failed.is_some());
    // Only beside the failure it picks up from: failed, or offered again with it (#258).
    let shown = |state: AdoptionState, why: Option<String>, untested: Option<UntestedAdoption>| {
        let beside = state == AdoptionState::Failed || (state == AdoptionState::Offered && why.is_some());
        let retry = retry.filter(|_| beside);
        Adoption {
            guarded_uplink: None,
            guard_unavailable: false,
            sets_poe: false,
            radio: radio.clone(),
            ports: ports.clone().filter(|_| state == AdoptionState::Adopted),
            retry: retry.is_some_and(|r| r.offered),
            last_seen: retry.and_then(|r| r.last_seen.clone()),
            state,
            untested,
            why,
            waits: None,
            recovery_password_available: kept_retry.is_some_and(|r| r.may_have_password) && running.is_none(),
            asks_label_password: matched.is_some_and(|(manifest, _)| manifest.asks_label_password),
            firmware: survey.and_then(|s| s.firmware.clone()),
            upgrade: None,
            job: running.clone().or_else(|| ended.map(|(job, _)| job.clone())),
            user: matched.and_then(|(manifest, _)| manifest.admin_user.clone()),
        }
    };
    if running.is_some() {
        return Some(shown(AdoptionState::Adopting, None, None));
    }
    // Adopted, and it still signs in at its address with what the router kept: whatever answers at a
    // factory address with its hardware address isn't offered in its place (#213).
    if adopted.is_some() && adoptions.own.contains(&item.id) && failed.is_none() {
        return Some(shown(AdoptionState::Adopted, None, None));
    }
    // Un-adopted (#364), and still as the router left it, as far as it knows: not at its factory
    // settings again, nor refusing the password kept for it, nor failing to be adopted anew.
    let let_go = unadopted(state, &item.id)
        && state.adopted.contains_key(&hardware_address)
        && !adoptions.shut_out.contains_key(&hardware_address);
    let reset = survey.is_some_and(|survey| survey.fresh.is_ok()) && !adoptions.own.contains(&item.id);
    if let_go && failed.is_none() && !reset {
        return Some(shown(AdoptionState::Unadopted, None, None));
    }
    let Some(survey) = survey else {
        return match (failed, adopted) {
            (Some(why), _) => Some(shown(AdoptionState::Failed, Some(why), None)),
            (None, Some(_)) => Some(shown(AdoptionState::Adopted, None, None)),
            (None, None) if adoptions.own.contains(&item.id) => {
                Some(shown(AdoptionState::NeedsFactoryReset, Some("It is set up already.".into()), None))
            }
            (None, None) if let Some(why) = adoptions.refused.get(&item.id) => {
                Some(shown(AdoptionState::NeedsFactoryReset, Some(why.clone()), None))
            }
            // At no address, only once it sends tagged on a VLAN its port doesn't carry, which a
            // device at its factory settings never does: one heard by its LLDP alone may be one at
            // its factory settings that has no lease yet.
            (None, None) if item.status.ip_address.is_none() => tagged.contains(&hardware_address).then(|| {
                shown(
                    AdoptionState::NeedsFactoryReset,
                    Some("It has no address on the LAN, and sends on a VLAN its port doesn't carry.".into()),
                    None,
                )
            }),
            (None, None)
                if adoptions.silent.contains(&item.id) && item.status.online && item.status.ip_address.is_some() =>
            {
                Some(shown(
                    AdoptionState::NeedsFactoryReset,
                    Some("It doesn't answer at its factory settings.".into()),
                    None,
                ))
            }
            (None, None) => None,
        };
    };
    let untested = match matched.map(|(_, spec)| spec.support(survey.firmware.as_deref(), survey.deferred)) {
        Some(ModelSupport::Confirmed) => None,
        Some(ModelSupport::UntestedModel) => Some(UntestedAdoption {
            kind: UntestedKind::UntestedModel,
            warning: "Untested model: adopt anyway, or set it up by hand.".into(),
        }),
        Some(ModelSupport::UntestedFirmware) | None => {
            let warning = match survey.firmware.as_deref() {
                Some(firmware) => {
                    let version = firmware.split('|').next().unwrap_or(firmware).trim();
                    format!("Untested firmware ({version}): adopt anyway, or set it up by hand.")
                }
                None => "Untested firmware: adopt anyway, or set it up by hand.".into(),
            };
            Some(UntestedAdoption { kind: UntestedKind::UntestedFirmware, warning })
        }
    };
    let reachable = item.status.ip_address.is_some() || adoptions.at_factory.contains_key(&hardware_address);
    match (&survey.fresh, failed, adopted) {
        (Ok(()), failed, _) if reachable && survey.deferred => {
            Some(shown(AdoptionState::Offered, failed.or(again), untested))
        }
        (Ok(()), ..) if reachable => Some(shown(AdoptionState::Offered, again, untested)),
        (Ok(()), Some(why), _) => Some(shown(AdoptionState::Failed, Some(why), None)),
        (Ok(()), None, Some(_)) => Some(shown(AdoptionState::Adopted, None, None)),
        (Ok(()), None, None) => None,
        (Err(_), Some(why), _) => Some(shown(AdoptionState::Failed, Some(why), None)),
        (Err(_), None, Some(_)) => Some(shown(AdoptionState::Adopted, None, None)),
        (Err(why), None, None) => Some(shown(AdoptionState::NeedsFactoryReset, Some(why.clone()), None)),
    }
}

/// How many characters the admin password the appliance gives a switch has: 16, about 79 bits.
pub const PASSWORD_LENGTH: usize = 16;

/// A new admin password for a switch, from `draw`, which draws a random number below the one it is
/// given ([`crate::random::below`]): letters and digits none easily taken for another, as the RADIUS
/// secret's, at least one of each, since a switch may ask for both.
pub fn admin_password(draw: impl FnMut(usize) -> usize) -> String {
    password_of_length(PASSWORD_LENGTH, draw)
}

/// A new admin password respecting a driver's optional maximum password length.
pub fn admin_password_for(max_length: Option<usize>, draw: impl FnMut(usize) -> usize) -> String {
    let length = max_length.unwrap_or(PASSWORD_LENGTH).clamp(2, PASSWORD_LENGTH);
    password_of_length(length, draw)
}

fn password_of_length(length: usize, mut draw: impl FnMut(usize) -> usize) -> String {
    let alphabet = crate::radius::ALPHABET;
    loop {
        let password: String = (0..length).map(|_| char::from(alphabet[draw(alphabet.len())])).collect();
        if password.chars().any(|c| c.is_ascii_digit()) && password.chars().any(|c| c.is_ascii_alphabetic()) {
            return password;
        }
    }
}

/// The name a VLAN gets on an adopted switch: `infrastructure` for the Infrastructure network's,
/// `wrenway-N` for group VLAN N. Unique and plain ASCII.
pub fn vlan_name(vlan: u16, infrastructure: u16) -> String {
    if vlan == infrastructure { "infrastructure".into() } else { format!("wrenway-{vlan}") }
}

/// `state` with every adopted switch `current` has, as `current` has it: a rollback, a revert or a
/// restore keeps the admin password each has now, to before its adoption or an earlier one. What Try again needs (#258),
/// and which upgrade of a device failed (#416), are `current`'s alone: they tell each device as it is now, whatever an older state or a file says.
pub fn kept_from(mut state: State, current: &State) -> State {
    state.adopted.extend(current.adopted.clone());
    state.retries = current.retries.clone();
    state.failed_upgrades = current.failed_upgrades.clone();
    state
}

/// `state` with `hardware_address` adopted, with `password`, and the identity key (TLS certificate
/// or SSH host key) the adoption pinned, if any (#218).
pub fn adopt(state: &mut State, hardware_address: &str, password: &str, pin: Option<String>) {
    state
        .adopted
        .insert(hardware_address.to_ascii_lowercase(), AdoptedSwitch { admin_password: password.to_string(), pin });
}

#[cfg(test)]
mod tests;
