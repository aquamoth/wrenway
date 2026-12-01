use serde::{Deserialize, Serialize};

/// Area: networks. The appliance's ports and the networks on them: the WAN port, and the LAN
/// subnet on every other port, with the appliance's own address in it.
///
/// Every port listens for an upstream DHCP server whatever this says, and reports what it finds
/// on the observation stream ([`crate::Upstream`]); that is how the core picks the WAN. The core
/// picks the LAN subnet too, and may move it before Activate, when an upstream lease lands in it.
/// The DHCP server serves from the rest of the LAN subnet.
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
}
