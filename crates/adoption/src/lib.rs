//! The core's adoption interface: the narrow, serialisable contract that every adoption driver
//! crate implements, and that the core uses without knowing any model or channel.
//!
//! Every value crossing [`Driver`], [`Session`] and [`Watch`] is plain, serialisable data so each
//! driver crate can later move into its own `Adoption1` Varlink plugin without redesign.
//! Drivers depend on this crate (and whatever protocol crates they speak), never on `wrenway-core`.

pub mod counters;
pub mod firmware;
pub mod form;
pub mod hearing;
pub mod http;
pub mod manifest;
pub mod random;
pub mod reading;
pub mod registry;
pub mod snmp;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    net::Ipv4Addr,
    path::Path,
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub use counters::{BURST, Counters, STANDS_OUT, StoodOut, rises, stands_out};
pub use firmware::{FirmwareFile, FirmwareNews, FirmwareRelease, FirmwareStep, FirmwareTrouble, Internet, Page};
pub use hearing::{Band, Heard, Hearing, Question, Radio, Told};
pub use jiff::Timestamp;
pub use manifest::{
    DriverManifest, FactoryProbe, FeatureSupport, MacAuthSupport, ManagedOn, ModelPattern, ModelSpec, PortsSupport,
    StepPhase, StepSpec, WifiCapabilities, firmware_token,
};
pub use reading::{ItemReading, Learned, Neighbour, Octets, Poe, PoePower, PortVlans, PortsReading, ReadPort, Station};
pub use registry::{Catalog, DEFAULT_REACHED_WITHIN, Registry};

/// The default SNMP community switches ship with at their factory settings.
const PUBLIC_COMMUNITY: &str = "public";

/// Whether a discovered or adoptable device is a switch or an access point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Switch,
    AccessPoint,
}

/// What the appliance's plan has a port of a switch or access point set to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortRole {
    /// A trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged, no MAB.
    Trunk,
    /// MAC authentication (MAB) against the appliance's RADIUS server.
    Mab,
    /// The LAN untagged, with no MAC authentication.
    Untagged,
    /// Disabled (e.g. a switch or access point in the Black hole is behind it).
    Disabled,
}

/// What an SNMP switch tells of itself with `public`, as it came, that says whether it is at its
/// factory settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// What an SNMP model's system group says as it comes from the factory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Factory {
    pub name: &'static str,
    pub location: &'static str,
    pub contact: &'static str,
}

impl FactorySigns {
    /// Whether these are a switch at `factory`'s settings, and if not, why not, in words.
    pub fn fresh(&self, factory: &Factory) -> Result<(), String> {
        let not = |why: &str| Err(format!("It isn't at its factory settings: {why}."));
        if self.communities.iter().any(|c| c != PUBLIC_COMMUNITY) {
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

/// What a driver read of a device it can adopt before changing anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Survey {
    /// Its firmware, as it tells it; `None` when unreadable or deferred.
    pub firmware: Option<String>,
    /// Whether firmware and factory state are verified on sign-in during adoption (before the first
    /// write) rather than before Adopt is pressed.
    #[serde(default)]
    pub deferred: bool,
    /// Whether it is at its factory settings, and if not, why not.
    pub fresh: Result<(), String>,
}

impl Survey {
    /// A survey for a device whose firmware and factory state cannot be read before sign-in and
    /// are verified during adoption before the first write.
    pub fn deferred() -> Self {
        Self { firmware: None, deferred: true, fresh: Ok(()) }
    }
}

/// What a driver recognised at a factory/fallback address or silent LAN address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recognised {
    /// Model name to record for this device (must match one of the driver's declared [`ModelSpec`]s).
    pub model: String,
    /// Whether it is a switch or an access point.
    pub kind: DeviceKind,
    /// Pinned identity key fingerprint (e.g. TLS certificate or SSH host key SHA-256), if any.
    pub pin: Option<String>,
    /// Optional prefix for the default display name when the device reports no system name
    /// (formatted as `"{prefix} {last_5_mac_chars}"`); `None` falls back to `"Switch"` / `"Access point"`.
    pub name_prefix: Option<String>,
}

/// Why a step failed, in words that say what the device did; and whether it refused the admin
/// password the router kept for it (#296): see [`Failure::refused`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure(pub String, bool);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

impl Failure {
    pub fn new(why: impl Into<String>) -> Failure {
        Failure(why.into(), false)
    }

