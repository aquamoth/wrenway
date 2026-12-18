//! The core's adoption interface: the narrow, serialisable contract that every adoption driver
//! crate implements, and that the core uses without knowing any model.
//!
//! Every value crossing [`Driver`], [`Session`] and [`Watch`] is plain, serialisable data so each
//! driver crate can later move into its own `Adoption1` Varlink plugin service without redesign.
//! Drivers depend on this crate (and whatever protocol crates they speak), never on `wrenway-core`.

pub mod counters;
pub mod form;
pub mod http;
pub mod manifest;
pub mod random;
pub mod reading;
pub mod registry;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    net::Ipv4Addr,
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub use counters::{BURST, Counters, STANDS_OUT, StoodOut, rises, stands_out};
pub use jiff::Timestamp;
pub use manifest::{
    DriverManifest, FactoryProbe, FeatureSupport, LanProbe, MacAuthSupport, ModelPattern, ModelSpec, ModelSupport,
    WifiCapabilities, firmware_token,
};
pub use reading::{ItemReading, Learned, Neighbour, PortVlans, ReadPort, Station};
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

/// What a switch tells of itself over SNMP with `public`, as it came, that says whether it is at its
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

/// What a model's SNMP system group says as it comes from the factory.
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
    /// Its firmware, as it tells it; `None` when it doesn't.
    pub firmware: Option<String>,
    /// Whether it is at its factory settings, and if not, why not.
    pub fresh: Result<(), String>,
}

/// What a driver recognised at a factory address or silent LAN address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recognised {
    /// Model name to record for this device (must match one of the driver's declared [`ModelSpec`]s).
    pub model: String,
    /// Whether it is a switch or an access point.
    pub kind: DeviceKind,
    /// Pinned credential fingerprint (e.g. TLS certificate or SSH host key SHA-256), if any.
    pub pin: Option<String>,
    /// Optional prefix for the default display name when the device reports no system name
    /// (formatted as `"{prefix} {last_5_mac_chars}"`); `None` falls back to `"Switch"` / `"Access point"`.
    pub name_prefix: Option<String>,
}

/// Why a step failed, in words that say what the device did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure(pub String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

impl Failure {
    pub fn new(why: impl Into<String>) -> Failure {
        Failure(why.into())
    }
}

/// How a driver reaches one device: its address, the way there (direct or through a HAL relay),
/// and the fingerprint it must show when pinned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reach {
    /// Its address: its factory address while it is at it, or its LAN/Infrastructure address.
    pub at: Ipv4Addr,
    /// How its connections get there: through the HAL's relay while at its factory address,
    /// directly elsewhere.
    pub connector: http::Connector,
    /// The fingerprint of the certificate or host key it must show when pinned. Another is refused
    /// before anything is sent.
    pub pin: Option<String>,
}

impl Reach {
    /// At `at`, directly, nothing pinned yet.
    pub fn direct(at: Ipv4Addr) -> Reach {
        Reach { at, connector: http::Connector::direct(), pin: None }
    }
}

/// Why a device read over its driver's own channel wasn't read, or wasn't signed in to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", content = "why", rename_all = "snake_case")]
pub enum Unread {
    /// It answered, but refused the password.
    Password,
    /// It showed another certificate or host key than the one pinned for it: nothing was sent.
    OtherCertificate,
    /// It didn't answer, or not in a way that reads: why.
    NoAnswer(String),
}

/// What a driver can verify or use when inspecting a device before its first change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inspection {
    pub hardware_address: String,
    /// The router on the Infrastructure network, for devices that restrict management or SNMP by
    /// station address.
    pub station: Ipv4Addr,
    /// When the adoption started, from the HAL's clock.
    pub started: jiff::Timestamp,
}

