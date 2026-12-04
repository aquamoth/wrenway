use serde::Serialize;

use super::{ItemPort, Separation};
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
    /// Whether this is the device the caller is using: the request, or the live subscription, comes
    /// from its address. The appliance tells by the source address alone, which it matches to the
    /// device whose latest lease has it; with no such device (the appliance itself, say), no device
    /// is the caller's.
    pub this_device: bool,
    /// Where it joins the network: one of the appliance's ports (`{"item": "appliance", "port": 3}`),
    /// or a switch, an access point or an inferred switch (by its id, with the port where the
    /// appliance can tell), as the appliance last heard it. Null until the appliance has heard it on
    /// one of its ports (the WAN's aside), and while no HAL is connected.
    pub attachment_point: Option<ItemPort>,
    /// How strongly its attachment point keeps it apart from other access groups' devices: strong
    /// alone on one of the appliance's ports, weak behind a switch or an inferred switch. Null with
    /// no attachment point.
    pub separation: Option<Separation>,
    /// The speed of the cable it is on, in Mbit/s, where the appliance can tell: alone on one of the
    /// appliance's ports, the speed that port runs at.
    pub link_speed_mbps: Option<u32>,
    /// Its Wi-Fi signal, in dBm, as the access point it is on last told, while it is online: where the
    /// access point lists its Wi-Fi clients over SNMP (as RouterOS does). It is observed, read every
    /// few minutes; null on a cable, offline, or where the access point doesn't tell.
    #[schema(example = -62)]
    pub signal_dbm: Option<i32>,
}

impl Device {
    /// The device as `caller`, the device a request comes from (if the appliance can tell), sees it.
    pub fn seen_by(mut self, caller: Option<&DeviceId>) -> Self {
        self.status.this_device = caller == Some(&self.id);
        self
    }
}
