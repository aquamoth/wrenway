use serde::{Deserialize, Serialize};

pub use crate::state::ItemPort;

/// A link: a cable between two ports, each on an item of infrastructure, the appliance included.
/// The appliance works links out by itself ([`crate::wiring`]), from what it hears on its ports and
/// what its reported switches tell it over SNMP; the owner confirms one (`PATCH /links/{id}`), or
/// sets one by hand where it got one wrong or couldn't see it (`POST /links`), which wins over what
/// it works out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Link {
    /// The link's id: the end nearer the appliance, as `item:port` (`appliance:3`), since a port has
    /// one link at most. It stays while the link does.
    #[schema(example = "appliance:3")]
    pub id: String,
    pub spec: LinkSpec,
    pub status: LinkStatus,
}

/// What the owner said about a link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct LinkSpec {
    /// Whether the owner confirmed it, or set it by hand. A link nobody confirmed is one the
    /// appliance worked out by itself, which clients draw dashed.
    pub confirmed: bool,
}

/// What the appliance worked out about a link. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct LinkStatus {
    /// Its two ends: first the one nearer the appliance, then the other.
    pub ends: Vec<ItemPort>,
    /// Where the appliance worked it out from, or `by_hand` where the owner set it and the appliance
    /// doesn't work out the same.
    pub source: LinkSource,
    /// The speed it runs at now, in Mbit/s, where an end tells: the appliance's own port does, and a
    /// reported switch's port, over SNMP (the nearer end's, or else the farther's).
    pub speed_mbps: Option<u32>,
    /// The fastest speed both ends advertise, in Mbit/s, where an end tells (on the appliance's own
    /// port, where its NIC hears what the far end advertises; a switch doesn't over SNMP): what the
    /// cable could run at.
    pub both_can_mbps: Option<u32>,
}

/// What a client may change of a link (`PATCH /links/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkSpecPatch {
    /// `true` confirms the link as the appliance worked it out; `false` takes a confirmation back. A
    /// link set by hand stays confirmed (422 `set_by_hand`): set another by hand, or roll back.
    #[serde(default)]
    pub confirmed: Option<bool>,
}

/// A link the owner sets by hand (`POST /links`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewLinkSpec {
    /// Its two ends, the one nearer the appliance first: the appliance's own port (never the WAN's),
    /// or a reported switch's or access point's port, or the item alone where its port isn't known.
    #[schema(min_items = 2, max_items = 2)]
    pub ends: [ItemPort; 2],
}

/// The body of `POST /links`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewLink {
    pub spec: NewLinkSpec,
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
    /// The owner set it by hand, and the appliance doesn't work out the same (#149).
    ByHand,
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
