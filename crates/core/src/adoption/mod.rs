//! Adoption (#205): the appliance sets up a factory-fresh switch itself, rather than the owner by
//! hand, once the owner chooses to (`POST /infrastructure/{id}/adopt`). ADR 0005 says why it is
//! shaped so.
//!
//! - **Which switches.** A trusted switch reached by cable with a driver in its profile.
//!   The GS1900 offers its factory signs over SNMP. A GS108T v1 exposes only its login
//!   form, so the checks wait for Inspect. Neither tries the password before Adopt.
//! - **The order** ([`crate::resources::AdoptionStep`]). Check the way up, inspect without
//!   changes, create VLANs, set ports, rotate credentials and move management last.
//!   Require the tagged reply before declaring success. A GS1900 can discard unsaved
//!   changes and OpenWrt has a rollback timer. A GS108T saves each step immediately,
//!   so a partial adoption may need a factory reset ([`Session::recovery`]).
//! - **Credentials.** The admin password the appliance picks ([`admin_password`]) is kept in the
//!   state ([`crate::state::AdoptedSwitch`]), as the RADIUS secret and the SNMP community are, never
//!   logged, and kept across a rollback, a revert and a restore ([`kept_from`]).
//! - **Drivers.** A model's channels, its SNMP agent and its web UI, are behind [`Driver`] and
//!   [`Session`], so another model is one more driver; the engine runs the order
//!   in `engine/adopting.rs`. See [`gs1900`], [`gs108t`] and [`openwrt`].
//!
//! What the engine read of each switch for adoption is live state, in memory ([`Adoptions`]); what
//! clients see of it is [`annotate`]d onto each item.

pub mod form;
pub mod gs108t;
pub mod gs1900;
pub mod http;
pub mod openwrt;
pub mod ubus;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    sync::Arc,
    time::Duration,
};

use crate::{
    profiles,
    resources::{Adoption, AdoptionState, Infrastructure, JobId, PortRole},
    state::{AdoptedSwitch, InfrastructureId, InfrastructureKind, State},
};

/// What a switch tells of itself over SNMP with `public`, as it came, that says whether it is at its
/// factory settings (`research/gs1900-adoption`, section 4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactorySigns {
    /// Whether `public` may write: a write of `sysLocation` as it is was taken. `None` when it
    /// can't be told.
    pub public_writes: Option<bool>,
    /// Every community it answers, as its community table lists them.
    pub communities: Vec<String>,
    /// Its static VLANs.
    pub vlans: Vec<u16>,
    /// Every PVID any of its ports has.
    pub pvids: BTreeSet<u16>,
    pub name: Option<String>,
    pub location: Option<String>,
    pub contact: Option<String>,
}

/// What a model's system group says as it comes from the factory.
#[derive(Debug, Clone, Copy)]
pub struct Factory {
    pub name: &'static str,
    pub location: &'static str,
    pub contact: &'static str,
}

impl FactorySigns {
    /// Whether these are a switch at `factory`'s settings, and if not, why not, in words.
    pub fn fresh(&self, factory: &Factory) -> Result<(), String> {
        let not = |why: &str| Err(format!("It isn't at its factory settings: {why}."));
        if self.communities.iter().any(|c| c != wrenway_snmp::PUBLIC) {
            return not("it has another SNMP community");
        }
        if self.vlans != [1] {
            return not("it has VLANs besides VLAN 1");
        }
        if self.pvids.iter().any(|p| *p != 1) {
            return not("a port has a PVID other than 1");
        }
        let same = |read: &Option<String>, factory: &str| read.as_deref() == Some(factory);
        if !same(&self.name, factory.name)
            || !same(&self.location, factory.location)
            || !same(&self.contact, factory.contact)
        {
            return not("its name, location or contact was changed");
        }
        if self.public_writes != Some(true) {
            return not("the SNMP community public can't change its settings");
        }
        Ok(())
    }
}

