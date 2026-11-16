use serde::{Deserialize, Serialize};

/// Area: DHCP. The appliance's own DHCP server, which hands out addresses to the household's
/// devices. So far it carries only the ports it serves on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Dhcp {
    // The ports the DHCP server hands out addresses on, by the numbers printed on the box. It
    // answers nobody on any other port: not on the WAN, and not where another router hands out
    // addresses already.
    pub ports: Vec<u32>,
}
