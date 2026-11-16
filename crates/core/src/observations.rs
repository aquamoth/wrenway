//! What the appliance only observes: the HAL's reports, as the store keeps them, or as the engine
//! keeps them in memory while one HAL is connected. None of it is part of the state model or of a
//! revision.

use std::collections::BTreeMap;

use wrenway_hal::Upstream;

use crate::state::DeviceId;

/// A device the HAL has reported, by the leases it got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenDevice {
    pub id: DeviceId,
    /// Every hardware address it has used, oldest first.
    pub hardware_addresses: Vec<String>,
    /// Its latest leased address.
    pub ip_address: Option<String>,
    /// The latest name it gave for itself.
    pub hostname: Option<String>,
    /// When the appliance first saw it, by the HAL's clock.
    pub first_seen: jiff::Timestamp,
    /// When the appliance last saw it, by the HAL's clock.
    pub last_seen: jiff::Timestamp,
}

/// A port of the appliance where an upstream DHCP server (a modem, or another router) gave the
/// appliance's own DHCP client a lease: a candidate for the WAN.
///
/// This is live state: the engine keeps it in memory for as long as one HAL is connected, never
/// in the store, and the next HAL reports it afresh. So the WAN check runs again after every
/// restart of the core or the HAL, and notices a cable that moved in the meantime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenUpstream {
    /// The port, by the number printed on the box, from 1.
    pub port: u32,
    /// The address the upstream leased to the appliance on this port.
    pub address: String,
    /// The upstream's gateway, when its lease names one.
    pub gateway: Option<String>,
    /// When this port got its lease, by the HAL's clock.
    pub leased_at: jiff::Timestamp,
    /// Since when the internet check passes over this port, by the HAL's clock; `None` while it
    /// doesn't.
    pub internet_since: Option<jiff::Timestamp>,
}

/// What each port sees upstream, as the HAL has reported it since it connected.
#[derive(Debug, Default)]
pub struct Upstreams(BTreeMap<u32, SeenUpstream>);

impl Upstreams {
    /// Records what a port sees upstream now, reported at `at` by the HAL's clock. A port keeps the
    /// time it got its lease, and the time it reached the internet, until it loses them.
    pub fn record(&mut self, report: &Upstream, at: jiff::Timestamp) {
        let Some(lease) = &report.lease else {
            self.0.remove(&report.port);
            return;
        };
        let known = self.0.get(&report.port);
        let leased_at = known.map_or(at, |k| k.leased_at);
        let internet_since = report.internet.then(|| known.and_then(|k| k.internet_since).unwrap_or(at));
        let seen = SeenUpstream {
            port: report.port,
            address: lease.address.clone(),
            gateway: lease.gateway.clone(),
            leased_at,
            internet_since,
        };
        self.0.insert(report.port, seen);
    }

    /// Every port with a lease, by port number.
    pub fn seen(&self) -> Vec<SeenUpstream> {
        self.0.values().cloned().collect()
    }

    /// Forgets everything: the HAL went away, and the next one reports afresh.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}