/// What the appliance read of a switch it can adopt, as it answered `public`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Survey {
    /// Its firmware, as it tells it; `None` when it doesn't.
    pub firmware: Option<String>,
    /// Whether it is at its factory settings, and if not, why not.
    pub fresh: Result<(), String>,
}

/// Why a step failed, in words that say what the switch did: "VLAN 20 wasn't made within 10
/// seconds".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Failure {
    pub fn new(why: impl Into<String>) -> Failure {
        Failure(why.into())
    }
}

/// How a driver reaches one switch: its address, the way there, and the certificate it must show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    /// Its address: its factory address while it is at it (#213).
    pub at: Ipv4Addr,
    /// How its connections get there: through the HAL's relay to it while it is at its factory
    /// address, directly elsewhere.
    pub connector: http::Connector,
    /// The fingerprint of the certificate it must show ([`http::fingerprint`]), where one is pinned:
    /// seen when it was found, or kept since its adoption (#218). Another is refused before anything
    /// is sent.
    pub pin: Option<String>,
}

impl Reach {
    /// At `at`, directly, nothing pinned yet.
    pub fn direct(at: Ipv4Addr) -> Reach {
        Reach { at, connector: http::Connector::direct(), pin: None }
    }
}

/// Why a switch read over its driver's own channel (#214) wasn't read, or wasn't signed in to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// It answered, but refused the password.
    Password,
    /// It showed another certificate than the one pinned for it: nothing was sent.
    OtherCertificate,
    /// It didn't answer, or not in a way that reads: why.
    NoAnswer(String),
}

/// A model's adoption driver: what reads a switch for adoption, and starts one.
#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    /// What the switch reached by `reach` tells, as it came (over SNMP with `public`, or signed in
    /// with its first boot's empty password): its firmware, and whether it is at its factory
    /// settings. `None` when it doesn't answer so.
    async fn survey(&self, reach: &Reach) -> Option<Survey>;

    /// An adoption of the switch reached by `reach`, step by step.
    async fn session(&self, reach: &Reach) -> Box<dyn Session>;

    /// Recognise this model at its factory address or lease. Return the certificate
    /// fingerprint (None for HTTP) and device kind, or a reason to leave it alone.
    async fn recognise(&self, _reach: &Reach) -> Result<(Option<String>, InfrastructureKind), String> {
        Err("its driver finds nothing at a factory address".into())
    }

    /// Whether the switch is read and checked over this driver's own channel rather than SNMP
    /// (#214): a model with no SNMP agent.
    fn reads(&self) -> bool {
        false
    }

    /// Update an adopted AP over the same pinned connection used to read it.
    async fn configure_wifi(
        &self,
        _reach: &Reach,
        _password: &str,
        _house: &openwrt::wifi::Household,
    ) -> Result<Option<openwrt::wifi::Applied>, Failure> {
        Err(Failure::new("this driver cannot configure Wi-Fi"))
    }

    /// For a driver that [`Driver::reads`]: whether `password` signs it in, as the check asks.
    async fn signs_in(&self, _reach: &Reach, _password: &str) -> Result<(), Unread> {
        Err(Unread::NoAnswer("it isn't read over its driver's channel".into()))
    }

    /// For a driver that [`Driver::reads`]: what it tells of its wiring, signed in with `password`,
    /// as the SNMP reader gives it ([`crate::readings`]).
    async fn read(&self, _reach: &Reach, _password: &str) -> Result<crate::readings::ItemReading, Unread> {
        Err(Unread::NoAnswer("it isn't read over its driver's channel".into()))
    }

    /// For a driver that [`Driver::reads`]: a session that reads its ports' counters, signed in with
    /// `password`, which a burst toward someone else is watched with (#221, [`crate::locating`]).
    async fn watch(&self, _reach: &Reach, _password: &str) -> Result<Box<dyn Watch>, Unread> {
        Err(Unread::NoAnswer("it isn't read over its driver's channel".into()))
    }

    /// A burst toward the switch `reach` reaches, signing in to nothing: at least
    /// [`crate::locating::BURST`] frames reach it, through every switch on its way (#221).
    async fn burst(&self, _reach: &Reach) {}
}