    /// The device refused the admin password the router kept for it, or locked the router out for
    /// its wrong tries (#296): the router signs in to it with that password no more, until it is
    /// adopted again. Only for a sign-in with the kept password, from the Wi-Fi or the ports loop.
    pub fn refused(why: impl Into<String>) -> Failure {
        Failure(why.into(), true)
    }

    /// Whether it is [`Failure::refused`].
    pub fn was_refused(&self) -> bool {
        self.1
    }
}

/// How a driver reaches one device: its address, the way there (direct or through a HAL relay),
/// and the identity key fingerprint it must show when pinned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    /// Its address: its factory/fallback address while it is at it, or its LAN/Infrastructure address.
    pub at: Ipv4Addr,
    /// How its connections get there: through the HAL's relay while at its factory address,
    /// directly elsewhere.
    pub connector: http::Connector,
    /// The fingerprint of the identity key (TLS certificate or SSH host key) it must show when
    /// pinned. Another is refused before anything is sent.
    pub pin: Option<String>,
}

impl Reach {
    /// At `at`, directly, nothing pinned yet.
    pub fn direct(at: Ipv4Addr) -> Reach {
        Reach { at, connector: http::Connector::direct(), pin: None }
    }
}

/// What the core knows for reaching and authenticating to a device.
///
/// Each driver owns its own factory credentials and sign-in order: the core never passes a factory
/// password.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credentials {
    /// Whether the owner trusts this item (only trusted items receive the router's secrets).
    pub trusted: bool,
    /// Whether `reach` is targeting a factory/fallback address via a HAL relay.
    pub at_factory: bool,
    /// The admin password the router gave this device when adopting it, if adopted.
    pub admin_password: Option<String>,
    /// The router's read-only SNMP community, when trusted and picked.
    pub snmp_community: Option<String>,
    /// The device's expected hardware address (lowercase), for identity checks.
    pub hardware_address: String,
    /// Whether another known device or item holds this IP address.
    pub held_by_another: bool,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("trusted", &self.trusted)
            .field("at_factory", &self.at_factory)
            .field("admin_password", &self.admin_password.as_ref().map(|_| "[redacted]"))
            .field("snmp_community", &self.snmp_community.as_ref().map(|_| "[redacted]"))
            .field("hardware_address", &self.hardware_address)
            .field("held_by_another", &self.held_by_another)
            .finish()
    }
}

/// Outcome of reading a device over its driver's channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverRead {
    /// Wiring, ports, VLANs and Wi-Fi stations, when read.
    pub reading: Option<ItemReading>,
    /// Adoption readiness survey, when trusted and readable without changing anything.
    pub survey: Option<Survey>,
    /// Which credentials the device accepted.
    pub auth: ReadAuth,
}

impl DriverRead {
    pub fn no_answer(why: impl Into<String>) -> Self {
        Self { reading: None, survey: None, auth: ReadAuth::NoAnswer(why.into()) }
    }
}

/// Which credentials a device accepted when read by its driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", content = "why", rename_all = "snake_case")]
pub enum ReadAuth {
    /// Answered with the router's own credentials (kept password or router's SNMP community).
    Own,
    /// Answered with factory credentials or an unauthenticated factory check.
    Factory,
    /// Answered, but refused both the router's and factory credentials (set up elsewhere). Read with
    /// the admin password the router kept for it, also when it locked the router out for its wrong
    /// tries: the router signs in with that password no more (#296).
    Refused(String),
    /// Showed a different identity key (TLS certificate or SSH host key) than pinned; nothing was sent.
    OtherPin,
    /// Did not answer right now.
    NoAnswer(String),
}

