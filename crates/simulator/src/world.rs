//! The simulated world: what the simulator has reported and what the core has handed it. It only
//! knows what some test has needed so far.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard},
};

use tokio::sync::broadcast;
use wrenway_hal::{
    Dhcp, Lease, Networks, Observation, Presence, RateLimits, Reachability, Time, Upstream, UpstreamLease,
};

/// The simulated box's Ethernet ports, by the numbers printed on it: four, enough for a modem, an
/// old router and two more. The handshake names them, and a cable goes into one of these only.
pub const PORTS: std::ops::RangeInclusive<u32> = 1..=4;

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
    /// The hardware addresses of the devices on the network now. A core that connects hears them
    /// after the leases.
    online: BTreeSet<String>,
    /// The lease on each port with an upstream. A core that connects hears them first, with the
    /// times they were obtained and first reached the internet, so it picks the same WAN again.
    upstreams: BTreeMap<u32, UpstreamLease>,
    /// The desired state the core last handed each area; `None` until it has.
    areas: Areas,
}

/// The desired state the core last handed each area.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, zlink::introspect::Type)]
pub struct Areas {
    pub networks: Option<Networks>,
    pub reachability: Option<Reachability>,
    pub rate_limits: Option<RateLimits>,
    pub dhcp: Option<Dhcp>,
}

impl World {
    pub fn new() -> Self {
        World { inner: Mutex::new(Inner::default()), live: broadcast::channel(256).0 }
    }

    /// A device asked for an address and got a lease: a documentation address (RFC 5737), one per
    /// device, from 192.0.2.100 up. A device asking again gets its lease again, with its new hostname.
    /// A device that asks is on the network, so it is online from then on, and the core hears that
    /// too, after the lease.
    pub fn lease(&self, hardware_address: String, hostname: Option<String>) -> Lease {
        let mut inner = self.lock();
        let known = inner.leases.iter().position(|l| l.hardware_address == hardware_address);
        let n = known.unwrap_or(inner.leases.len());
        let lease =
            Lease { hardware_address: hardware_address.clone(), ip_address: format!("192.0.2.{}", 100 + n), hostname };
        match known {
            Some(n) => inner.leases[n] = lease.clone(),
            None => inner.leases.push(lease.clone()),
        }
        let _ = self.live.send(Observation::lease(lease.clone()));
        if inner.online.insert(hardware_address.clone()) {
            let _ = self.live.send(Observation::presence(Presence { hardware_address, online: true }));
        }
        lease
    }

    /// The device with this hardware address left the network: it is offline. It keeps its lease, as
    /// a real device does for hours, and comes back by asking for an address again. `None` when no
    /// device with that address ever asked for one.
    pub fn leave(&self, hardware_address: String) -> Option<Presence> {
        let mut inner = self.lock();
        if !inner.leases.iter().any(|l| l.hardware_address == hardware_address) {
            return None;
        }
        let presence = Presence { hardware_address, online: false };
        if inner.online.remove(&presence.hardware_address) {
            let _ = self.live.send(Observation::presence(presence.clone()));
        }
        Some(presence)
    }

    /// An upstream DHCP server on `port` (a modem, or another router) gave the appliance a lease,
    /// with the internet coming through it or not. Port N gets the documentation address
    /// 198.51.100.(100 + N), with 198.51.100.1 as its gateway. A port that has a lease already keeps
    /// it, with the internet as said here.
    pub fn upstream(&self, port: u32, internet: bool) -> Upstream {
        let mut inner = self.lock();
        let lease = inner.upstreams.entry(port).or_insert_with(|| UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: now(),
            internet: false,
            reached_internet: None,
        });
        set_internet(lease, internet);
        let upstream = Upstream { port, lease: Some(lease.clone()) };
        self.report(upstream)
    }

    /// The cable on `port` was pulled: whatever was upstream there is gone.
    pub fn unplug(&self, port: u32) -> Upstream {
        let mut inner = self.lock();
        inner.upstreams.remove(&port);
        self.report(Upstream { port, lease: None })
    }

    /// The internet beyond the upstream on `port` came up or went down. `None`: the port has no
    /// upstream, so there is no internet to come or go.
    pub fn internet(&self, port: u32, up: bool) -> Option<Upstream> {
        let mut inner = self.lock();
        let lease = inner.upstreams.get_mut(&port)?;
        set_internet(lease, up);
        let upstream = Upstream { port, lease: Some(lease.clone()) };
        Some(self.report(upstream))
    }

    /// What a core that starts observing now hears first, and the live feed after it.
    pub fn observe(&self) -> (Vec<Observation>, broadcast::Receiver<Observation>) {
        let inner = self.lock();
        let leases = inner.leases.iter().cloned().map(Observation::lease);
        let online = inner
            .online
            .iter()
            .map(|address| Observation::presence(Presence { hardware_address: address.clone(), online: true }));
        let upstreams = inner
            .upstreams
            .iter()
            .map(|(port, lease)| Observation::upstream(Upstream { port: *port, lease: Some(lease.clone()) }));
        (leases.chain(online).chain(upstreams).collect(), self.live.subscribe())
    }

    pub fn handed_networks(&self, desired: Networks) {
        self.lock().areas.networks = Some(desired);
    }

    pub fn handed_reachability(&self, desired: Reachability) {
        self.lock().areas.reachability = Some(desired);
    }

    pub fn handed_rate_limits(&self, desired: RateLimits) {
        self.lock().areas.rate_limits = Some(desired);
    }

    pub fn handed_dhcp(&self, desired: Dhcp) {
        self.lock().areas.dhcp = Some(desired);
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

/// The internet comes through `lease`, or stops. The first time it comes through is kept for as
/// long as the lease lasts.
fn set_internet(lease: &mut UpstreamLease, up: bool) {
    lease.internet = up;
    if up && lease.reached_internet.is_none() {
        lease.reached_internet = Some(now());
    }
}

/// The simulator stands in for the HAL, so its clock is the OS's, as in `SimHal::now`.
fn now() -> Time {
    Time(jiff::Timestamp::now())
}
