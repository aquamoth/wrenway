use serde::Serialize;

use crate::state::{DeviceId, DeviceSpec};

/// A device: a phone, computer, TV or other thing of the household's that uses the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Device {
    pub id: DeviceId,
    pub spec: DeviceSpec,
    pub status: DeviceStatus,
}

/// What the appliance observes about a device. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct DeviceStatus {
    /// Whether it is on the network now, as the appliance sees it. False while the appliance can't
    /// reach its hardware, since then it sees nothing.
    pub online: bool,
    /// Every hardware (MAC) address it has used, oldest first.
    #[schema(example = json!(["02:00:00:00:00:01"]))]
    pub hardware_addresses: Vec<String>,
    /// Its latest leased IPv4 address.
    #[schema(example = "192.0.2.10")]
    pub ip_address: Option<String>,
    /// The latest name it gave for itself.
    pub hostname: Option<String>,
    /// When the appliance first saw it.
    pub first_seen: jiff::Timestamp,
    /// When the appliance last saw it.
    pub last_seen: jiff::Timestamp,
}
