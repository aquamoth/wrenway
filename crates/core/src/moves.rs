//! Moves (pure): what follows when a device moves to another access group, or its group to another
//! subnet, so that it gets an address in its group's subnet as it is now.
//!
//! The new group's rules apply at once whatever follows: the firewall knows a device by its hardware
//! address, so a pause or the Black hole never waits for its address. Only the address, and with it
//! separation by subnet, catches up, the strongest way its attachment point allows ([`bounces`]):
//!
//! - **alone on one of the box's own ports** (nothing else heard there): the box drops that port's
//!   link for a moment ([`Bounce::Port`]), as when its cable is pulled, so the device asks for an
//!   address again at once;
//! - **anywhere else** (behind a switch, inferred or reported): nothing. The box never drops a port
//!   with anything else behind it, since that would take every other device there down too, and the
//!   moved device would never see its own link drop. The DHCP server refuses to renew the address
//!   from its old subnet, so the device asks again at its next renewal, halfway through its lease:
//!   within 5 minutes on a group subnet ([`GROUP_LEASE_SECONDS`]).
//!
//! A move is a device the HAL was handed as served from one group subnet and is now handed as
//! served from another: moved to another group, or its group's subnet changed. Being served from a
//! group subnet for the first time (Activate, or a device the core just heard of) is no move: the
//! device holds an address from the LAN subnet, whose short leases ([`LAN_LEASE_SECONDS`]) bring it
//! into its group's subnet within a minute. Nor is the recovery admitting a device, which it serves
//! from the LAN subnet.
//!
//! Later a device on a reported or adopted switch or access point that can take one gets a RADIUS
//! Disconnect here.

use std::collections::{BTreeMap, BTreeSet};

use wrenway_hal::{Dhcp, Networks};

use crate::{observations::SeenDevice, wiring::Wiring};

/// How long a lease from a group subnet lasts: 10 minutes, so a device behind a switch that moved
/// renews, and is refused its old group's address, within 5.
pub const GROUP_LEASE_SECONDS: u32 = 600;

/// How long a lease from the LAN subnet lasts: 2 minutes, the shortest dnsmasq hands out. Before
/// Activate every device is on the LAN subnet, so Activate moves each into its group's subnet within
/// a minute; after it, a device the core hasn't heard of yet gets its first lease there, and moves
/// as quickly.
pub const LAN_LEASE_SECONDS: u32 = 120;

/// What the box does for a device that moved, so that it asks for an address again at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bounce {
    /// Drop the link of this box port for a moment.
    Port(u32),
}

/// What the HAL is handed that says which subnet each device is served from: the networks area,
/// which names each group's subnet, and the DHCP area, which names each group's devices.
#[derive(Debug, Clone, Copy)]
pub struct Serving<'a> {
    pub networks: &'a Networks,
    pub dhcp: &'a Dhcp,
}

/// The bounces for the devices moved from one group subnet to another, from `before` to `after`, by
/// where `wiring` has each of `devices`: each box port once, in order.
pub fn bounces(before: Serving, after: Serving, devices: &[SeenDevice], wiring: &Wiring) -> Vec<Bounce> {
    let (was, is) = (served(before), served(after));
    let moved = |device: &SeenDevice| {
        device.hardware_addresses.iter().any(|address| {
            let address = address.to_ascii_lowercase();
            matches!((was.get(&address), is.get(&address)), (Some(from), Some(to)) if from != to)
        })
    };
    let alone: BTreeMap<_, u32> =
        wiring.ports.iter().filter_map(|port| port.device.as_ref().map(|device| (device, port.port))).collect();
    let bounces: BTreeSet<Bounce> = devices
        .iter()
        .filter(|device| moved(device))
        .filter_map(|device| alone.get(&device.id).map(|port| Bounce::Port(*port)))
        .collect();
    bounces.into_iter().collect()
}

