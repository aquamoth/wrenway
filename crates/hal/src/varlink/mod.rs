//! The HAL's socket: the contract carried over Varlink with `zlink`.
//!
//! The core and a HAL program are two processes. The HAL listens on one socket, and the core
//! connects to it. [`VarlinkHal`] is the core's end: it implements [`Hal`](crate::Hal) by calling
//! the socket, so the core can't tell it from the mock. [`HalServer`] is the HAL's end: it puts any
//! [`Hal`](crate::Hal) on the socket. Where the socket is, a Unix socket or loopback TCP, is an
//! [`Endpoint`]; the transport is ours, a crate of its own (`crates/varlink`), since zlink ships only a
//! Unix one.
//!
//! Each area is a Varlink interface of its own (`org.wrenway.hal.Reachability`, …), so
//! `varlinkctl introspect` shows them one by one. Their descriptions are generated from the Rust
//! types. The contract's one version is in the handshake, not in the interface names.

mod client;
mod server;

pub use client::{CALL_TIME_LIMIT, VarlinkHal};
pub use server::HalServer;
pub use wrenway_varlink::{Connection, Endpoint, EndpointError, Listener, QuietDisconnects};

/// The interface names, shared by both ends.
mod names {
    pub const CONTRACT: &str = "org.wrenway.hal.Contract";
    pub const CLOCK: &str = "org.wrenway.hal.Clock";
    pub const OBSERVATIONS: &str = "org.wrenway.hal.Observations";
    pub const NETWORKS: &str = "org.wrenway.hal.Networks";
    pub const REACHABILITY: &str = "org.wrenway.hal.Reachability";
    pub const RATE_LIMITS: &str = "org.wrenway.hal.RateLimits";
    pub const COUNTERS: &str = "org.wrenway.hal.Counters";
    pub const DHCP: &str = "org.wrenway.hal.Dhcp";
    pub const INTERNET_OFF: &str = "org.wrenway.hal.InternetOff";
    pub const NAME_FILTERS: &str = "org.wrenway.hal.NameFilters";
    pub const RADIUS: &str = "org.wrenway.hal.Radius";
    pub const PLUGINS: &str = "org.wrenway.hal.Plugins";
    pub const FACTORY: &str = "org.wrenway.hal.Factory";
    pub const SYSTEM: &str = "org.wrenway.hal.System";
    pub const INSTALL: &str = "org.wrenway.hal.Install";
    pub const SPEED: &str = "org.wrenway.hal.Speed";
}
