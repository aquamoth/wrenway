//! Pure, serialisable wiring readings returned by drivers that read a device over their own
//! channel (or during inspection) instead of SNMP.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// What a driver or SNMP reader read from one switch or access point.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemReading {
    /// Its ports, in order.
    pub ports: Vec<ReadPort>,
    /// Each LLDP neighbour it hears, in the order of its ports.
    pub neighbours: Vec<Neighbour>,
    /// Each hardware address its forwarding table has learned, once, with the port.
    pub learned: Vec<Learned>,
    /// An access point's Wi-Fi clients with their signal, where it lists them.
    pub stations: Vec<Station>,
    /// Each port's VLAN settings, by its number, where it tells them; `None` when it doesn't, so
    /// they can't be checked.
    pub vlans: Option<BTreeMap<u32, PortVlans>>,
    /// Its uplink, the port towards the box, where it tells it outright (e.g. a switch with no
    /// forwarding table to read). The wiring goes by it over what it learned.
    pub uplink: Option<u32>,
    /// The bridge guard as read back, independent of the observed wiring.
    #[serde(default)]
    pub guard: Guard,
}

/// Which port may receive DHCP replies and IPv6 router advertisements.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Guard {
    #[default]
    Unavailable,
    Drift,
    Trusted(u32),
}

/// What one port of a switch is set to carry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortVlans {
    /// The VLAN an untagged frame that arrives on it is put in, where it tells.
    pub pvid: Option<u16>,
    /// The VLANs it is set to send tagged.
    pub tagged: BTreeSet<u16>,
    /// The VLANs it is set to send untagged.
    pub untagged: BTreeSet<u16>,
}

/// One port of a switch or an access point, as it tells of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadPort {
    /// Its bridge port number.
    pub port: u32,
    /// The speed its link runs at, in Mbit/s; `None` while its link is down, or it doesn't tell.
    pub speed_mbps: Option<u32>,
    /// The fastest speed it and the far end both advertise, in Mbit/s, where it tells; `None`
    /// where it doesn't, or either advertises none.
    pub both_can_mbps: Option<u32>,
    /// Whether it is a Wi-Fi radio: an access point's clients are behind it.
    pub wifi: bool,
}

/// An LLDP neighbour a switch hears on one of its ports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Neighbour {
    /// The port it is heard on.
    pub port: u32,
    /// Its chassis id, when it is a hardware address: lowercase, as `02:00:00:00:00:21`.
    pub chassis: Option<String>,
    /// Its own port, when its port id names one by number (the digits at the end of its text).
    pub far_port: Option<u32>,
    /// The name it gives for itself.
    pub name: Option<String>,
}

/// One hardware address a switch's forwarding table learned on one of its ports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Learned {
    /// Lowercase, as `02:00:00:00:00:01`.
    pub hardware_address: String,
    pub port: u32,
}

/// One Wi-Fi client an access point reports on its radio, with its signal strength.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Station {
    /// Lowercase, as `02:00:00:00:00:01`.
    pub hardware_address: String,
    /// Its signal strength, in dBm (negative, as `-62`).
    pub signal_dbm: i32,
}