/// Why a driver's check of an item failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverCheckFailure {
    pub reason: DriverCheckReason,
    pub why: String,
}

/// What failed a driver's check of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverCheckReason {
    NoAnswer,
    SomethingElse,
    Public,
    Writes,
    Pin,
    /// It refused the admin password the router kept for it, or locked the router out for its wrong
    /// tries: the router signs in with that password no more (#296).
    Password,
}

/// Why a device wasn't signed in to over its driver's channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", content = "why", rename_all = "snake_case")]
pub enum Unread {
    /// It answered, but refused the password.
    Password,
    /// It showed a different identity key (TLS certificate or SSH host key) than the one pinned for
    /// it: nothing was sent.
    OtherPin,
    /// It didn't answer, or not in a way that reads: why.
    NoAnswer(String),
}

/// Everything the core knows for adopting one device: plain, serialisable data.
///
/// A driver uses only the fields its device needs (for example, an access point without switch
/// ports ignores `port_roles`, and a device without SNMP ignores `snmp_community`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionPlan {
    /// Lowercase hardware address of the device being adopted.
    pub hardware_address: String,
    /// The router on the Infrastructure network, for devices that restrict management or SNMP by
    /// station address.
    pub station: Ipv4Addr,
    /// The Infrastructure network's VLAN ID, where management moves.
    pub infrastructure_vlan: u16,
    /// Every VLAN to carry (group VLANs and the Infrastructure VLAN), each with a plain ASCII name.
    pub vlans: Vec<(u16, String)>,
    /// Each port's role in the wiring plan (empty when unknown before inspect, or on devices
    /// without switch ports).
    pub port_roles: BTreeMap<u32, PortRole>,
    /// The new admin password the router picked for this device (respecting `password_max_length`).
    pub admin_password: String,
    /// The router's read-only SNMP community, when picked (for drivers that configure SNMP).
    pub snmp_community: Option<String>,
    /// When the adoption started, from the HAL's clock.
    pub started: jiff::Timestamp,
    /// The password on the device's label, as the owner typed it at Adopt, for drivers that declare
    /// [`DriverManifest::asks_label_password`]; `None` otherwise.
    #[serde(default)]
    pub label_password: Option<String>,
}

impl fmt::Debug for AdoptionPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdoptionPlan")
            .field("hardware_address", &self.hardware_address)
            .field("station", &self.station)
            .field("infrastructure_vlan", &self.infrastructure_vlan)
            .field("vlans", &self.vlans)
            .field("port_roles", &self.port_roles)
            .field("admin_password", &"[redacted]")
            .field("snmp_community", &self.snmp_community.as_ref().map(|_| "[redacted]"))
            .field("started", &self.started)
            .field("label_password", &self.label_password.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

/// What one driver adoption step produced for the core.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepOutcome {
    /// Wiring read during this step (for example, when only signing in exposes a switch's address
    /// table), which the core incorporates and uses to refresh [`AdoptionPlan::port_roles`].
    pub reading: Option<ItemReading>,
    /// Whether this step verified and set `plan.admin_password` on the device.
    pub password_set: bool,
    /// Whether a verified password change persists even if a later step fails (so the core keeps it
    /// in memory for recovery until restart).
    pub password_persists: bool,
}

/// What Try again found where it signed in to a device whose adoption failed (#258).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "found", rename_all = "snake_case")]
pub enum Resumed {
    /// As the failed adoption left it, or near: Try again skips each step that reads back as done.
    /// `password`: it took [`AdoptionPlan::admin_password`], so its password step is done.
    AsLeft { password: bool },
    /// Back at its factory settings: the adoption starts over, from its first step.
    Reset,
    /// It can't be signed in to for now, such as while it locks sign-in after too many wrong
    /// passwords: `why`. Nothing is guessed, and Try again stays offered for later.
    NotNow { why: String },
}

