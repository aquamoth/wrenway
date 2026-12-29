use serde::Serialize;

use crate::state::{DeviceId, GroupId, ReservedAddressSpec};

/// An address kept for one device: the DHCP server gives it to that device and to nobody else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ReservedAddress {
    /// The hardware address it is reserved for, lowercase.
    #[schema(example = "02:00:00:00:00:01")]
    pub id: String,
    pub spec: ReservedAddressSpec,
    pub status: ReservedAddressStatus,
}

/// What the appliance works out about a reserved address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ReservedAddressStatus {
    /// The access group whose subnet it is in.
    #[schema(value_type = Option<String>, example = "home")]
    pub group: Option<GroupId>,
    /// The device it is for; null while the appliance has never seen that hardware address.
    #[schema(value_type = Option<String>, example = "1")]
    pub device: Option<DeviceId>,
    /// Whether its device gets it. False while the device is in another access group than `group`:
    /// there it gets an ordinary address.
    pub in_use: bool,
}
