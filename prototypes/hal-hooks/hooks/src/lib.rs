//! PROTOTYPE. The HAL's hooks: the one crate that the core and every HAL share.
//!
//! - A *primitive hook* is one area (firewall, networks, …). It takes that area's whole desired
//!   state and converges to it. Every HAL implements all of them.
//! - A *feature hook* (schedules) is optional. `Hal::schedules()` returns `None` unless the HAL
//!   takes the feature over; then the core's base implementation steps aside.
//! - Each area and each feature hook is one Varlink interface, with its major version in its name
//!   (`org.wrenway.hal.Firewall1`). The IDL for each is in `idl/` and served by every HAL.

use async_trait::async_trait;
use futures::stream::BoxStream;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Interface names. The major version is part of the name; within a major, changes are additive.
pub mod iface {
    pub const FIREWALL1: &str = "org.wrenway.hal.Firewall1";
    pub const NETWORKS1: &str = "org.wrenway.hal.Networks1";
    pub const INTERNET_OFF1: &str = "org.wrenway.hal.InternetOff1";
    pub const COUNTERS1: &str = "org.wrenway.hal.Counters1";
    pub const DNS1: &str = "org.wrenway.hal.Dns1";
    pub const DHCP1: &str = "org.wrenway.hal.Dhcp1";
    pub const WAN1: &str = "org.wrenway.hal.Wan1";
    pub const OBSERVE1: &str = "org.wrenway.hal.Observe1";
    /// Feature hook: optional.
    pub const SCHEDULES1: &str = "org.wrenway.hal.Schedules1";

    /// Every primitive interface. A HAL must serve all of them.
    pub const PRIMITIVES: &[&str] =
        &[FIREWALL1, NETWORKS1, INTERNET_OFF1, COUNTERS1, DNS1, DHCP1, WAN1, OBSERVE1];
}

/// The checked-in IDL of each interface, served by `GetInterfaceDescription`.
pub fn idl(interface: &str) -> Option<&'static str> {
    Some(match interface {
        iface::FIREWALL1 => include_str!("../idl/org.wrenway.hal.Firewall1.varlink"),
        iface::NETWORKS1 => include_str!("../idl/org.wrenway.hal.Networks1.varlink"),
        iface::INTERNET_OFF1 => include_str!("../idl/org.wrenway.hal.InternetOff1.varlink"),
        iface::COUNTERS1 => include_str!("../idl/org.wrenway.hal.Counters1.varlink"),
        iface::DNS1 => include_str!("../idl/org.wrenway.hal.Dns1.varlink"),
        iface::DHCP1 => include_str!("../idl/org.wrenway.hal.Dhcp1.varlink"),
        iface::WAN1 => include_str!("../idl/org.wrenway.hal.Wan1.varlink"),
        iface::OBSERVE1 => include_str!("../idl/org.wrenway.hal.Observe1.varlink"),
        iface::SCHEDULES1 => include_str!("../idl/org.wrenway.hal.Schedules1.varlink"),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------
// Area states. Each is the *whole* desired state of one area, never a delta.
// ---------------------------------------------------------------------------------------------

/// Firewall: which access groups may reach which, and who reaches the appliance's management.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FirewallState {
    pub groups: Vec<GroupRules>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupRules {
    pub group: String,
    pub may_reach: Vec<String>,
    pub management: bool,
}

/// Networks: one VLAN and subnet per access group.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetworksState {
    pub networks: Vec<Network>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Network {
    pub group: String,
    pub vlan: u16,
    pub subnet: String,
}

/// "Internet off for a group", with an optional end time. The HAL lifts an entry at `until` by
/// itself, so it ends on time even if the core is down.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InternetOffState {
    pub entries: Vec<InternetOff>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InternetOff {
    pub group: String,
    pub until: Option<Timestamp>,
    /// Why, for logs only ("schedule School nights", "set by a person").
    pub why: String,
}

/// Counters: which groups to count traffic for. Reading them is a separate call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CountersState {
    pub groups: Vec<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CounterReadings {
    pub groups: Vec<GroupCounter>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupCounter {
    pub group: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// DNS policy per group. Stub.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DnsState {
    pub groups: Vec<DnsPolicy>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DnsPolicy {
    pub group: String,
    pub filtering: bool,
    pub log_lookups: bool,
}

/// DHCP pools per group. Stub.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DhcpState {
    pub pools: Vec<DhcpPool>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DhcpPool {
    pub group: String,
    pub subnet: String,
}

/// Progress of the speed test, a long hook that streams.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedTestProgress {
    pub percent: u8,
    pub down_mbps: Option<f64>,
    pub up_mbps: Option<f64>,
    pub done: bool,
}

/// One item of the observation stream: what the HAL sees happen, unasked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub kind: ObservationKind,
    pub port: Option<String>,
    pub mac: Option<String>,
    pub detail: Option<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationKind {
    LinkUp,
    LinkDown,
    NewMac,
    Drift,
}

/// Feature hook: schedules. The whole set, with the time zone they are written in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SchedulesState {
    pub time_zone: String,
    pub schedules: Vec<Schedule>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub name: String,
    pub groups: Vec<String>,
    pub blocks: Vec<Block>,
    pub active: bool,
}
/// A recurring block of time with internet off: days it starts on, start and end ("HH:MM").
/// An end before the start runs past midnight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub days: Vec<String>,
    pub start: String,
    pub end: String,
}

/// What every converging hook answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Applied {
    pub summary: String,
}