/// The household Wi-Fi specification as generic, serialisable data handed to an access point driver
/// for reconciliation. Assumes neither RADIUS nor UCI: a driver takes what its model can use to put
/// each device on its group's VLAN, `radius` or `stations`, or neither.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HouseholdWifi {
    /// Shared household Wi-Fi network name (SSID).
    pub name: String,
    /// Shared household Wi-Fi password.
    pub password: String,
    /// Whether the appliance is activated and the Wi-Fi should be broadcast.
    pub active: bool,
    /// Access-group VLAN IDs (excluding VLAN 1 and the Infrastructure VLAN) for drivers that place
    /// stations on group VLANs.
    pub group_vlans: Vec<u16>,
    /// The appliance's RADIUS server details, when configured, for drivers that assign group VLANs
    /// through RADIUS.
    pub radius: Option<RadiusServer>,
    /// The group VLAN of each device the appliance knows, for drivers that hand an access point the
    /// list itself instead of having it ask RADIUS (#434).
    #[serde(default)]
    pub stations: Vec<PlacedStation>,
    /// The VLAN of any device not in `stations`: Untrusted's.
    #[serde(default)]
    pub default_vlan: Option<u16>,
    /// Stations that recently moved access groups and should be disconnected so they rejoin in
    /// their new group.
    pub moved_stations: Vec<MovedStation>,
}

impl fmt::Debug for HouseholdWifi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HouseholdWifi")
            .field("name", &self.name)
            .field("password", &"[redacted]")
            .field("active", &self.active)
            .field("group_vlans", &self.group_vlans)
            .field("radius", &self.radius)
            .field("stations", &self.stations)
            .field("default_vlan", &self.default_vlan)
            .field("moved_stations", &self.moved_stations)
            .finish()
    }
}

/// RADIUS server address and shared secret on the Infrastructure network.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RadiusServer {
    pub address: Ipv4Addr,
    pub secret: String,
}

impl fmt::Debug for RadiusServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RadiusServer").field("address", &self.address).field("secret", &"[redacted]").finish()
    }
}

/// One device's place: its group's VLAN.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedStation {
    /// Lowercase hardware address.
    pub hardware_address: String,
    pub vlan: u16,
}

/// One Wi-Fi client that moved access groups and should be disconnected briefly so it re-evaluates
/// its group placement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedStation {
    /// Lowercase hardware address.
    pub hardware_address: String,
    /// Remaining milliseconds to prevent an immediate cached rejoin on the old group.
    pub ban_ms: u64,
}

/// Result of reconciling [`HouseholdWifi`] on one adopted access point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiApplied {
    /// Whether the access point's configuration differed and had to be updated (used by the core
    /// to detect restored hand edits).
    pub changed: bool,
    /// Whether per-group VLAN separation is active on this unit (`false` means group subnets
    /// only, with weaker separation).
    pub group_vlans: bool,
    /// Whether fast handover (802.11r) is active on this unit.
    pub fast_handover: bool,
}

/// What an adopted switch's ports and VLANs are to be, as the plan has them now (#259), handed to its
/// driver ([`Driver::configure_ports`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortsPlan {
    /// Every VLAN a trunk carries tagged (each group VLAN and the Infrastructure VLAN), each with a
    /// plain ASCII name. A VLAN no longer in it is left as it is.
    pub vlans: Vec<(u16, String)>,
    /// The Infrastructure network's VLAN, where its management is.
    pub infrastructure_vlan: u16,
    /// Each port's role.
    pub port_roles: BTreeMap<u32, PortRole>,
    /// The port the router reaches it by: a trunk, never taken off the Infrastructure VLAN.
    pub uplink: u32,
    /// The ports whose PoE the owner turned off (#237); every other port with PoE has it on. Only for a
    /// model whose driver sets PoE ([`ModelSpec::poe`]); any other leaves it.
    #[serde(default)]
    pub poe_off: BTreeSet<u32>,
}