/// A switch's ports' counters, read again and again in one signed-in session (#221).
#[async_trait::async_trait]
pub trait Watch: Send {
    async fn counters(&mut self) -> Result<crate::locating::Counters, Failure>;
}

/// What a driver can verify or use when inspecting a switch before its first change.
pub struct Inspection {
    pub hardware_address: String,
    /// The router on the Infrastructure network, for switches that restrict SNMP by station.
    pub station: Ipv4Addr,
    pub started: jiff::Timestamp,
}

#[cfg(test)]
impl Inspection {
    pub fn example() -> Self {
        Self {
            hardware_address: "02:00:00:00:00:01".into(),
            station: Ipv4Addr::LOCALHOST,
            started: jiff::Timestamp::UNIX_EPOCH,
        }
    }
}

/// An adoption under way. Each step reads back what it set. Where a separate save is
/// possible it waits until the router has reached the new management address.
#[async_trait::async_trait]
pub trait Session: Send {
    /// Checks, changing nothing, that the switch is as the driver knows it (#210): that it takes its
    /// factory credentials and that what the driver sends it looks as on the firmware it was tested
    /// on. A failure here stops the adoption before its first change.
    /// Returns its wiring when only signing in makes the forwarding table readable.
    async fn inspect(&mut self, context: &Inspection) -> Result<Option<crate::readings::ItemReading>, Failure>;

    /// Makes each of `vlans`, with its name, that it hasn't.
    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<(), Failure>;

    /// Sets each port of `roles` as its role says: a trunk the LAN untagged and every one of `vlans`
    /// tagged; an untagged port (or a MAB one: it does no MAB) the LAN alone; a disabled one off.
    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<(), Failure>;

    /// Signs in with its factory admin password, and sets `password` in its place.
    async fn admin_password(&mut self, password: &str) -> Result<(), Failure>;

    /// A fresh password that fits this model's web interface.
    fn pick_password(&self) -> String {
        admin_password(crate::random::below)
    }

    /// Whether a confirmed password change survives a failed adoption.
    fn password_persists(&self) -> bool {
        false
    }

    /// Adds the community `own`, read-only, then removes `public`.
    async fn community(&mut self, own: &str) -> Result<(), Failure>;

    /// Moves its management onto `vlan`, its address by DHCP. It may answer no more at its address.
    async fn management(&mut self, vlan: u16) -> Result<(), Failure>;

    /// Whether it answers SNMP with the community `own` at `at`.
    async fn answers(&mut self, at: Ipv4Addr, own: &str) -> bool;

    /// Saves its settings or verifies the persistent configuration at its new address.
    async fn save(&mut self, at: Ipv4Addr) -> Result<(), Failure>;

    /// Restarts it, reached at `at` or where it was, so it goes back to its last saved settings;
    /// `false` when it can't, and the owner must bring them back by hand ([`Session::way_back`]).
    async fn undo(&mut self, at: Ipv4Addr) -> bool;

    /// What became of it after a failed adoption, for the owner, as the end of a sentence after
    /// "Nothing was saved on it: ": where [`Session::undo`] did its work (`undone`), and where it
    /// couldn't, what the owner does instead. A switch whose changes hold only until a restart is
    /// power-cycled.
    fn way_back(&self, undone: bool) -> &'static str {
        if undone {
            "it was restarted, back at its factory settings."
        } else {
            "power-cycle it to bring back its factory settings."
        }
    }

    /// The full recovery message, including whether changes persist.
    fn recovery(&self, undone: bool) -> String {
        if undone {
            format!("Nothing was saved on it: {}", self.way_back(true))
        } else {
            format!("Recovery could not be verified. {}", self.way_back(false))
        }
    }

    /// Releases an exclusive management session, including after a failed inspection.
    async fn close(&mut self) {}

    /// The fingerprint of the certificate the adoption pinned, where it reached the switch over
    /// HTTPS: kept with the adopted switch (#218).
    fn pinned(&self) -> Option<String> {
        None
    }
}

