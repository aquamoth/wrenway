use serde::{Deserialize, Serialize};

/// Area: networks. The appliance's ports and the networks on them. So far it carries only the WAN
/// port.
///
/// Every port listens for an upstream DHCP server whatever this says, and reports what it finds
/// on the observation stream ([`crate::Upstream`]); that is how the core picks the WAN.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Networks {
    // The WAN port, by the number printed on the box (from 1): where the internet comes in, and
    // what the appliance routes out through. Null while there is no WAN.
    pub wan: Option<u32>,
}