impl PortsPlan {
    /// Whether this plan keeps the switch's own management on the way the router reaches it by: its
    /// uplink a trunk, which carries the Infrastructure VLAN. If not, why not, in words; a driver
    /// sets nothing then.
    pub fn keeps_its_way(&self) -> Result<(), Failure> {
        let uplink = self.uplink;
        if self.port_roles.get(&uplink) != Some(&PortRole::Trunk) {
            return Err(Failure::new(format!(
                "port {uplink} is its way to the router, and the change would take its management off it"
            )));
        }
        if !self.vlans.iter().any(|(vlan, _)| *vlan == self.infrastructure_vlan) {
            return Err(Failure::new(format!(
                "the change would take the management network (VLAN {}) off its way to the router",
                self.infrastructure_vlan
            )));
        }
        Ok(())
    }
}

/// What setting an adopted switch's ports to a [`PortsPlan`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortsApplied {
    /// Whether anything differed and had to be set: a hand edit put back, or the plan changed.
    pub changed: bool,
}

/// Where a device's web UI answers (used by drivers that speak HTTP/HTTPS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPorts {
    pub https: u16,
    pub http: u16,
}

impl WebPorts {
    /// Real hardware: 443 and 80.
    pub const STANDARD: WebPorts = WebPorts { https: 443, http: 80 };
    /// The hardware simulator's devices: ports anyone may bind.
    pub const DEVELOPMENT: WebPorts = WebPorts { https: 1443, http: 1080 };
}

/// How long a driver waits for device responses and read-backs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timing {
    /// For a write to show when it is read back.
    pub read_back: Duration,
    /// Between two reads back.
    pub poll: Duration,
    /// For each answer from the device.
    pub answer: Duration,
}

impl Timing {
    pub const REAL: Timing =
        Timing { read_back: Duration::from_secs(10), poll: Duration::from_millis(250), answer: Duration::from_secs(5) };
}

/// One adoption driver: handles one family of switch or access point models.
#[async_trait::async_trait]
pub trait Driver: Send + Sync {
    /// The models, probes, adoption steps, and capabilities this driver declares.
    fn manifest(&self) -> DriverManifest;

    /// Reads wiring, ports, VLANs, stations and (when trusted and at factory settings) adoption
    /// survey over whichever channel and credentials this driver owns.
    async fn read(&self, reach: &Reach, creds: &Credentials) -> DriverRead;

    /// Whether it reads a device's ports alone ([`Driver::read_ports`]), lightly enough for every few
    /// seconds while a page watches it (#340).
    fn reads_ports(&self) -> bool {
        false
    }

    /// Reads only each port's link, PoE and byte counters (#340), over the channel [`Driver::read`]
    /// reads it over, never signing in with a factory password: `None` when it doesn't answer, or
    /// this driver has no such read ([`Driver::reads_ports`]).
    async fn read_ports(&self, _reach: &Reach, _creds: &Credentials) -> Option<PortsReading> {
        None
    }

    /// Verifies that the router can manage or monitor the device reached by `reach` with the
    /// router's credentials `creds`.
    async fn check(&self, reach: &Reach, creds: &Credentials) -> Result<(), DriverCheckFailure>;

    /// An adoption session for the device reached by `reach`, step by step.
    async fn session(&self, reach: &Reach) -> Box<dyn Session>;

    /// Recognises a device at a factory/fallback address or silent LAN address.
    async fn recognise(&self, _reach: &Reach) -> Result<Recognised, String> {
        Err("its driver finds nothing without SNMP".into())
    }

    /// Recognises a device by the hostname it asked DHCP for alone, sending it nothing: for models
    /// with nothing to ask before sign-in. `None` for a hostname that names none of its models.
    fn recognise_hostname(&self, _hostname: &str) -> Option<Recognised> {
        None
    }

    /// Reconciles the household Wi-Fi on an adopted access point. Returns `Ok(None)` when the
    /// access point did not answer right now.
    async fn configure_wifi(
        &self,
        _reach: &Reach,
        _password: &str,
        _wifi: &HouseholdWifi,
    ) -> Result<Option<WifiApplied>, Failure> {
        Err(Failure::new("this driver cannot configure Wi-Fi"))
    }

