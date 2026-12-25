//! Pure, serialisable wiring readings returned by drivers that read a device over their own
//! channel (or during inspection) instead of SNMP.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// What a driver or SNMP reader read from one switch or access point.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemReading {
    /// Its firmware, as it tells it, its version first; `None` where it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    /// Its ports, in order.
    pub ports: Vec<ReadPort>,
    /// Each LLDP neighbour it hears, in the order of its ports.
    pub neighbours: Vec<Neighbour>,
    /// Each hardware address its forwarding table has learned, once, with the port.
    pub learned: Vec<Learned>,
    /// Whether `learned` is read from its own forwarding table: over SNMP, or from an adopted
    /// OpenWrt with its reader installed (#214). One that has none to read has who is behind it
    /// located by bursts instead (#221).
    #[serde(default)]
    pub forwarding_table: bool,
    /// An access point's Wi-Fi clients with their signal, where it lists them.
    pub stations: Vec<Station>,
    /// Whether an access point's Wi-Fi puts each client on its group's VLAN, where it tells (#434):
    /// one that asks the appliance's RADIUS server shows it that way too.
    #[serde(default)]
    pub wifi_by_group: bool,
    /// Each port's VLAN settings, by its number, where it tells them; `None` when it doesn't, so
    /// they can't be checked.
    pub vlans: Option<BTreeMap<u32, PortVlans>>,
    /// Its uplink, the port towards the box, where it tells it outright (e.g. a switch with no
    /// forwarding table to read). The wiring goes by it over what it learned.
    pub uplink: Option<u32>,
    /// The bridge guard as read back, independent of the observed wiring.
    #[serde(default)]
    pub guard: Guard,
    /// Each port's PoE, by its number, where the switch tells it (#237): none on a port without PoE,
    /// or on a switch that doesn't tell.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub poe: BTreeMap<u32, Poe>,
    /// Each port's byte counters, by its number, where the switch tells them (#340): none on a
    /// switch that doesn't.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub octets: BTreeMap<u32, Octets>,
    /// When its byte counters were read, by this process's clock, where the reader tells: their rate
    /// goes by it. Not serialised: another process's clock means nothing here.
    #[serde(skip)]
    pub octets_at: Option<tokio::time::Instant>,
}

/// One port's byte counters as the switch tells them (IF-MIB's `ifHCInOctets` and `ifHCOutOctets`,
/// or `ifInOctets` and `ifOutOctets` where it serves only those): what its traffic rate is worked
/// out from, between two readings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Octets {
    /// The bytes it received: what came in from the far end.
    pub received: u64,
    /// The bytes it sent.
    pub sent: u64,
    /// Whether they are 32-bit counters, which wrap at 2^32; 64-bit ones never do.
    #[serde(default)]
    pub wraps: bool,
}

/// What a light read of one switch or access point tells (#340): its ports' links, PoE and byte
/// counters, and nothing else, for reading it every few seconds while a page watches it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortsReading {
    /// Its ports, in order, as [`ItemReading::ports`] has them; what both ends can do isn't read,
    /// so it is `None` on each.
    pub ports: Vec<ReadPort>,
    /// As [`ItemReading::poe`].
    pub poe: BTreeMap<u32, Poe>,
    /// As [`ItemReading::octets`].
    pub octets: BTreeMap<u32, Octets>,
    /// As [`ItemReading::octets_at`].
    #[serde(skip)]
    pub octets_at: Option<tokio::time::Instant>,
}

/// One port's PoE, as the switch tells it (POWER-ETHERNET-MIB).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poe {
    /// Whether PoE is turned on for it.
    pub on: bool,
    /// What it is doing.
    pub power: PoePower,
    /// The class of the device it powers, 0 to 4, while it powers one.
    pub class: Option<u8>,
}

/// What a port's PoE is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoePower {
    /// It is turned off.
    Off,
    /// It looks for a device to power: nothing that takes power is plugged in.
    Searching,
    /// It powers a device.
    Delivering,
    /// It found a fault, or is under test.
    Fault,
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
