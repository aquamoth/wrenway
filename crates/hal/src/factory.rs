//! Finding devices at a factory address, and reaching one of them (#213): what
//! [`Hal::probe_factory`](crate::Hal::probe_factory) answers and what
//! [`Hal::relay`](crate::Hal::relay) gives.

use std::{net::Ipv4Addr, path::Path};

use serde::{Deserialize, Serialize};

use crate::{HalError, Networks, varlink::Endpoint};

/// Whether `address` may be probed as a device's factory or fallback address on the LAN untagged
/// ([`crate::Hal::probe_factory`]): an RFC 1918 private host address (neither `.0` nor `.255` in
/// its `/24`) outside every subnet the box serves on its LAN side (`networks`). Why not, if not.
pub fn probable_factory_address(address: Ipv4Addr, networks: Option<&Networks>) -> Result<(), String> {
    if !address.is_private() || matches!(address.octets()[3], 0 | 255) {
        return Err(format!("{address} isn't a private host address the HAL probes"));
    }
    let served = networks.into_iter().flat_map(|n| {
        let groups = n.groups.iter().map(|g| (g.address.as_str(), g.prefix));
        std::iter::once((n.lan_address.as_str(), n.lan_prefix)).chain(groups)
    });
    for (own, prefix) in served {
        let Ok(own) = own.parse::<Ipv4Addr>() else { continue };
        let mask = u32::MAX.checked_shl(32 - u32::from(prefix.min(32))).unwrap_or(0);
        if u32::from(own) & mask == u32::from(address) & mask {
            return Err(format!("{address} is in {own}/{prefix}, a subnet the box serves"));
        }
    }
    Ok(())
}

/// One device that answered for a factory address: a fresh switch at its first-boot address
/// (OpenWrt's `192.168.1.1`), say. Several may answer for the same address, each with its own
/// hardware address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct FactoryAnswer {
    // The hardware (MAC) address it answered from, lowercase and colon-separated: `02:00:00:00:00:31`.
    pub hardware_address: String,
    // The box's port it was heard on, by the number printed on the box, where the HAL can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u32>,
}

/// Where the core connects for a TCP stream to one device at a factory address. One of the two is
/// set.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Relay {
    // A Unix socket's file name, in the HAL's own socket directory, next to its Varlink socket
    // (`relay-….sock`): the Debian HAL's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket: Option<String>,
    // An address and port on the loopback (`127.0.0.1:40001`): the hardware simulator's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

impl Relay {
    /// Where to connect for it, the HAL being at `hal`: the socket in the directory of the HAL's own
    /// socket, or the address on the loopback. Refused for a relay that names neither, a socket file
    /// name that is a path, a socket beside a HAL that isn't on one, or an address off the loopback.
    pub fn endpoint(&self, hal: &Endpoint) -> Result<Endpoint, HalError> {
        let refused = |why: String| Err(HalError::Failed(format!("the HAL's relay {self:?}: {why}")));
        match (&self.socket, &self.address, hal) {
            (Some(name), None, Endpoint::Unix(path)) => {
                let plain = Path::new(name).file_name().is_some_and(|n| n == name.as_str());
                match (plain, path.parent()) {
                    (true, Some(dir)) => Ok(Endpoint::Unix(dir.join(name))),
                    _ => refused("no socket file name in the HAL's directory".into()),
                }
            }
            (Some(_), None, Endpoint::Tcp(_)) => refused("a socket beside a HAL reached over TCP".into()),
            (None, Some(address), _) => format!("tcp:{address}").parse().or_else(|e| refused(format!("{e}"))),
            _ => refused("it names no single place".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay(socket: Option<&str>, address: Option<&str>) -> Relay {
        Relay { socket: socket.map(String::from), address: address.map(String::from) }
    }

    #[test]
    fn a_relays_socket_is_in_the_directory_of_the_hals_own_and_its_address_on_the_loopback() {
        let hal = Endpoint::Unix("/run/wrenway/hal.sock".into());

        assert_eq!(
            relay(Some("relay-1.sock"), None).endpoint(&hal),
            Ok(Endpoint::Unix("/run/wrenway/relay-1.sock".into()))
        );
        assert_eq!(relay(None, Some("127.0.0.1:40001")).endpoint(&hal), Ok(Endpoint::loopback(40001)));
        assert!(relay(Some("../elsewhere.sock"), None).endpoint(&hal).is_err());
        assert!(relay(None, Some("192.0.2.1:443")).endpoint(&hal).is_err(), "off the loopback");
        assert!(relay(None, None).endpoint(&hal).is_err());
        assert!(relay(Some("relay-1.sock"), Some("127.0.0.1:40001")).endpoint(&hal).is_err());
        assert!(relay(Some("relay-1.sock"), None).endpoint(&Endpoint::loopback(8441)).is_err());
    }

    #[test]
    fn only_rfc1918_host_addresses_outside_served_subnets_are_probable() {
        use crate::GroupNetwork;
        let lan = |address: &str, prefix| Networks {
            wan: None,
            lan_address: address.into(),
            lan_prefix: prefix,
            groups: vec![],
            trunks: vec![],
            ..Networks::default()
        };
        assert_eq!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 1), None), Ok(()));
        assert_eq!(probable_factory_address(Ipv4Addr::new(192, 168, 0, 239), None), Ok(()));
        assert_eq!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 2), None), Ok(()));
        assert_eq!(probable_factory_address(Ipv4Addr::new(10, 0, 0, 1), None), Ok(()));
        assert_eq!(probable_factory_address(Ipv4Addr::new(172, 16, 1, 1), None), Ok(()));
        assert!(probable_factory_address(Ipv4Addr::new(198, 51, 100, 1), None).is_err(), "public");
        assert!(probable_factory_address(Ipv4Addr::new(127, 0, 0, 1), None).is_err(), "loopback");
        assert!(probable_factory_address(Ipv4Addr::new(169, 254, 1, 1), None).is_err(), "link-local");
        assert!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 0), None).is_err(), "network address");
        assert!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 255), None).is_err(), "broadcast address");
        assert!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 1), Some(&lan("192.168.1.1", 24))).is_err());
        assert!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 1), Some(&lan("192.168.0.1", 16))).is_err());
        let group = GroupNetwork { id: "home".into(), address: "192.168.1.129".into(), prefix: 25, vlan: Some(10) };
        let with_group = Networks { groups: vec![group], ..lan("192.168.37.1", 24) };
        assert_eq!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 1), Some(&with_group)), Ok(()));
        let group = GroupNetwork { id: "home".into(), address: "192.168.1.1".into(), prefix: 24, vlan: Some(10) };
        let with_group = Networks { groups: vec![group], ..lan("192.168.37.1", 24) };
        assert!(probable_factory_address(Ipv4Addr::new(192, 168, 1, 1), Some(&with_group)).is_err());
    }
}