    /// Sets an adopted switch's ports and VLANs to `plan` (#259), over its own channel, signed in with
    /// what the router kept for it (`creds`): it reads them back, sets only what differs, adds
    /// whatever a port gains before it takes away what it loses, and never takes the uplink off the
    /// Infrastructure VLAN ([`PortsPlan::keeps_its_way`]). `Ok(None)` when it didn't answer right
    /// now; a failure when it answered but refused, or its model can't take the change.
    async fn configure_ports(
        &self,
        _reach: &Reach,
        _creds: &Credentials,
        _plan: &PortsPlan,
    ) -> Result<Option<PortsApplied>, Failure> {
        Err(Failure::new("its driver doesn't set its ports"))
    }

    /// What there is to know of the firmware of the device at `reach`, a `model` (#416): the version it
    /// runs, and which newer ones its maker has out for it. `running` is what its last reading told
    /// ([`ItemReading::firmware`]), `None` for one whose readings don't: a driver that can tell only by
    /// signing in does so here, where it is asked rarely.
    async fn firmware_news(
        &self,
        _reach: &Reach,
        _creds: &Credentials,
        _model: &str,
        running: Option<&str>,
        _internet: &dyn Internet,
    ) -> Result<FirmwareNews, FirmwareTrouble> {
        Ok(FirmwareNews { running: running.map(str::to_string), newer: None })
    }

    /// Where the file of `version`, one of [`Driver::firmware_news`]'s, is for this very device. It may
    /// take minutes, where its maker builds it first.
    async fn firmware_file(
        &self,
        _reach: &Reach,
        _creds: &Credentials,
        _model: &str,
        _version: &str,
        _internet: &dyn Internet,
    ) -> Result<FirmwareFile, FirmwareTrouble> {
        Err(FirmwareTrouble::Device(Failure::new("its driver doesn't install firmware")))
    }

    /// Hands the device at `reach` the fetched `file`, keeping its settings and the router's password,
    /// and answers once it says it installs it: it restarts into it by itself. A failure is one before
    /// that: the device runs on as it was. The driver may write beside `file`, which the core empties.
    async fn install_firmware(&self, _reach: &Reach, _creds: &Credentials, _file: &Path) -> Result<(), Failure> {
        Err(Failure::new("its driver doesn't install firmware"))
    }

    /// Has an adopted unit serve one direction of a speed test (#417), signed in with the `password` the
    /// router gave it: an iperf3 server at its address, on the port it answers with, which ends by
    /// itself after one run, or when none comes within seconds. It installs what it serves with first,
    /// where that is missing. Only for a model that says so ([`ModelSpec::speed_test`]).
    async fn serve_speed_test(&self, _reach: &Reach, _password: &str) -> Result<u16, Failure> {
        Err(Failure::new("its driver measures no speed"))
    }

    /// Signs in to an adopted access point with the `password` the router gave it, to ask the devices
    /// on its Wi-Fi what they hear (#421), with what it asks with put in place first. Only for a model
    /// that says so ([`WifiCapabilities::measures_coverage`]).
    async fn hearing(&self, _reach: &Reach, _password: &str) -> Result<Box<dyn Hearing>, Failure> {
        Err(Failure::new("its driver asks no device what it hears"))
    }

    /// Opens a counter-watching session for locating devices behind switches without a readable
    /// forwarding table. Returns `Ok(None)` when not needed.
    async fn watch(&self, _reach: &Reach, _creds: &Credentials) -> Result<Option<Box<dyn Watch>>, Unread> {
        Ok(None)
    }

    /// A burst of at least [`BURST`] frames toward a device reached at its factory address,
    /// signing in to nothing.
    async fn burst(&self, _reach: &Reach) {}
}

/// A switch's ports' counters, read again and again in one signed-in session.
#[async_trait::async_trait]
pub trait Watch: Send {
    async fn counters(&mut self) -> Result<Counters, Failure>;
}

/// An adoption under way. Each step declared in [`ModelSpec::steps`] runs in order via
/// [`Session::run_step`]. Where a separate save is possible, commit steps run after the router has
/// reached the new management address on the Infrastructure network.
#[async_trait::async_trait]
pub trait Session: Send {
    /// Runs one step declared in [`ModelSpec::steps`] by its `step_id`.
    async fn run_step(&mut self, step_id: &str, plan: &AdoptionPlan, at: Ipv4Addr) -> Result<StepOutcome, Failure>;

