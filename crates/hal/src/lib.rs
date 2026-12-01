//! The HAL contract: what the core and every HAL agree on. See `docs/design/hal.md`.
//!
//! - [`Hal`] is the contract as a Rust trait. The core calls it, and every HAL implements it.
//! - [`varlink`] carries it over the HAL's socket. [`varlink::VarlinkHal`] is the core's side: it
//!   implements [`Hal`] by calling the socket. [`varlink::HalServer`] is the HAL's side: it puts
//!   any [`Hal`] on the socket, which is how a HAL program such as the hardware simulator works.
//! - [`mock::MockHal`] (feature `mock`) implements [`Hal`] in-process for the core's unit tests,
//!   and records each call.
//!
//! **Adding an area** (networks, DHCP, …): a file of its own under `areas/` with the area's whole
//! desired state, one `apply_<area>` method on [`Hal`], its interface in `varlink/server/` and its
//! call in `varlink/client.rs`, and the mock's record of it. The core and the HAL ship together, so
//! the contract has one version, [`CONTRACT_VERSION`], checked once at the handshake; raise it when
//! a change would break a HAL built against the old contract.
//!
//! The fields of the types that cross the socket are commented with `//`, not `///`: zlink 0.9 puts
//! field doc comments where `varlinkctl introspect` can't parse the interface description.

pub mod areas;
mod error;
mod observation;
pub mod restart;
mod time;
pub mod varlink;

#[cfg(feature = "mock")]
pub mod mock;

pub use areas::{
    AccessGroup, Alarm, Dhcp, GroupRateLimit, InternetOff, InternetOffGroup, Networks, RateLimits, Reachability,
};
pub use error::HalError;
pub use observation::{Drift, Lease, Observation, Presence, Upstream, UpstreamLease};
pub use time::{ClockReading, Time};

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};

/// The one version of the contract. A core refuses a HAL whose handshake names another.
pub const CONTRACT_VERSION: u32 = 9;

/// What a HAL says about itself when the core connects: the contract it speaks, what it is, and the
/// box it runs on.
///
/// Fields added since the first contract have a default, so that the handshake of a HAL built
/// against an older contract still reads, and the core can refuse that HAL by its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Handshake {
    // The version of this contract that the HAL was built against.
    pub contract_version: u32,
    // What the HAL is, for logs ("wrenway-simulator", a hardware model's HAL, …).
    pub product: String,
    // The box's Ethernet ports, by the numbers printed on it, lowest first. Any of them can be the
    // WAN.
    #[serde(default)]
    pub ports: Vec<u32>,
}

/// The HAL, as the core sees it and as every HAL implements it.
///
/// Every call is asynchronous and can fail on its own. Each `apply_*` call takes the *whole*
/// desired state of one area, never a list of changes, so a HAL converges to it and a rollback is
/// just an older state handed over again.
///
/// It is a trait with `async fn`s through the `async_trait` macro, so that the core can hold "some
/// HAL" (`Arc<dyn Hal>`) without knowing whether it is the mock in a test or a socket in a real run.
#[async_trait]
pub trait Hal: Send + Sync {
    /// The first call when the core connects: the contract version and what the HAL is.
    async fn handshake(&self) -> Result<Handshake, HalError>;

    /// The clock: the time now. The box runs on UTC: the time zone is the core's, in its store. The
    /// core never reads the time from its own OS, only from here, so that tests can drive time, clock
    /// jumps included.
    async fn now(&self) -> Result<ClockReading, HalError>;

    /// The observation stream: first what the HAL knows now (the current leases, and what each port
    /// sees upstream), then each new thing it sees, as it happens. It ends only when the HAL goes
    /// away.
    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError>;

    /// Area: networks. Converge to this whole desired state.
    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError>;

    /// Area: reachability. Converge to this whole desired state.
    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError>;

    /// Area: rate limits. Converge to this whole desired state.
    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError>;

    /// Area: DHCP. Converge to this whole desired state.
    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError>;

    /// Area: internet off. Converge to this whole desired state.
    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError>;

    /// The clock's alarm: when to wake the core next, with a clock reading on the observation
    /// stream. It replaces the alarm before it.
    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handshake_of_a_hal_of_an_older_contract_still_reads_so_it_can_be_refused_by_its_version() {
        let first = serde_json::json!({ "contract_version": 2, "product": "an older HAL" });
        let before_the_setup_group =
            serde_json::json!({ "contract_version": 8, "product": "an older HAL", "ports": [1, 2] });

        let first: Handshake = serde_json::from_value(first).unwrap();
        let before_the_setup_group: Handshake = serde_json::from_value(before_the_setup_group).unwrap();

        assert_eq!((first.contract_version, first.ports), (2, vec![]));
        assert_eq!((before_the_setup_group.contract_version, before_the_setup_group.ports), (8, vec![1, 2]));
    }

    #[test]
    fn the_contract_is_version_9_since_the_setup_group_and_captive_access() {
        assert_eq!(CONTRACT_VERSION, 9);
    }
}