/// The group subnet each hardware address, lowercase, is served from: the appliance's address in
/// it, and its prefix. A device listed in a group the networks area doesn't name is served from the
/// LAN subnet, so it has none.
fn served(serving: Serving<'_>) -> BTreeMap<String, (&str, u8)> {
    let subnets: BTreeMap<&str, (&str, u8)> =
        serving.networks.groups.iter().map(|g| (g.id.as_str(), (g.address.as_str(), g.prefix))).collect();
    serving
        .dhcp
        .groups
        .iter()
        .filter_map(|group| Some((group, *subnets.get(group.id.as_str())?)))
        .flat_map(|(group, subnet)| group.devices.iter().map(move |device| (device.to_ascii_lowercase(), subnet)))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use wrenway_hal::{DhcpGroup, GroupNetwork, HeardAddress};

    use super::*;
    use crate::{
        state::{DeviceId, InfrastructureId},
        wiring::{Facts, wire},
    };

    const TABLET: &str = "02:00:00:00:00:01";
    const LAPTOP: &str = "02:00:00:00:00:02";
    const PRINTER: &str = "02:00:00:00:00:03";
    const HALL_SWITCH: &str = "02:00:00:00:00:21";

    fn device(id: &str, address: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![address.into()],
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    /// The tablet, the laptop and the printer.
    fn household() -> Vec<SeenDevice> {
        vec![device("1", TABLET), device("2", LAPTOP), device("3", PRINTER)]
    }

    /// The box with its WAN on port 1, having heard these addresses on these ports, and the hall
    /// switch a reported switch.
    fn wired(heard: &[(&str, u32)], devices: &[SeenDevice]) -> Wiring {
        let heard: Vec<HeardAddress> =
            heard.iter().map(|(a, port)| HeardAddress { hardware_address: a.to_string(), port: *port }).collect();
        let known = [(InfrastructureId("4".into()), HALL_SWITCH.to_string())];
        wire(Facts {
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard,
            speeds: &BTreeMap::new(),
            devices,
            known: &known,
            readings: &Default::default(),
        })
    }

    /// The networks and the DHCP areas, as the HAL is handed them.
    type Areas = (Networks, Dhcp);

    /// Home's subnet at `192.168.<home>.0/24` and Visitors' at `192.168.43.0/24`.
    fn subnets(home: u8) -> Networks {
        let group = |id: &str, third: u8| GroupNetwork {
            id: id.into(),
            address: format!("192.168.{third}.1"),
            prefix: 24,
            vlan: None,
        };
        Networks { groups: vec![group("home", home), group("visitors", 43)], ..Networks::default() }
    }

    /// The DHCP area serving these addresses from Home's and Visitors' subnets.
    fn serving(home: &[&str], visitors: &[&str]) -> Areas {
        let group = |id: &str, devices: &[&str]| DhcpGroup {
            id: id.into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
        };
        let dhcp = Dhcp {
            ports: vec![2, 3, 4],
            groups: vec![group("home", home), group("visitors", visitors)],
            ..Dhcp::default()
        };
        (subnets(42), dhcp)
    }

    /// The bounces from `before` to `after`.
    fn moved(before: &Areas, after: &Areas, devices: &[SeenDevice], wiring: &Wiring) -> Vec<Bounce> {
        fn serving((networks, dhcp): &Areas) -> Serving<'_> {
            Serving { networks, dhcp }
        }
        bounces(serving(before), serving(after), devices, wiring)
    }

    #[test]
    fn a_tablet_alone_on_a_box_port_moved_to_visitors_has_that_port_bounced() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2)], &devices);

        let bounces = moved(&serving(&[TABLET], &[]), &serving(&[], &[TABLET]), &devices, &wiring);

        assert_eq!(bounces, [Bounce::Port(2)]);
    }

    #[test]
    fn a_laptop_behind_an_unmanaged_switch_is_left_to_its_next_renewal() {
        // The laptop and the printer behind one port: an inferred switch.
        let devices = household();
        let wiring = wired(&[(LAPTOP, 3), (PRINTER, 3)], &devices);

        let bounces = moved(&serving(&[LAPTOP, PRINTER], &[]), &serving(&[PRINTER], &[LAPTOP]), &devices, &wiring);

        assert_eq!(bounces, [], "the printer's link never drops");
    }

    #[test]
    fn a_laptop_behind_a_reported_switch_is_left_to_its_next_renewal() {
        let devices = household();
        let wiring = wired(&[(HALL_SWITCH, 4), (LAPTOP, 4)], &devices);

        let bounces = moved(&serving(&[LAPTOP], &[]), &serving(&[], &[LAPTOP]), &devices, &wiring);

        assert_eq!(bounces, []);
    }

    #[test]
    fn a_device_never_heard_on_a_port_is_left_to_its_next_renewal() {
        let devices = household();

        let bounces = moved(&serving(&[TABLET], &[]), &serving(&[], &[TABLET]), &devices, &wired(&[], &devices));

        assert_eq!(bounces, []);
    }

    #[test]
    fn a_device_that_stays_in_its_group_is_not_bounced() {
        // Renamed, or another device moved: the tablet is served from Home all along.
        let devices = household();
        let wiring = wired(&[(TABLET, 2), (LAPTOP, 3)], &devices);

        let bounces = moved(&serving(&[TABLET, LAPTOP], &[]), &serving(&[TABLET], &[LAPTOP]), &devices, &wiring);

        assert_eq!(bounces, [Bounce::Port(3)], "only the laptop's port");
    }

    #[test]
    fn activate_bounces_nobody_since_the_short_lan_leases_bring_every_device_over() {
        // Before Activate the DHCP area serves nobody from a group subnet.
        let devices = household();
        let wiring = wired(&[(TABLET, 2), (LAPTOP, 3)], &devices);
        let before = (subnets(42), Dhcp { ports: vec![2, 3, 4], ..Dhcp::default() });

        assert_eq!(moved(&before, &serving(&[TABLET], &[LAPTOP]), &devices, &wiring), []);
        assert_eq!(moved(&serving(&[], &[]), &serving(&[TABLET], &[LAPTOP]), &devices, &wiring), []);
    }

    #[test]
    fn the_device_the_recovery_admits_onto_the_lan_subnet_is_not_bounced() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2)], &devices);

        assert_eq!(moved(&serving(&[TABLET], &[]), &serving(&[], &[]), &devices, &wiring), []);
    }

    #[test]
    fn two_devices_alone_on_two_ports_moved_at_once_have_each_port_bounced_once() {
        // The tablet answers by two hardware addresses (cable and Wi-Fi), both moved.
        let tablet = SeenDevice { hardware_addresses: vec![TABLET.into(), PRINTER.into()], ..device("1", TABLET) };
        let devices = vec![tablet, device("2", LAPTOP)];
        let wiring = wired(&[(TABLET, 3), (LAPTOP, 2)], &devices);

        let bounces = moved(
            &serving(&[TABLET, PRINTER, LAPTOP], &[]),
            &serving(&[], &[TABLET, PRINTER, LAPTOP]),
            &devices,
            &wiring,
        );

        assert_eq!(bounces, [Bounce::Port(2), Bounce::Port(3)]);
    }

    #[test]
    fn hardware_addresses_match_whatever_their_case() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2)], &devices);

        let bounces = moved(&serving(&[&TABLET.to_uppercase()], &[]), &serving(&[], &[TABLET]), &devices, &wiring);

        assert_eq!(bounces, [Bounce::Port(2)]);
    }

    #[test]
    fn a_tablet_alone_on_a_box_port_whose_group_changed_subnet_has_that_port_bounced() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2), (LAPTOP, 3), (PRINTER, 3)], &devices);
        let before = serving(&[TABLET, LAPTOP, PRINTER], &[]);
        let after = (subnets(50), before.1.clone());

        assert_eq!(moved(&before, &after, &devices, &wiring), [Bounce::Port(2)], "the switch on port 3 stays up");
    }

    #[test]
    fn another_groups_subnet_changed_bounces_nobody_in_this_one() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2)], &devices);
        let before = serving(&[TABLET], &[]);
        let mut after = before.clone();
        after.0.groups[1].address = "192.168.60.1".into();

        assert_eq!(moved(&before, &after, &devices, &wiring), []);
    }

    #[test]
    fn a_subnet_that_grew_or_shrank_is_a_move_too() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2)], &devices);
        let before = serving(&[TABLET], &[]);
        let mut after = before.clone();
        after.0.groups[0].prefix = 25;

        assert_eq!(moved(&before, &after, &devices, &wiring), [Bounce::Port(2)]);
    }
}
