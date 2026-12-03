use serde::{Deserialize, Serialize};

/// Area: networks. The appliance's ports and the networks on them: the WAN port, and on every other
/// port the LAN subnet and each access group's group subnet, with the appliance's own address in
/// each.
///
/// Every port listens for an upstream DHCP server whatever this says, and reports what it finds
/// on the observation stream ([`crate::Upstream`]); that is how the core picks the WAN. The core
/// picks the LAN subnet too, and may move it before Activate, when an upstream lease lands in it.
/// The DHCP server serves from the rest of the LAN subnet, and from the rest of each group subnet
/// (see [`crate::Dhcp`]).
///
/// The group subnets share the LAN's ports with the LAN subnet, untagged: a device's frames reach
/// the appliance the same way whichever subnet its address is in, and traffic between two of them
/// is routed through the appliance, as traffic to the internet is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Networks {
    // The WAN port, by the number printed on the box (from 1): where the internet comes in, and
    // what the appliance routes out through. Null while there is no WAN.
    pub wan: Option<u32>,
    // The appliance's own IPv4 address on the LAN, such as "192.168.37.1": the LAN subnet's first.
    pub lan_address: String,
    // The LAN subnet's prefix length, such as 24: the subnet is lan_address with every bit past
    // these set to zero.
    pub lan_prefix: u8,
    // Each access group's own subnet, on the same ports as the LAN subnet. Empty until the core
    // has picked them.
    #[serde(default)]
    pub groups: Vec<GroupNetwork>,
}

/// One access group's group subnet, with the appliance's own address in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct GroupNetwork {
    // The group's id, as the core names it, such as "home".
    pub id: String,
    // The appliance's own IPv4 address in the group's subnet, such as "192.168.42.1": the subnet's
    // first. The group's devices find their router and their DNS server there.
    pub address: String,
    // The subnet's prefix length, such as 24.
    pub prefix: u8,
}
