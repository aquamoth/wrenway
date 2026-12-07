use serde::{Deserialize, Serialize};

/// Area: networks. The appliance's ports and the networks on them: the WAN port, and on every other
/// port the LAN subnet and each access group's group subnet, with the appliance's own address in
/// each; and the ports that carry every group VLAN tagged.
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
///
/// **A group on the LAN subnet** (contract version 31, #203): one group's subnet may be the LAN subnet
/// itself, its `address` the LAN address and its `prefix` the LAN's, as Home's is on a box set up
/// since #203, whose first network is Home's. It is the LAN: the appliance holds that address once,
/// and the DHCP server serves the group's devices from the LAN subnet as it serves every device it
/// names in no group ([`crate::Dhcp`]). Its group VLAN, when it has one, carries the LAN subnet too,
/// as a group VLAN carries its group's subnet. Any other overlap is refused.
///
/// **Group VLANs.** Each group subnet also has a group VLAN ([`GroupNetwork::vlan`]). The LAN is
/// untagged on VLAN 1 on every port the DHCP server serves; only the `trunks` carry the group VLANs
/// too, every one of them, tagged: the ports the core found a switch or an access point it knows
/// on, which puts each device on its group's VLAN. A frame tagged with a group's VLAN on a trunk is
/// that group's whatever its hardware address: its device gets its address from the group's subnet,
/// and the group's rules. A tagged frame on any other port reaches nothing, so a device can't tag
/// itself into another group.
///
/// **The Infrastructure network.** The core lists the network of the switches and access points the
/// owner trusted as a group of its own, `infrastructure`, before Activate too, with its VLAN: it is
/// no access group, but the HAL handles it as one, and its VLAN is carried on the trunks like a
/// group VLAN. Before Activate the access groups have no VLAN, so the trunks carry it alone.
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
    // Each access group's own subnet, on the same ports as the LAN subnet; one may be the LAN
    // subnet itself. Empty until the core has picked them.
    #[serde(default)]
    pub groups: Vec<GroupNetwork>,
    // The served ports that carry every group VLAN tagged, beside the LAN untagged, by the numbers
    // printed on the box: those leading to a switch or an access point the core knows. Every other
    // port carries the LAN untagged only.
    #[serde(default)]
    pub trunks: Vec<u32>,
}

/// One access group's group subnet, with the appliance's own address in it, and its group VLAN.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct GroupNetwork {
    // The group's id, as the core names it, such as "home".
    pub id: String,
    // The appliance's own IPv4 address in the group's subnet, such as "192.168.42.1": the subnet's
    // first. The group's devices find their router and their DNS server there.
    pub address: String,
    // The subnet's prefix length, such as 24.
    pub prefix: u8,
    // The group's VLAN ID, from 2 to 4094 (1 is the LAN's, untagged), such as 10: on a trunk, a
    // frame tagged with it is the group's. Null for a group that has none yet.
    #[serde(default)]
    pub vlan: Option<u16>,
}
