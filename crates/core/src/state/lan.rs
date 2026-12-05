use std::{fmt, net::Ipv4Addr};

use serde::{Deserialize, Serialize};

/// A subnet the appliance picks for itself: the LAN subnet, the network on the appliance's LAN ports
/// which its DHCP server hands out addresses from ([`crate::lan_pick`]), or an access group's group
/// subnet ([`crate::group_addressing`]). The appliance takes its first address. The LAN subnet is
/// saved as `{ "network": "192.168.37.0", "prefix": 24 }`, a group's as text ([`as_text`]).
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

impl std::str::FromStr for LanSubnet {
    type Err = String;

    /// A subnet as written, `192.168.42.0/24`: its network's address, with no bit of the host part
    /// set, and a prefix length from 1 to 30.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let wrong = || format!("{text:?} isn't a subnet written as 192.168.42.0/24");
        let (network, prefix) = text.trim().split_once('/').ok_or_else(wrong)?;
        let (network, prefix): (Ipv4Addr, u8) =
            (network.parse().map_err(|_| wrong())?, prefix.parse().map_err(|_| wrong())?);
        let subnet = LanSubnet { network, prefix };
        if !(1..=30).contains(&prefix) || !subnet.contains(network) || subnet.network != subnet.network_address() {
            return Err(wrong());
        }
        Ok(subnet)
    }
}

impl LanSubnet {
    /// The network's own address, with every bit of the host part zero.
    fn network_address(&self) -> Ipv4Addr {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix)).unwrap_or(0);
        Ipv4Addr::from(u32::from(self.network) & mask)
    }

    /// Whether this subnet and `other` share any address.
    pub fn overlaps(&self, other: &LanSubnet) -> bool {
        self.contains(other.network) || other.contains(self.network)
    }
}

/// The Infrastructure network: the network of the switches and access points the owner trusted,
/// with a subnet and a VLAN of its own, apart from every access group's, which the appliance picks
/// for itself ([`crate::group_addressing`]) and takes the subnet's first address in. Saved as `{
/// "subnet": "192.168.61.0/24", "vlan": 99 }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfrastructureNetwork {
    #[serde(with = "required_text")]
    pub subnet: LanSubnet,
    pub vlan: u16,
}

/// A subnet that is always there, saved as text, as [`as_text`] saves one that may not be.
mod required_text {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::LanSubnet;

    pub fn serialize<S: Serializer>(subnet: &LanSubnet, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&subnet.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<LanSubnet, D::Error> {
        String::deserialize(from)?.parse().map_err(serde::de::Error::custom)
    }
}

/// A subnet saved and served as text, `"192.168.42.0/24"`, as a group's spec holds it: the form
/// people read and write. (The LAN subnet itself is saved as its network and prefix.)
pub mod as_text {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::LanSubnet;

    pub fn serialize<S: Serializer>(subnet: &Option<LanSubnet>, to: S) -> Result<S::Ok, S::Error> {
        match subnet {
            Some(subnet) => to.serialize_str(&subnet.to_string()),
            None => to.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<LanSubnet>, D::Error> {
        Option::<String>::deserialize(from)?.map(|text| text.parse().map_err(serde::de::Error::custom)).transpose()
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

    #[test]
    fn as_text_it_reads_back_and_only_a_network_with_its_prefix_reads() {
        let subnet = LanSubnet::slash_24(192, 168, 42);

        assert_eq!(subnet.to_string().parse(), Ok(subnet));
        for wrong in ["192.168.42.1/24", "192.168.42.0", "192.168.42.0/31", "192.168.42.0/x", "router/24"] {
            assert!(wrong.parse::<LanSubnet>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn two_subnets_overlap_when_they_share_an_address() {
        let lan = LanSubnet::slash_24(192, 168, 37);

        assert!(lan.overlaps(&lan));
        assert!(lan.overlaps(&LanSubnet { network: Ipv4Addr::new(192, 168, 0, 0), prefix: 16 }));
        assert!(!lan.overlaps(&LanSubnet::slash_24(192, 168, 38)));
    }
}