/// The household Wi-Fi specification as generic, serialisable data handed to an access point driver
/// for reconciliation. Assumes neither RADIUS nor UCI: drivers that lack RADIUS ignore `radius`
/// and `group_vlans`.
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
    /// The models, probes, and capabilities this driver declares.
    fn manifest(&self) -> DriverManifest;

    /// What the device reached by `reach` tells at its factory settings without changing anything:
    /// its firmware, and whether it is fresh. `None` when it doesn't answer or defers checks to
    /// [`Session::inspect`] (`manifest().provisional_offer`).
    async fn survey(&self, reach: &Reach) -> Option<Survey>;

    /// An adoption of the device reached by `reach`, step by step.
    async fn session(&self, reach: &Reach) -> Box<dyn Session>;

    /// Recognise a device at a factory address or silent LAN address.
    async fn recognise(&self, _reach: &Reach) -> Result<Recognised, String> {
        Err("its driver finds nothing without SNMP".into())
    }

    /// Reconcile the household Wi-Fi on an adopted access point. Returns `Ok(None)` when the
    /// access point did not answer right now.
    async fn configure_wifi(
        &self,
        _reach: &Reach,
        _password: &str,
        _wifi: &HouseholdWifi,
    ) -> Result<Option<WifiApplied>, Failure> {
        Err(Failure::new("this driver cannot configure Wi-Fi"))
    }

    /// For a driver with `manifest().reads_own_channel`: whether `password` signs it in.
    async fn signs_in(&self, _reach: &Reach, _password: &str) -> Result<(), Unread> {
        Err(Unread::NoAnswer("it isn't read over its driver's channel".into()))
    }

    /// For a driver with `manifest().reads_own_channel`: what it tells of its wiring, ports,
    /// VLANs, and Wi-Fi stations.
    async fn read(&self, _reach: &Reach, _password: &str) -> Result<ItemReading, Unread> {
        Err(Unread::NoAnswer("it isn't read over its driver's channel".into()))
    }

    /// For a driver with `manifest().reads_own_channel`: a session that reads its ports' counters
    /// repeatedly while the core sends locating bursts.
    async fn watch(&self, _reach: &Reach, _password: &str) -> Result<Box<dyn Watch>, Unread> {
        Err(Unread::NoAnswer("it isn't read over its driver's channel".into()))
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

/// An adoption under way. Each step reads back what it set. Where a separate save is possible it
/// waits until the router has reached the new management address on the Infrastructure VLAN.
#[async_trait::async_trait]
pub trait Session: Send {
    /// Checks, changing nothing, that the device is as the driver knows it. A failure here stops
    /// the adoption before its first change. Returns wiring when only signing in makes it readable.
    async fn inspect(&mut self, context: &Inspection) -> Result<Option<ItemReading>, Failure>;

    /// Makes each of `vlans`, with its name, that it hasn't.
    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<(), Failure>;

    /// Sets each port of `roles` as its role says.
    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<(), Failure>;

    /// Replaces its factory admin password with `password` and verifies it.
    async fn admin_password(&mut self, password: &str) -> Result<(), Failure>;

    /// Whether a confirmed password change survives a failed adoption.
    fn password_persists(&self) -> bool {
        false
    }

    /// Configures the router's read-only SNMP community `own` and removes `public`. Drivers for
    /// devices with no SNMP agent leave this as a no-op.
    async fn community(&mut self, _own: &str) -> Result<(), Failure> {
        Ok(())
    }

    /// Moves management onto `vlan`, its address by DHCP. It may answer no more at its old address.
    async fn management(&mut self, vlan: u16) -> Result<(), Failure>;

    /// Whether it answers at its new management address `at` (with SNMP community `own`, or over
    /// the driver's own channel).
    async fn answers(&mut self, at: Ipv4Addr, own: &str) -> bool;

    /// Saves its settings or verifies persistence once reached at `at`.
    async fn save(&mut self, at: Ipv4Addr) -> Result<(), Failure>;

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

    /// Releases an exclusive management session, including after a failed inspection.
    async fn close(&mut self) {}

    /// The fingerprint of the certificate or host key pinned during adoption, if any.
    fn pinned(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn household_wifi_redacts_secrets_in_debug() {
        let wifi = HouseholdWifi {
            name: "Home Wi-Fi".into(),
            password: "super-secret-password".into(),
            active: true,
            group_vlans: vec![10, 20],
            radius: Some(RadiusServer { address: Ipv4Addr::new(192, 0, 2, 1), secret: "radius-secret-value".into() }),
            moved_stations: vec![],
        };
        let printed = format!("{wifi:?}");
        assert!(!printed.contains("super-secret-password"), "{printed}");
        assert!(!printed.contains("radius-secret-value"), "{printed}");
        assert!(printed.contains("Home Wi-Fi"), "{printed}");
    }
}
