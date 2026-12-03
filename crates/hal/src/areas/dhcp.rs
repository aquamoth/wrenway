use serde::{Deserialize, Serialize};

/// Area: DHCP. The appliance's own DHCP server, which hands out addresses to the household's
/// devices: the ports it serves on, and which devices it serves from their access group's subnet.
///
/// A device listed in one of `groups` gets its address from the rest of that group's subnet, as the
/// networks area names it ([`crate::GroupNetwork`]), with the appliance's address there as its
/// router and DNS server. Every other device (a switch or an access point, every device before
/// Activate, the device the recovery admits, and one the core hasn't heard of yet) gets its address
/// from the rest of the LAN subnet. A device listed in a group the networks area doesn't name is
/// served from the LAN subnet too.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Dhcp {
    // The ports the DHCP server hands out addresses on, by the numbers printed on the box. It
    // answers nobody on any other port: not on the WAN, and not where another router hands out
    // addresses already.
    pub ports: Vec<u32>,
    // The devices served from their access group's subnet, group by group. Empty before Activate.
    #[serde(default)]
    pub groups: Vec<DhcpGroup>,
}

/// The devices of one access group, which the DHCP server serves from the group's subnet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct DhcpGroup {
    // The group's id, as the core names it, such as "home": its subnet is the networks area's
    // group of that id.
    pub id: String,
    // The hardware addresses of its devices.
    pub devices: Vec<String>,
}
