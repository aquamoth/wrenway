//! The HAL's end of the socket: any [`Hal`] served over Varlink.
//!
//! Each area is an interface of its own, in a file of its own, with `zlink`'s `interface` macro:
//! it routes the calls and generates each interface's description from the Rust types, which
//! `varlinkctl introspect` shows. Every interface just hands the call to the [`Hal`].

mod clock;
mod contract;
mod counters;
mod dhcp;
mod factory;
mod guarded;
mod install;
mod internet_off;
mod name_filters;
mod networks;
mod observations;
mod plugins;
mod radius;
mod rate_limits;
mod reachability;
mod speed;
mod system;

use std::{future::Future, sync::Arc};

use super::{Endpoint, Listener};
use crate::Hal;

/// The whole service on the socket: one field per interface.
#[derive(zlink::Service)]
#[zlink(vendor = "Wrenway", product = "Wrenway HAL", version = env!("CARGO_PKG_VERSION"))]
struct HalService {
    contract: contract::ContractInterface,
    clock: clock::ClockInterface,
    observations: observations::ObservationsInterface,
    networks: networks::NetworksInterface,
    reachability: reachability::ReachabilityInterface,
    rate_limits: rate_limits::RateLimitsInterface,
    counters: counters::CountersInterface,
    dhcp: dhcp::DhcpInterface,
    internet_off: internet_off::InternetOffInterface,
    name_filters: name_filters::NameFiltersInterface,
    radius: radius::RadiusInterface,
    plugins: plugins::PluginsInterface,
    factory: factory::FactoryInterface,
    system: system::SystemInterface,
    install: install::InstallInterface,
    speed: speed::SpeedInterface,
}

/// A HAL bound to its socket, ready to serve.
///
/// zlink serves every connection from one task, so the future of [`HalServer::run_until`] isn't
/// `Send`: run it on the thread that made it (`block_on`, or `tokio::select!` in `main`), not with
/// `tokio::spawn`.
pub struct HalServer {
    listener: Listener,
    service: HalService,
}

impl HalServer {
    /// Binds the socket now, so a core can connect as soon as this returns. A stale socket file
    /// left by a HAL that died is replaced; one that a running HAL still answers on is not
    /// (see [`Endpoint::bind`]).
    pub async fn bind(hal: Arc<dyn Hal>, endpoint: &Endpoint) -> std::io::Result<Self> {
        Ok(Self::listen(hal, endpoint.bind().await?))
    }

    /// Serves on a socket already listened on, such as one systemd handed over
    /// ([`Listener::handed_over`]). A call the HAL panics on fails, and the server goes on serving the
    /// others.
    pub fn listen(hal: Arc<dyn Hal>, listener: Listener) -> Self {
        let hal: Arc<dyn Hal> = Arc::new(guarded::Guarded(hal));
        let service = HalService {
            contract: contract::ContractInterface(hal.clone()),
            clock: clock::ClockInterface(hal.clone()),
            observations: observations::ObservationsInterface(hal.clone()),
            networks: networks::NetworksInterface(hal.clone()),
            reachability: reachability::ReachabilityInterface(hal.clone()),
            rate_limits: rate_limits::RateLimitsInterface(hal.clone()),
            counters: counters::CountersInterface(hal.clone()),
            dhcp: dhcp::DhcpInterface(hal.clone()),
            internet_off: internet_off::InternetOffInterface(hal.clone()),
            name_filters: name_filters::NameFiltersInterface(hal.clone()),
            radius: radius::RadiusInterface(hal.clone()),
            plugins: plugins::PluginsInterface(hal.clone()),
            factory: factory::FactoryInterface(hal.clone()),
            system: system::SystemInterface(hal.clone()),
            install: install::InstallInterface(hal.clone()),
            speed: speed::SpeedInterface(hal),
        };
        HalServer { listener: listener.serving("the core"), service }
    }

    /// Where it listens: the endpoint it was bound to, with the port it took for a TCP port 0.
    pub fn endpoint(&self) -> &Endpoint {
        self.listener.endpoint()
    }

    /// Serves until `stop` completes. Open observation streams are closed, so a core sees the HAL
    /// go away.
    pub async fn run_until(self, stop: impl Future<Output = ()>) -> Result<(), zlink::Error> {
        zlink::Server::new(self.listener, self.service).run_until(stop).await?;
        Ok(())
    }
}
