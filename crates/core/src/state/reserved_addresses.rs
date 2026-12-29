use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use super::{LanSubnet, checked_name};
use crate::refusal::Refusal;

/// An address kept for one hardware address (#496), by which the state has it
/// ([`super::State::reserved_addresses`]): the DHCP server gives it to that device and to nobody else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ReservedAddressSpec {
    /// The address: any in the subnet of an access group, but its first, which is the router's.
    #[schema(value_type = String, example = "192.168.42.20")]
    pub ip_address: Ipv4Addr,
    /// The name of a device the router hasn't seen yet, which it has once it turns up. Null when
    /// nobody gave one.
    #[serde(default)]
    #[schema(required, example = "Smart-home hub")]
    pub name: Option<String>,
}

/// An address to reserve, as a client writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReservedAddressSpecPatch {
    /// The address to reserve: any in the subnet of the access group the device is in, but its first,
    /// which is the router's. For a device the router hasn't seen yet, any in any group's: it goes into
    /// that group when it turns up.
    #[schema(example = "192.168.42.20")]
    pub ip_address: String,
    /// A name for a device the router hasn't seen yet: 1 to 64 characters. Left out, the name there is
    /// stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ReservedAddressSpecPatch {
    /// What is reserved once this is made of `current`, or why it can't be.
    pub fn apply_to(&self, current: Option<&ReservedAddressSpec>) -> Result<ReservedAddressSpec, Refusal> {
        let ip_address = self.ip_address.trim().parse().map_err(|_| {
            Refusal::invalid("invalid_address", "An IP address is written like 192.168.42.20.".to_string())
        })?;
        let name = match &self.name {
            Some(name) => Some(checked_name(name, "A device's")?),
            None => current.and_then(|current| current.name.clone()),
        };
        Ok(ReservedAddressSpec { ip_address, name })
    }
}

/// `text` as the state writes a hardware address, `02:00:00:00:00:01`: six bytes in hexadecimal, with
/// colons, dashes, dots or nothing between them, in either case. Refused when it isn't one, or is one
/// no device has as its own: a group address, or all zeros.
pub fn checked_hardware_address(text: &str) -> Result<String, Refusal> {
    let digits: String = text.trim().chars().filter(|c| !matches!(c, ':' | '-' | '.')).collect();
    let bytes = (digits.len() == 12 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u64::from_str_radix(&digits, 16).ok())
        .flatten()
        .map(u64::to_be_bytes);
    match bytes {
        Some([_, _, mac @ ..]) if mac != [0; 6] && mac[0] & 1 == 0 => {
            Ok(mac.map(|byte| format!("{byte:02x}")).join(":"))
        }
        _ => Err(Refusal::invalid(
            "invalid_hardware_address",
            "A hardware address is written like 02:00:00:00:00:01.".to_string(),
        )),
    }
}

impl LanSubnet {
    /// Whether the DHCP server may hand `address` out: it is in the subnet, and neither the network's
    /// own, the broadcast address nor the appliance's.
    pub fn hands_out(&self, address: Ipv4Addr) -> bool {
        let host = self.host_part(address);
        let broadcast = self.host_part(Ipv4Addr::BROADCAST);
        self.contains(address) && host > self.host_part(self.address()) && host < broadcast
    }

    /// The address of this subnet with the same host part as `address` has in `from`: `192.168.50.20`
    /// of `192.168.50.0/24` is `10.0.5.20` in `10.0.5.0/24`. `None` when this subnet hands out none such.
    pub fn same_host(&self, address: Ipv4Addr, from: &LanSubnet) -> Option<Ipv4Addr> {
        let moved = u32::from(self.network).checked_add(from.host_part(address)).map(Ipv4Addr::from)?;
        self.hands_out(moved).then_some(moved)
    }

    fn host_part(&self, address: Ipv4Addr) -> u32 {
        u32::from(address) & u32::MAX.checked_shr(u32::from(self.prefix)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hardware_address_is_taken_however_it_is_written_and_nothing_else_is() {
        for text in ["02:00:00:00:4F:21", " 02-00-00-00-4f-21 ", "0200.0000.4f21", "020000004F21"] {
            assert_eq!(checked_hardware_address(text).unwrap(), "02:00:00:00:4f:21", "{text}");
        }
        for text in ["", "02:00:00:00:4f", "02:00:00:00:4f:2g", "01:00:5e:00:00:01", "00:00:00:00:00:00", "é20000004f2"]
        {
            assert_eq!(checked_hardware_address(text).unwrap_err().code(), "invalid_hardware_address", "{text}");
        }
    }

    #[test]
    fn a_subnet_hands_out_everything_but_its_ends_and_the_routers_address() {
        let subnet = LanSubnet::slash_24(192, 168, 42);
        let hands_out = |last| subnet.hands_out(Ipv4Addr::new(192, 168, 42, last));

        assert_eq!([0, 1, 2, 254, 255].map(hands_out), [false, false, true, true, false]);
        assert!(!subnet.hands_out(Ipv4Addr::new(192, 168, 43, 20)));
    }

    #[test]
    fn an_address_keeps_its_host_part_in_another_subnet_that_has_room_for_it() {
        let from = LanSubnet::slash_24(192, 168, 50);
        let moved = |to: &str| to.parse::<LanSubnet>().unwrap().same_host(Ipv4Addr::new(192, 168, 50, 200), &from);

        assert_eq!(moved("10.0.5.0/24"), Some(Ipv4Addr::new(10, 0, 5, 200)));
        assert_eq!(moved("10.0.0.0/16"), Some(Ipv4Addr::new(10, 0, 0, 200)));
        assert_eq!(moved("10.0.5.0/25"), None);
    }
}
