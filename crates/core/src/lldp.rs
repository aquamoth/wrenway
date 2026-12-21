//! What something heard on a box port is, when nothing read it over SNMP (pure, #207): a switch
//! still set up for someone else's network, its management on a VLAN the box's port doesn't carry,
//! has no address on the LAN, and is heard only by its LLDP and by the tagged frames the box drops.
//! Either is enough to tell the owner it is there, so it can be factory reset and adopted.
//!
//! - Heard by tagged frames on a VLAN its port doesn't carry: a **switch**. Only a VLAN-aware switch
//!   tags frames, and the frames are its own.
//! - By LLDP that tells its capabilities: an **access point** when it says it is a WLAN access point;
//!   a **switch** when it says it bridges (a MAC bridge, a VLAN component, a two-port relay, a
//!   repeater); else a **device** (a phone, a computer, a router).
//! - By LLDP that tells none: a **device** when LLDP-MED says it is an endpoint; else a **switch**,
//!   as a GS1900 not at its factory settings was heard sending only what LLDP must have, and 802.3's
//!   MAC/PHY. Computers and phones that send LLDP at all tell their capabilities.
//!
//! LLDP can be spoofed: a laptop that claims to be a bridge is taken for a switch, trusted as cabled
//! (ADR 0003), and its port gets the trunk, as one that answers SNMP as a switch gets it already.

use wrenway_hal::{LldpCapability, LldpNeighbour};

use crate::state::InfrastructureKind;

/// What something heard on a box port is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// A switch or an access point.
    Infrastructure(InfrastructureKind),
    /// Anything else.
    Device,
}

/// What `neighbour` is, by its LLDP.
pub fn heard(neighbour: &LldpNeighbour) -> Heard {
    let bridges = [
        LldpCapability::Bridge,
        LldpCapability::CVlan,
        LldpCapability::SVlan,
        LldpCapability::TwoPortMacRelay,
        LldpCapability::Repeater,
    ];
    match &neighbour.capabilities {
        Some(told) if told.contains(&LldpCapability::AccessPoint) => {
            Heard::Infrastructure(InfrastructureKind::AccessPoint)
        }
        Some(told) if told.iter().any(|c| bridges.contains(c)) => Heard::Infrastructure(InfrastructureKind::Switch),
        Some(_) => Heard::Device,
        None if neighbour.med_endpoint => Heard::Device,
        None => Heard::Infrastructure(InfrastructureKind::Switch),
    }
}

/// Whether `neighbour`'s LLDP says outright that it is a switch or an access point, by its
/// capabilities, rather than [`heard`] taking it for one when it tells none: only then is a device
/// heard already at an address taken for one.
pub fn says_it_bridges(neighbour: &LldpNeighbour) -> bool {
    neighbour.capabilities.is_some() && heard(neighbour) != Heard::Device
}

/// The hardware address `neighbour` is known by: its chassis ID when that is a hardware address,
/// else the one its LLDP came from, lowercase. A switch sends LLDP from each port's own hardware
/// address, but its chassis ID is the one its management answers DHCP, ARP and SNMP from: a GS1900
/// sends from `…:73` on its port 10 with the chassis ID `…:69` (#207), and taking the sender for
/// it made a second item of the one switch.
pub fn identity(neighbour: &LldpNeighbour) -> String {
    let chassis = neighbour.chassis_id.to_ascii_lowercase();
    let octets: Vec<&str> = chassis.split(':').collect();
    let is_mac = octets.len() == 6 && octets.iter().all(|o| o.len() == 2 && o.chars().all(|c| c.is_ascii_hexdigit()));
    if is_mac { chassis } else { neighbour.hardware_address.to_ascii_lowercase() }
}

/// Its model, as its system description's first line gives it.
pub fn model(neighbour: &LldpNeighbour) -> Option<&str> {
    let first = neighbour.system_description.as_deref()?.lines().next()?.trim();
    (!first.is_empty()).then_some(first)
}

/// A local LLDP port ID is opaque. When a model's manifest declares `lldp_numeric_ports: Some(n)`,
/// a numeric port ID in `1..=n` is the printed port number on the switch.
pub fn printed_port(neighbour: &LldpNeighbour, numeric_ports: Option<u32>) -> Option<u32> {
    let max = numeric_ports?;
    neighbour.port_id.parse().ok().filter(|p| (1..=max).contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neighbour(capabilities: Option<&[LldpCapability]>, med_endpoint: bool) -> LldpNeighbour {
        LldpNeighbour {
            port: 2,
            hardware_address: "02:00:00:00:00:41".into(),
            chassis_id: "02:00:00:00:00:41".into(),
            port_id: "10".into(),
            system_name: None,
            system_description: None,
            management_address: None,
            capabilities: capabilities.map(<[_]>::to_vec),
            med_endpoint,
        }
    }

    #[test]
    fn a_bridge_is_a_switch_a_wlan_access_point_an_access_point_and_anything_else_a_device() {
        use LldpCapability::*;
        let switch = Heard::Infrastructure(InfrastructureKind::Switch);

        assert_eq!(heard(&neighbour(Some(&[Bridge]), false)), switch);
        assert_eq!(heard(&neighbour(Some(&[Bridge, Router]), false)), switch);
        assert_eq!(heard(&neighbour(Some(&[CVlan]), false)), switch);
        assert_eq!(
            heard(&neighbour(Some(&[Bridge, AccessPoint]), false)),
            Heard::Infrastructure(InfrastructureKind::AccessPoint)
        );
        assert_eq!(heard(&neighbour(Some(&[Telephone, Bridge]), true)), switch, "a phone with a PC port bridges");
        assert_eq!(heard(&neighbour(Some(&[Telephone]), true)), Heard::Device);
        assert_eq!(heard(&neighbour(Some(&[Station]), false)), Heard::Device);
        assert_eq!(heard(&neighbour(Some(&[Router]), false)), Heard::Device);
        assert_eq!(heard(&neighbour(Some(&[]), false)), Heard::Device, "it says it does nothing it tells");
    }

    #[test]
    fn one_that_tells_no_capabilities_is_a_switch_but_an_lldp_med_endpoint() {
        assert_eq!(heard(&neighbour(None, false)), Heard::Infrastructure(InfrastructureKind::Switch));
        assert_eq!(heard(&neighbour(None, true)), Heard::Device);
        assert!(!says_it_bridges(&neighbour(None, false)), "taken for one, not told");
        assert!(says_it_bridges(&neighbour(Some(&[LldpCapability::Bridge]), false)));
    }

    #[test]
    fn its_model_is_its_system_descriptions_first_line() {
        let described = |text: &str| LldpNeighbour { system_description: Some(text.into()), ..neighbour(None, false) };

        assert_eq!(model(&described("GS1900-10HP\nV2.90(AAZI.3)")), Some("GS1900-10HP"));
        assert_eq!(model(&described("  ")), None);
        assert_eq!(model(&neighbour(None, false)), None);
    }
}