/// The drivers there are, by [`profiles::Driver`].
pub trait Drivers: Send + Sync {
    fn driver(&self, driver: profiles::Driver) -> Option<Arc<dyn Driver>>;

    /// How long the appliance waits for an adopted switch to answer on the Infrastructure VLAN once
    /// its management moved there: the bench switch had its lease within 15 seconds.
    fn reached_within(&self) -> Duration {
        Duration::from_secs(90)
    }

    /// The ports a switch's web UI is reached on: the HAL's relay to one at its factory address is
    /// asked for its HTTPS port (#213).
    fn web(&self) -> WebPorts {
        WebPorts::STANDARD
    }
}

/// Where a switch's web UI answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebPorts {
    pub https: u16,
    pub http: u16,
}

impl WebPorts {
    /// A switch's: 443 and 80.
    pub const STANDARD: WebPorts = WebPorts { https: 443, http: 80 };
    /// The hardware simulator's switches': ports anyone may bind.
    pub const DEVELOPMENT: WebPorts = WebPorts { https: 1443, http: 1080 };
}

/// How long a driver waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// For a write to show when it is read back: a GS1900's take 0.5 to 4 seconds.
    pub read_back: Duration,
    /// Between two reads back.
    pub poll: Duration,
    /// For each answer, over SNMP or its web UI.
    pub answer: Duration,
}

impl Timing {
    pub const REAL: Timing =
        Timing { read_back: Duration::from_secs(10), poll: Duration::from_millis(250), answer: Duration::from_secs(5) };
}

/// The drivers of the appliance itself: each model's, reached on these ports.
pub struct Real {
    pub snmp_port: u16,
    pub web: WebPorts,
    pub timing: Timing,
}

impl Drivers for Real {
    fn driver(&self, driver: profiles::Driver) -> Option<Arc<dyn Driver>> {
        match driver {
            profiles::Driver::Gs108t => {
                Some(Arc::new(gs108t::Gs108t { web: self.web, timing: self.timing, snmp_port: self.snmp_port }))
            }
            profiles::Driver::Gs1900 => {
                Some(Arc::new(gs1900::Gs1900 { snmp_port: self.snmp_port, web: self.web, timing: self.timing }))
            }
            profiles::Driver::OpenWrt => Some(Arc::new(openwrt::OpenWrt {
                web: self.web,
                timing: self.timing,
                rollback: openwrt::OpenWrt::ROLLBACK,
            })),
        }
    }

    fn web(&self) -> WebPorts {
        self.web
    }
}

/// What the engine read and did for adoption since it started: live state, in memory.
#[derive(Debug, Clone, Default)]
pub struct Adoptions {
    /// An AP answered but could not verify the new credentials.
    pub moved_stations: BTreeMap<InfrastructureId, BTreeMap<String, tokio::time::Instant>>,
    pub rejected_wifi: BTreeSet<InfrastructureId>,
    pub radios: BTreeMap<InfrastructureId, (crate::state::WifiSpec, crate::resources::RadioStatus)>,
    /// What each switch it can adopt told when last read with `public`.
    pub surveys: BTreeMap<InfrastructureId, Survey>,
    /// The adoption under way, if any: one at a time.
    pub running: Option<(InfrastructureId, JobId)>,
    /// The last adoption of each switch that ended, with why it failed, if it did.
    pub ended: BTreeMap<InfrastructureId, (JobId, Option<String>)>,
    /// Verified credentials for switches that saved a password before a later
    /// failure. Kept only in memory. AdoptedSwitch also redacts its Debug output.
    pub recovery: BTreeMap<InfrastructureId, Arc<AdoptedSwitch>>,
    /// The switches that answered the router's own community when last read: set up already.
    pub own: BTreeSet<InfrastructureId>,
    /// The switches that answered no community when last read: neither `public`, as at the factory,
    /// nor the router's own; or, read over their driver's own channel, took neither their factory
    /// password nor the router's.
    pub silent: BTreeSet<InfrastructureId>,
    /// The hardware addresses (lowercase) recognised at a factory address by the latest probe of it
    /// (#213), each with that address: reached there through the HAL's relay.
    pub at_factory: BTreeMap<String, Ipv4Addr>,
    /// Each device that answered at a factory address but wasn't recognised (#213), by hardware
    /// address, with why: logged once, and left alone.
    pub left_alone: BTreeMap<String, String>,
    /// The certificate each switch found at a factory address showed when it was first recognised,
    /// by hardware address: pinned for every later connection to it until its adoption keeps it
    /// (#218).
    pub pins: BTreeMap<String, String>,
}

