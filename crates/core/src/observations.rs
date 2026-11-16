//! What the appliance only observes: the HAL's reports, as the store keeps them. None of it is
//! part of the state model or of a revision.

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
