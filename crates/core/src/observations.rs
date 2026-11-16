//! What the appliance only observes: the HAL's reports, as the store keeps them, or as the engine
//! keeps them in memory while one HAL is connected. None of it is part of the state model or of a
//! revision.

use std::collections::BTreeMap;

use wrenway_hal::UpstreamLease;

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

/// The lease on each port of the appliance that has one, by port number: what each port sees
/// upstream, as the HAL reported it, with the HAL's times. A port with a lease is a candidate for
/// the WAN.
///
/// This is live state: the engine keeps it in memory for as long as one HAL is connected, never in
/// the store, and the next HAL reports it afresh. So the WAN check runs again after every restart
/// of the core or the HAL, and notices a cable that moved in the meantime.
pub type PortLeases = BTreeMap<u32, UpstreamLease>;
