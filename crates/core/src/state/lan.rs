use std::{fmt, net::Ipv4Addr};

use serde::{Deserialize, Serialize};

/// The LAN subnet: the network on the appliance's LAN ports, which its DHCP server hands out
/// addresses from. The appliance picks it by itself ([`crate::lan_pick`]), and takes its first
/// address. Saved as `{ "network": "192.168.37.0", "prefix": 24 }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanSubnet {
    /// The network's own address, its host part zero: `192.168.37.0`.
    pub network: Ipv4Addr,
    /// How many leading bits name the network: 24.
    pub prefix: u8,
}

impl LanSubnet {
    /// The `/24` whose network is `a.b.c.0`.
    pub const fn slash_24(a: u8, b: u8, c: u8) -> Self {
        LanSubnet { network: Ipv4Addr::new(a, b, c, 0), prefix: 24 }
    }

    /// The appliance's own address on the LAN: the subnet's first, `192.168.37.1`.
    pub fn address(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.network) + 1)
    }

    /// Whether `address` is in the subnet.
    pub fn contains(&self, address: Ipv4Addr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix)).unwrap_or(0);
        u32::from(address) & mask == u32::from(self.network) & mask
    }
}

impl fmt::Display for LanSubnet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_appliance_takes_the_first_address_of_the_subnet() {
        let lan = LanSubnet::slash_24(192, 168, 37);

        assert_eq!(lan.address(), Ipv4Addr::new(192, 168, 37, 1));
        assert_eq!(lan.to_string(), "192.168.37.0/24");
    }

    #[test]
    fn a_subnet_contains_its_own_addresses_only() {
        let lan = LanSubnet::slash_24(192, 168, 37);

        assert!(lan.contains(Ipv4Addr::new(192, 168, 37, 0)));
        assert!(lan.contains(Ipv4Addr::new(192, 168, 37, 254)));
        assert!(!lan.contains(Ipv4Addr::new(192, 168, 38, 1)));
        assert!(!lan.contains(Ipv4Addr::new(10, 168, 37, 1)));
    }

    #[test]
    fn it_is_saved_as_its_network_and_prefix() {
        let lan = LanSubnet::slash_24(192, 168, 37);

        let saved = serde_json::to_value(lan).unwrap();

        assert_eq!(saved, serde_json::json!({ "network": "192.168.37.0", "prefix": 24 }));
        assert_eq!(serde_json::from_value::<LanSubnet>(saved).unwrap(), lan);
    }
}
