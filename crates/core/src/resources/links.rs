use serde::Serialize;

use crate::state::InfrastructureId;

/// A link: a cable between two ports, each on an item of infrastructure, the appliance included.
/// The appliance works links out by itself ([`crate::wiring`]), from what it hears on its ports and
/// what its reported switches tell it over SNMP; nobody sets one yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Link {
    /// The link's id: the end nearer the appliance, as `item:port` (`appliance:3`), since a port has
    /// one link at most. It stays while the link does.
    #[schema(example = "appliance:3")]
    pub id: String,
    pub status: LinkStatus,
}

/// What the appliance worked out about a link. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct LinkStatus {
    /// Its two ends: first the one nearer the appliance, then the other.
    pub ends: Vec<ItemPort>,
    /// Where the appliance worked it out from.
    pub source: LinkSource,
    /// Whether the owner confirmed it. Nobody can yet, so it is always false: every link is one the
    /// appliance worked out by itself.
    pub confirmed: bool,
    /// The speed it runs at now, in Mbit/s, where an end tells: the appliance's own port does, and a
    /// reported switch's port, over SNMP (the nearer end's, or else the farther's).
    pub speed_mbps: Option<u32>,
    /// The fastest speed both ends advertise, in Mbit/s, where an end tells (on the appliance's own
    /// port, where its NIC hears what the far end advertises; a switch doesn't over SNMP): what the
    /// cable could run at.
    pub both_can_mbps: Option<u32>,
}

/// A port on an item of infrastructure: an end of a link, or a device's attachment point.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, utoipa::ToSchema)]
pub struct ItemPort {
    /// The item, by its id: `appliance` for the appliance itself.
    #[schema(value_type = String, example = "appliance")]
    pub item: InfrastructureId,
    /// The port on it, by the number printed on it (a switch's bridge port number, which small
    /// switches print); absent where the appliance can't tell which (an inferred switch's, a switch
    /// that hasn't answered over SNMP, or an access point's Wi-Fi).
    pub port: Option<u32>,
}

/// Where the appliance worked a link out from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkSource {
    /// The appliance heard a switch or an access point it knows (reported) on its own port.
    BoxPort,
    /// The appliance heard several hardware addresses behind its own port, none of them a switch or
    /// an access point it knows: an inferred switch is there. Behind a reported switch's port, the
    /// switch learned several there, and no link leads there.
    SeveralAddresses,
    /// A reported switch or access point names the other over LLDP: each end's own reading says
    /// which port the other is heard on.
    Lldp,
    /// A reported switch learned the other on one of its ports, away from the appliance, in its
    /// forwarding table.
    ForwardingTable,
}

/// How strongly a device's attachment point keeps its access group's devices apart from other
/// groups' devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Separation {
    /// Traffic between groups has to pass the appliance: the device is alone on one of its ports.
    Strong,
    /// Devices can reach each other directly on the same wire: behind an inferred switch, or behind
    /// a switch on the LAN untagged.
    Weak,
}
