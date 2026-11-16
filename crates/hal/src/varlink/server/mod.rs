//! The HAL's end of the socket: any [`Hal`] served over Varlink.
//!
//! Each area is an interface of its own, in a file of its own, with `zlink`'s `interface` macro:
//! it routes the calls and generates each interface's description from the Rust types, which
//! `varlinkctl introspect` shows. Every interface just hands the call to the [`Hal`].

mod clock;
mod contract;
mod dhcp;
mod internet_off;
mod networks;
mod observations;
mod rate_limits;
mod reachability;

use std::{future::Future, path::Path, sync::Arc};

use super::Endpoint;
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
    dhcp: dhcp::DhcpInterface,
    internet_off: internet_off::InternetOffInterface,
}

/// A HAL bound to its socket, ready to serve.
///
/// zlink serves every connection from one task, so the future of [`HalServer::run_until`] isn't
/// `Send`: run it on the thread that made it (`block_on`, or `tokio::select!` in `main`), not with
/// `tokio::spawn`.
pub struct HalServer {
    listener: zlink::tokio::unix::Listener,
    service: HalService,
}

impl HalServer {
    /// Binds the socket now, so a core can connect as soon as this returns. A stale socket file
    /// left by a HAL that died is replaced; one that a running HAL still answers on is not.
    pub fn bind(hal: Arc<dyn Hal>, endpoint: &Endpoint) -> std::io::Result<Self> {
        let Endpoint::Unix(path) = endpoint;
        prepare_socket_path(path)?;
        let listener = zlink::tokio::unix::bind(path).map_err(std::io::Error::other)?;
        let service = HalService {
            contract: contract::ContractInterface(hal.clone()),
            clock: clock::ClockInterface(hal.clone()),
            observations: observations::ObservationsInterface(hal.clone()),
            networks: networks::NetworksInterface(hal.clone()),
            reachability: reachability::ReachabilityInterface(hal.clone()),
            rate_limits: rate_limits::RateLimitsInterface(hal.clone()),
            dhcp: dhcp::DhcpInterface(hal.clone()),
            internet_off: internet_off::InternetOffInterface(hal),
        };
        Ok(HalServer { listener, service })
    }

    /// Serves until `stop` completes. Open observation streams are closed, so a core sees the HAL
    /// go away.
    pub async fn run_until(self, stop: impl Future<Output = ()>) -> Result<(), zlink::Error> {
        zlink::Server::new(self.listener, self.service).run_until(stop).await?;
        Ok(())
    }
}

/// Makes the socket's directory, and removes a socket file that nothing answers on any more.
pub fn prepare_socket_path(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                format!("something already answers on {}; is another one running?", path.display()),
            ));
        }
        std::fs::remove_file(path)?;
    }
    Ok(())
}
