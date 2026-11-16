//! The simulated world: what the simulator has reported and what the core has handed it. It only
//! knows what some test has needed so far.

use std::sync::{Mutex, MutexGuard};

use tokio::sync::broadcast;
use wrenway_hal::{Lease, Observation, Reachability};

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
    /// The desired state the core last handed each area; `None` until it has.
    areas: Areas,
}

/// The desired state the core last handed each area.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, zlink::introspect::Type)]
pub struct Areas {
    pub reachability: Option<Reachability>,
}

impl World {
    pub fn new() -> Self {
        World { inner: Mutex::new(Inner::default()), live: broadcast::channel(256).0 }
    }

    /// A device asked for an address. A device that already has a lease keeps its address.
    pub fn lease(&self, hardware_address: String, hostname: Option<String>, ip_address: Option<String>) -> Lease {
        let mut inner = self.lock();
        let known = inner.leases.iter().find(|l| l.hardware_address == hardware_address).map(|l| l.ip_address.clone());
        let ip_address = ip_address.or(known).unwrap_or_else(|| {
            // Documentation addresses (RFC 5737), one per device, from 192.0.2.100 up.
            format!("192.0.2.{}", 100 + inner.leases.len() % 150)
        });
        let lease = Lease { hardware_address, ip_address, hostname };
        inner.leases.retain(|l| l.hardware_address != lease.hardware_address);
        inner.leases.push(lease.clone());
        let _ = self.live.send(Observation::lease(lease.clone()));
        lease
    }

    /// What a core that starts observing now hears first, and the live feed after it.
    pub fn observe(&self) -> (Vec<Observation>, broadcast::Receiver<Observation>) {
        let inner = self.lock();
        let known = inner.leases.iter().cloned().map(Observation::lease).collect();
        (known, self.live.subscribe())
    }

    pub fn handed_reachability(&self, desired: Reachability) {
        self.lock().areas.reachability = Some(desired);
    }

    pub fn areas(&self) -> Areas {
        self.lock().areas.clone()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}