/// What the handshake (Varlink `GetInfo`) tells the core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HalInfo {
    pub product: String,
    pub version: String,
    pub interfaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HookError {
    /// The HAL tried and failed. The message is the HAL's.
    Failed(String),
    /// The HAL could not be reached (it crashed, or isn't started yet).
    Unreachable(String),
    /// The HAL answered something that isn't the hook's reply type.
    BadReply(String),
}
impl std::fmt::Display for HookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HookError::Failed(m) => write!(f, "HAL failed: {m}"),
            HookError::Unreachable(m) => write!(f, "HAL unreachable: {m}"),
            HookError::BadReply(m) => write!(f, "HAL answered nonsense: {m}"),
        }
    }
}
impl std::error::Error for HookError {}
pub type HookResult<T> = Result<T, HookError>;

// ---------------------------------------------------------------------------------------------
// The hooks. One trait per area; `Hal` hands out each of them.
// ---------------------------------------------------------------------------------------------

#[async_trait]
pub trait Firewall: Send + Sync {
    async fn apply(&self, desired: FirewallState) -> HookResult<Applied>;
}
#[async_trait]
pub trait Networks: Send + Sync {
    async fn apply(&self, desired: NetworksState) -> HookResult<Applied>;
}
#[async_trait]
pub trait InternetOffHook: Send + Sync {
    async fn apply(&self, desired: InternetOffState) -> HookResult<Applied>;
}
#[async_trait]
pub trait Counters: Send + Sync {
    async fn apply(&self, desired: CountersState) -> HookResult<Applied>;
    async fn read(&self) -> HookResult<CounterReadings>;
}
#[async_trait]
pub trait Dns: Send + Sync {
    async fn apply(&self, desired: DnsState) -> HookResult<Applied>;
}
#[async_trait]
pub trait Dhcp: Send + Sync {
    async fn apply(&self, desired: DhcpState) -> HookResult<Applied>;
}
/// A long hook: the stream ends after the item with `done: true`.
pub trait Wan: Send + Sync {
    fn speed_test(&self) -> BoxStream<'static, HookResult<SpeedTestProgress>>;
}
/// The one long-lived observation stream. It ends only when the HAL goes away.
pub trait Observe: Send + Sync {
    fn observe(&self) -> BoxStream<'static, Observation>;
}
/// Feature hook. A HAL that implements it enforces schedules itself.
#[async_trait]
pub trait Schedules: Send + Sync {
    async fn apply(&self, desired: SchedulesState) -> HookResult<Applied>;
}

/// A HAL. The mock, a remote HAL behind `VarlinkHal`, and every hardware HAL look the same to
/// the core through this trait.
#[async_trait]
pub trait Hal: Send + Sync {
    /// The handshake: who are you, and which hook interfaces do you serve? For a remote HAL this
    /// (re)connects and calls Varlink's `GetInfo`.
    async fn handshake(&self) -> HookResult<HalInfo>;

    fn firewall(&self) -> &dyn Firewall;
    fn networks(&self) -> &dyn Networks;
    fn internet_off(&self) -> &dyn InternetOffHook;
    fn counters(&self) -> &dyn Counters;
    fn dns(&self) -> &dyn Dns;
    fn dhcp(&self) -> &dyn Dhcp;
    fn wan(&self) -> &dyn Wan;
    fn observe(&self) -> &dyn Observe;

    /// Feature hooks. `None` (the default) means the core's base implementation runs.
    fn schedules(&self) -> Option<&dyn Schedules> {
        None
    }
}

/// The interfaces a HAL serves, derived from which feature hooks it takes over.
pub fn interfaces_of(hal: &dyn Hal) -> Vec<String> {
    let mut v: Vec<String> = iface::PRIMITIVES.iter().map(|s| s.to_string()).collect();
    if hal.schedules().is_some() {
        v.push(iface::SCHEDULES1.into());
    }
    v
}
