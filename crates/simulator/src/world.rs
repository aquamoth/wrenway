//! The simulated world: what the simulator has reported and what the core has handed it. It only
//! knows what some test has needed so far.

use std::sync::{Mutex, MutexGuard};

use tokio::sync::broadcast;
use wrenway_hal::{Lease, Networks, Observation, Reachability, Upstream, UpstreamLease};

#[derive(Debug)]
pub struct World {
    inner: Mutex<Inner>,
    /// Observations as they happen, to every core that is observing.
    live: broadcast::Sender<Observation>,
}

#[derive(Debug, Default)]
struct Inner {
    /// Every lease handed out so far. A core that connects hears them first.
    leases: Vec<Lease>,
    /// The ports with an upstream that gave the appliance a lease, in the order they got it. A
    /// core that connects hears them in that order, so it sees the same port get its lease first.
    upstreams: Vec<Upstream>,
    /// The desired state the core last handed each area; `None` until it has.
    areas: Areas,
}

/// The desired state the core last handed each area.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, zlink::introspect::Type)]
pub struct Areas {
    pub networks: Option<Networks>,
    pub reachability: Option<Reachability>,
}

impl World {
    pub fn new() -> Self {
        World { inner: Mutex::new(Inner::default()), live: broadcast::channel(256).0 }
    }

    /// A device asked for an address and got a lease: a documentation address (RFC 5737), one per
    /// device, from 192.0.2.100 up. A device asking again gets its lease again, with its new hostname.
    pub fn lease(&self, hardware_address: String, hostname: Option<String>) -> Lease {
        let mut inner = self.lock();
        let known = inner.leases.iter().position(|l| l.hardware_address == hardware_address);
        let n = known.unwrap_or(inner.leases.len());
        let lease = Lease { hardware_address, ip_address: format!("192.0.2.{}", 100 + n), hostname };
        match known {
            Some(n) => inner.leases[n] = lease.clone(),
            None => inner.leases.push(lease.clone()),
        }
        let _ = self.live.send(Observation::lease(lease.clone()));
        lease
    }

    /// An upstream DHCP server on `port` (a modem, or another router) gave the appliance a lease,
    /// with the internet coming through it or not. Port N gets the documentation address
    /// 198.51.100.(100 + N), with 198.51.100.1 as its gateway. A port that has an upstream already
    /// keeps its place in the order, and the internet as said here.
    pub fn upstream(&self, port: u32, internet: bool) -> Upstream {
        let lease =
            UpstreamLease { address: format!("198.51.100.{}", 100 + port), gateway: Some("198.51.100.1".into()) };
        let upstream = Upstream { port, lease: Some(lease), internet };
        let mut inner = self.lock();
        match inner.upstreams.iter_mut().find(|u| u.port == port) {
            Some(known) => *known = upstream.clone(),
            None => inner.upstreams.push(upstream.clone()),
        }
        self.report(upstream)
    }

    /// The cable on `port` was pulled: whatever was upstream there is gone.
    pub fn unplug(&self, port: u32) -> Upstream {
        let mut inner = self.lock();
        inner.upstreams.retain(|u| u.port != port);
        self.report(Upstream { port, lease: None, internet: false })
    }

    /// The internet beyond the upstream on `port` came up or went down. `None`: the port has no
    /// upstream, so there is no internet to come or go.
    pub fn internet(&self, port: u32, up: bool) -> Option<Upstream> {
        let mut inner = self.lock();
        let known = inner.upstreams.iter_mut().find(|u| u.port == port)?;
        known.internet = up;
        let upstream = known.clone();
        Some(self.report(upstream))
    }

    /// What a core that starts observing now hears first, and the live feed after it.
    pub fn observe(&self) -> (Vec<Observation>, broadcast::Receiver<Observation>) {
        let inner = self.lock();
        let leases = inner.leases.iter().cloned().map(Observation::lease);
        let upstreams = inner.upstreams.iter().cloned().map(Observation::upstream);
        (leases.chain(upstreams).collect(), self.live.subscribe())
    }

    pub fn handed_networks(&self, desired: Networks) {
        self.lock().areas.networks = Some(desired);
    }

    pub fn handed_reachability(&self, desired: Reachability) {
        self.lock().areas.reachability = Some(desired);
    }

    pub fn areas(&self) -> Areas {
        self.lock().areas.clone()
    }

    /// Sends what a port sees upstream to every observing core. Called under the lock, so that a
    /// core that starts observing sees each report exactly once.
    fn report(&self, upstream: Upstream) -> Upstream {
        let _ = self.live.send(Observation::upstream(upstream.clone()));
        upstream
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}