/// Each trusted switch reached by cable whose model the appliance can adopt, with its adoption as
/// clients see it (`status.adoption`, and `status.adoptable` while it is offered), from what the
/// state keeps (`adopted`) and what the engine read and did (`adoptions`).
///
/// **The order** (#221): switches are adopted nearest the router first. One offered waits
/// ([`AdoptionState::Placing`]) while `wiring` places it, or another switch or access point on its
/// box port, nowhere, and comes after another ([`AdoptionState::AfterAnother`]) while a switch
/// between it and the router hasn't passed its check, named nearest the router first. A switch
/// farther out adopted first would move its management onto the Infrastructure VLAN behind a switch
/// that doesn't carry it yet, and one nearer adopted before what is behind it is placed would get its
/// ports' roles wrong.
pub fn annotate(
    items: &mut [Infrastructure],
    state: &State,
    adoptions: &Adoptions,
    tagged: &BTreeSet<String>,
    wiring: &crate::wiring::Wiring,
) {
    for item in items.iter_mut() {
        item.status.adoption = adoption_of(item, state, adoptions, tagged).map(Box::new);
    }
    let waits: Vec<Option<(AdoptionState, String)>> = items
        .iter()
        .map(|item| match &item.status.adoption {
            Some(a) if a.state == AdoptionState::Offered => in_order(item, items, wiring),
            _ => None,
        })
        .collect();
    for (item, waits) in items.iter_mut().zip(waits) {
        if let (Some(adoption), Some((state, why))) = (item.status.adoption.as_mut(), waits) {
            adoption.state = state;
            adoption.why = Some(why);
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
        if let Some(switch) = items.iter().find(|i| i.id == *other)
            && switch.status.ports.is_empty()
            && switch.status.adoption.as_ref().is_some_and(|a| a.state == AdoptionState::NeedsFactoryReset)
        {
            return Some((
                AdoptionState::Placing,
                format!(
                    "The router hears both switches on port {port} but can't read the ports on {}. Check its setup to locate this switch.",
                    switch.spec.name
                ),
            ));
        }
    }
    // Its way up, nearest it first, and the box port at its end.
    let mut way = Vec::new();
    let mut at = item.id.clone();
    let port = loop {
        let Some(link) = wiring.links.iter().find(|l| l.ends[1].item == at) else { return placing("it".into()) };
        let up = &link.ends[0];
        if up.item == crate::wiring::appliance() {
            break up.port;
        }
        if way.contains(&up.item) || way.len() > items.len() {
            return placing("it".into());
        }
        way.push(up.item.clone());
        at = up.item.clone();
    };
    if let Some((other, _)) = wiring.unplaced.iter().find(|(_, on)| Some(*on) == port) {
        return placing(named(other));
    }
    let first = way.iter().rev().find_map(|id| {
        let up = items.iter().find(|i| i.id == *id)?;
        (up.status.check != Some(Check::Passed)).then_some(up)
    })?;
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
    Some((AdoptionState::AfterAnother, format!("{what} {} first.", first.spec.name)))
}

/// `tagged`: the hardware addresses the box drops tagged frames from now (#192), lowercase.
fn adoption_of(
    item: &Infrastructure,
    state: &State,
    adoptions: &Adoptions,
    tagged: &BTreeSet<String>,
) -> Option<Adoption> {
    let managed_ap =
        item.spec.kind == InfrastructureKind::AccessPoint && item.status.model.as_deref() == Some(profiles::OPENWRT_AP);
    if (!managed_ap && item.spec.kind != InfrastructureKind::Switch)
        || item.spec.trusted != Some(true)
        || item.spec.black_hole == Some(true)
        || item.status.over_wifi
    {
        return None;
    }
    let profile = profiles::adoption(item.status.model.as_deref());
    // One nothing could read, of a model nobody knows: heard on its port by its LLDP or its tagged
    // frames alone, at no address (#207), or silent at one. It may be one the router adopts.
    let unread = item.status.model.is_none()
        && (item.status.ip_address.is_none() || (adoptions.silent.contains(&item.id) && item.status.online));
    if profile.is_none() && !unread {
        return None;
    }
    let hardware_address = item.status.hardware_address.as_deref()?.to_ascii_lowercase();
    let adopted = state.adopted.get(&hardware_address);
    let survey = adoptions.surveys.get(&item.id);
    let ended = adoptions.ended.get(&item.id);
    let failed = ended.and_then(|(_, why)| why.clone());
    let running = adoptions.running.as_ref().filter(|(id, _)| *id == item.id).map(|(_, job)| job.clone());
    let radio = (managed_ap && adopted.is_some() && state.activated).then(|| {
        let last = adoptions.radios.get(&item.id);
        let mut status = last.map(|(_, s)| s.clone()).unwrap_or(crate::resources::RadioStatus {
            current: false,
            group_vlans: None,
            restored: false,
        });
        if last.map(|(spec, _)| spec) != state.wifi.as_ref() {
            status.current = false;
            status.restored = false;
        }
        status
    });
    let shown = |state: AdoptionState, why: Option<String>| Adoption {
        radio: radio.clone(),
        state,
        why,
        recovery_password_available: adoptions.recovery.contains_key(&item.id) && running.is_none(),
        firmware: survey.and_then(|s| s.firmware.clone()),
        job: running.clone().or_else(|| ended.map(|(job, _)| job.clone())),
        user: profile.filter(|p| !p.user.is_empty()).map(|p| p.user.to_string()),
    };
    if running.is_some() {
        return Some(shown(AdoptionState::Adopting, None));
    }
    // Adopted, and it still signs in at its address with what the router kept: whatever answers at a
    // factory address with its hardware address isn't offered in its place (#213).
    if adopted.is_some() && adoptions.own.contains(&item.id) && failed.is_none() {
        return Some(shown(AdoptionState::Adopted, None));
    }
    // A GS108T exposes only a login form until the owner presses Adopt. Its firmware,
    // settings and wiring are checked during Inspect, before its first persistent write.
    if profile.is_some_and(|p| p.driver == profiles::Driver::Gs108t)
        && (adoptions.at_factory.contains_key(&hardware_address)
            || (item.status.online
                && item.status.ip_address.is_some()
                && !adoptions.own.contains(&item.id)
                && (adopted.is_none() || adoptions.silent.contains(&item.id))))
    {
        return Some(shown(AdoptionState::Offered, failed));
    }
    let Some(survey) = survey else {
        return match (failed, adopted) {
            (Some(why), _) => Some(shown(AdoptionState::Failed, Some(why))),
            (None, Some(_)) => Some(shown(AdoptionState::Adopted, None)),
            (None, None) if adoptions.own.contains(&item.id) => Some(shown(
                AdoptionState::NeedsFactoryReset,
                Some("It is set up already: it answers the router's SNMP community.".into()),
            )),
            // Found at its factory address (#213), it answered there, but took neither its first
            // boot's empty password nor the router's.
            (None, None) if adoptions.silent.contains(&item.id) && profile.is_some_and(|p| p.found_at.is_some()) => {
                Some(shown(
                    AdoptionState::NeedsFactoryReset,
                    Some(
                        "It isn't at its first boot: it takes neither its first boot's password nor the router's."
                            .into(),
                    ),
                ))
            }
            // At no address, only once it sends tagged on a VLAN its port doesn't carry, which a
            // switch at its factory settings never does: one heard by its LLDP alone may be one at its
            // factory settings that has no lease yet.
            (None, None) if item.status.ip_address.is_none() => tagged.contains(&hardware_address).then(|| {
                shown(
                    AdoptionState::NeedsFactoryReset,
                    Some("It has no address on the LAN, and sends on a VLAN its port doesn't carry.".into()),
                )
            }),
            (None, None)
                if adoptions.silent.contains(&item.id) && item.status.online && item.status.ip_address.is_some() =>
            {
                Some(shown(
                    AdoptionState::NeedsFactoryReset,
                    Some("It doesn't answer the SNMP community public, as it does at its factory settings.".into()),
                ))
            }
            (None, None) => None,
        };
    };
    let untested = match survey.firmware.as_deref() {
        None => {
            Some("Its firmware version can't be read, so the router can't adopt it: set it up by hand.".to_string())
        }
        Some(firmware) if !profile.is_some_and(|p| p.tested(firmware)) => {
            let version = firmware.split('|').next().unwrap_or(firmware).trim();
            Some(format!("Its firmware {version} isn't tested for adoption: set it up by hand."))
        }
        Some(_) => None,
    };
    Some(match (&survey.fresh, untested, failed, adopted) {
        (_, Some(why), ..) => shown(AdoptionState::UntestedFirmware, Some(why)),
        (Ok(()), None, ..) => shown(AdoptionState::Offered, None),
        (Err(_), None, Some(why), _) => shown(AdoptionState::Failed, Some(why)),
        (Err(_), None, None, Some(_)) => shown(AdoptionState::Adopted, None),
        (Err(why), None, None, None) => shown(AdoptionState::NeedsFactoryReset, Some(why.clone())),
    })
}

/// How many characters the admin password the appliance gives a switch has: 16, about 79 bits.
pub const PASSWORD_LENGTH: usize = 16;

/// A new admin password for a switch, from `draw`, which draws a random number below the one it is
/// given ([`crate::random::below`]): letters and digits none easily taken for another, as the RADIUS
/// secret's, at least one of each, since a switch may ask for both.
pub fn admin_password(draw: impl FnMut(usize) -> usize) -> String {
    password_of_length(PASSWORD_LENGTH, draw)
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
/// `wrenway-N` for group VLAN N. Unique, as a GS1900 needs them, and plain ASCII.
pub fn vlan_name(vlan: u16, infrastructure: u16) -> String {
    if vlan == infrastructure { "infrastructure".into() } else { format!("wrenway-{vlan}") }
}

/// `state` with every adopted switch `current` has that it hasn't: a rollback, a revert or a restore
/// to before an adoption keeps the admin password the switch has now.
pub fn kept_from(mut state: State, current: &State) -> State {
    for (address, adopted) in &current.adopted {
        state.adopted.entry(address.clone()).or_insert_with(|| adopted.clone());
    }
    state
}

/// `state` with `hardware_address` adopted, with `password`, and the certificate the adoption pinned,
/// if it reached it over HTTPS (#218).
pub fn adopt(state: &mut State, hardware_address: &str, password: &str, certificate: Option<String>) {
    state.adopted.insert(
        hardware_address.to_ascii_lowercase(),
        AdoptedSwitch { admin_password: password.to_string(), certificate },
    );
}

#[cfg(test)]
mod tests;