    /// Try again after a failed adoption (#258): signs in to the device as that adoption left it, with
    /// [`AdoptionPlan::admin_password`], the password it set (or the one it would have set), over the
    /// identity key pinned in the session's [`Reach`], and only when the device refuses that one, with
    /// its factory credentials. `Err` when it doesn't answer, or answers as something this driver
    /// doesn't recognise: Try again stops there, without guessing.
    async fn resume(&mut self, _plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        Err(Failure::new("its driver can't pick an adoption up again"))
    }

    /// Whether step `step_id`, declared [`StepSpec::reads_back`], reads back as done in the session
    /// [`Session::resume`] signed in to: `Ok(false)` only where running it now is safe, and `Err` where
    /// it is neither done nor safe to run, such as half done, which stops Try again there.
    async fn done(&mut self, step_id: &str, _plan: &AdoptionPlan, _at: Ipv4Addr) -> Result<bool, Failure> {
        Err(Failure::new(format!("its step {step_id} can't be read back")))
    }

    /// Whether the device answers at its new management address `at` after moving.
    async fn answers(&mut self, at: Ipv4Addr, plan: &AdoptionPlan) -> bool;

    /// Undoes changes after a failed step; returns `false` when the owner must recover it by hand.
    async fn undo(&mut self, at: Ipv4Addr) -> bool;

    /// What became of it after a failed adoption, as the end of a sentence after "Nothing was
    /// saved on it: " or "Recovery could not be verified. ".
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

    /// Releases an exclusive management session, including after a failed step.
    async fn close(&mut self) {}

    /// Whether the device refused the password on its label ([`AdoptionPlan::label_password`]) in
    /// this adoption: the core refuses that password again at once, without asking the device.
    fn label_refused(&self) -> bool {
        false
    }

    /// The fingerprint of the identity key (TLS certificate or SSH host key) pinned during
    /// adoption, if any.
    fn pinned(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn household_wifi_and_credentials_redact_secrets_in_debug() {
        let wifi = HouseholdWifi {
            name: "Home Wi-Fi".into(),
            password: "super-secret-password".into(),
            active: true,
            group_vlans: vec![10, 20],
            radius: Some(RadiusServer { address: Ipv4Addr::new(192, 0, 2, 1), secret: "radius-secret-value".into() }),
            stations: vec![],
            default_vlan: Some(20),
            moved_stations: vec![],
        };
        let printed = format!("{wifi:?}");
        assert!(!printed.contains("super-secret-password"), "{printed}");
        assert!(!printed.contains("radius-secret-value"), "{printed}");
        assert!(printed.contains("Home Wi-Fi"), "{printed}");

        let creds = Credentials {
            trusted: true,
            at_factory: false,
            admin_password: Some("admin-secret".into()),
            snmp_community: Some("snmp-secret".into()),
            hardware_address: "02:00:00:00:00:01".into(),
            held_by_another: false,
        };
        let printed = format!("{creds:?}");
        assert!(!printed.contains("admin-secret"), "{printed}");
        assert!(!printed.contains("snmp-secret"), "{printed}");

        let plan = AdoptionPlan {
            hardware_address: "02:00:00:00:00:01".into(),
            station: Ipv4Addr::new(192, 0, 2, 1),
            infrastructure_vlan: 99,
            vlans: vec![],
            port_roles: BTreeMap::new(),
            admin_password: "plan-password".into(),
            snmp_community: Some("plan-community".into()),
            started: Timestamp::UNIX_EPOCH,
            label_password: Some("label-secret".into()),
        };
        let printed = format!("{plan:?}");
        assert!(!printed.contains("plan-password"), "{printed}");
        assert!(!printed.contains("plan-community"), "{printed}");
        assert!(!printed.contains("label-secret"), "{printed}");
    }
}
