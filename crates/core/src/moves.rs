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
//! - **on a reported switch or access point that does RADIUS** (one has asked the appliance's RADIUS
//!   server): a RADIUS Disconnect for the device's hardware address, sent to that switch or access
//!   point ([`Bounce::Radius`], RFC 5176). A switch authenticates the device again, and the
//!   appliance's answer puts it on its new group's VLAN; an access point disconnects it, and it
//!   rejoins. The device sees its link go, and asks for an address again at once;
//! - **on the box's own Wi-Fi**: the box takes it off that Wi-Fi ([`Bounce::Wifi`]), so it joins
//!   again, and asks for an address again at once;
//! - **anywhere else** (behind an inferred switch, or a switch that hasn't shown it does RADIUS):
//!   nothing. The box never drops a port with anything else behind it, since that would take every
//!   other device there down too, and the moved device would never see its own link drop. The DHCP
//!   server refuses to renew the address from its old subnet, so the device asks again when it
//!   hears the refusal, and at the latest when its lease ends: within 5 minutes on a group subnet
//!   ([`GROUP_LEASE_SECONDS`]).
//!
//! A move is a device the HAL was handed as served from one group subnet and is now handed as
//! served from another: moved to another group, or its group's subnet changed. A newcomer, a device
//! the DHCP area lists in no group, is served from the subnet of the group it names for newcomers:
//! Untrusted's from Activate on (#206), so a device the core just heard of, placed in Untrusted, is
//! served from the subnet it has its first address from, and doesn't move. Being served from a group
//! subnet for the first time (Activate) is no move: the device holds an address from the LAN subnet,
//! whose short leases ([`LAN_LEASE_SECONDS`]) bring it into its group's subnet within a minute. Nor
//! is the recovery admitting a device, which it serves from the LAN subnet, or putting it back. A
//! device in Home, whose subnet is the LAN subnet from first boot (#203), is served from the same
//! subnet before Activate and after, so Activate doesn't move it.

use std::collections::{BTreeMap, BTreeSet};

use wrenway_hal::{Dhcp, Networks};

use crate::{
    observations::SeenDevice,
    state::InfrastructureId,
    wiring::{Wiring, appliance},
};

/// How long a lease from a group subnet lasts: 4 minutes, so a device behind a switch that moved has
/// its new group's address within 5 whatever its DHCP client does with a refusal (#187). Most
/// clients hear the refusal when they renew, halfway through the lease (2 minutes);
/// systemd-networkd's hears it only when it rebinds, at seven eighths (3½ minutes), since it renews
/// on a socket no broadcast reaches; and one that heeds no refusal asks again when its lease ends
/// (4 minutes).
pub const GROUP_LEASE_SECONDS: u32 = 240;

/// How long a lease from the LAN subnet lasts: 2 minutes, the shortest dnsmasq hands out. Before
/// Activate every device is on the LAN subnet, so Activate moves each one outside Home into its
/// group's subnet within a minute (Home's subnet is the LAN subnet, #203). After it, a device the core
/// hasn't placed yet gets its first lease from Untrusted's subnet instead (#206).
pub const LAN_LEASE_SECONDS: u32 = 120;

/// What the box does for a device that moved, so that it asks for an address again at once.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bounce {
    /// Drop the link of this box port for a moment.
    Port(u32),
    /// Send a RADIUS Disconnect for `hardware_address` (lowercase) to the switch or access point at
    /// `client`, the address it asks the appliance's RADIUS server from.
    Radius { client: String, hardware_address: String },
    /// Take `hardware_address` (lowercase) off the box's own Wi-Fi, so that it joins again.
    Wifi { hardware_address: String },
}

/// The reported switches and access points that do RADIUS, each by its id, with the address it asks
/// the appliance's RADIUS server from: those a request has come from.
pub type DoingRadius = BTreeMap<InfrastructureId, String>;

/// What the HAL is handed that says which subnet each device is served from: the networks area,
/// which names each group's subnet, and the DHCP area, which names each group's devices.
#[derive(Debug, Clone, Copy)]
pub struct Serving<'a> {
    pub networks: &'a Networks,
    pub dhcp: &'a Dhcp,
}

/// The bounces for the devices moved from one group subnet to another, from `before` to `after`, by
/// where `wiring` has each of `devices`, in each place it is on (#256): each box port once, then each
/// Disconnect once, then each address to take off the box's own Wi-Fi once, in order.
/// A device attached to a switch or an access point in `radius` gets a Disconnect for each of its
/// hardware addresses that moved, wherever on it the wiring has it: one the switch holds no session
/// for is refused by the switch, and changes nothing. So does one on the box's own Wi-Fi, for each
/// of its hardware addresses that moved: one that isn't on it now is refused by the HAL.
pub fn bounces(
    before: Serving,
    after: Serving,
    devices: &[SeenDevice],
    wiring: &Wiring,
    radius: &DoingRadius,
) -> Vec<Bounce> {
    let (was, is) = (served(before), served(after));
    let moved = |device: &SeenDevice| -> Vec<String> {
        device
            .hardware_addresses
            .iter()
            .map(|address| address.to_ascii_lowercase())
            .filter(|address| matches!((was.of(address), is.of(address)), (Some(from), Some(to)) if from != to))
            .collect()
    };
    let mut bounces = BTreeSet::new();
    for device in devices {
        let addresses = moved(device);
        if addresses.is_empty() {
            continue;
        }
        // In each place it is on (#256): a box port it is alone on, the box's own Wi-Fi, and each
        // switch or access point that does RADIUS.
        for place in wiring.attachment_points(&device.id) {
            if place.point.item == appliance() {
                match place.point.port {
                    Some(port) => bounces.extend([Bounce::Port(port)]),
                    None => bounces.extend(addresses.iter().map(|a| Bounce::Wifi { hardware_address: a.clone() })),
                }
            } else if let Some(client) = radius.get(&place.point.item) {
                bounces.extend(addresses.iter().map(|hardware_address| Bounce::Radius {
                    client: client.clone(),
                    hardware_address: hardware_address.clone(),
                }));
            }
        }
    }
    bounces.into_iter().collect()
}

/// What takes the device with hardware address `address`, lowercase, off the home's Wi-Fi, wherever
/// `wiring` has it: a phone whose mobile internet the home uses, so that it stops using the Wi-Fi for its
/// own (#507). Nothing for one on a cable.
pub fn off_wifi(address: &str, devices: &[SeenDevice], wiring: &Wiring, radius: &DoingRadius) -> Vec<Bounce> {
    let is = |a: &String| a.eq_ignore_ascii_case(address);
    let Some(device) = devices.iter().find(|device| device.hardware_addresses.iter().any(is)) else {
        return Vec::new();
    };
    let hardware_address = address.to_string();
    let bounce = |item: &InfrastructureId, port: Option<u32>| match radius.get(item) {
        _ if *item == appliance() => {
            port.is_none().then(|| Bounce::Wifi { hardware_address: hardware_address.clone() })
        }
        client => Some(Bounce::Radius { client: client?.clone(), hardware_address: hardware_address.clone() }),
    };
    let places = wiring.attachment_points(&device.id);
    let bounces: BTreeSet<Bounce> = places.filter_map(|place| bounce(&place.point.item, place.point.port)).collect();
    bounces.into_iter().collect()
}

/// A group subnet, by the appliance's address in it and its prefix.
type Subnet<'a> = (&'a str, u8);

/// The group subnet each hardware address is served from, as one DHCP area hands it ([`served`]).
struct Served<'a> {
    /// Each address the DHCP area lists, lowercase, with its group's subnet: none for a group the
    /// networks area doesn't name, served from the LAN subnet.
    listed: BTreeMap<String, Option<Subnet<'a>>>,
    /// The subnet of the group that serves a newcomer, an address listed in no group (#206): none
    /// for the LAN subnet.
    newcomers: Option<Subnet<'a>>,
}

impl Served<'_> {
    /// The group subnet `address`, lowercase, is served from: none for the LAN subnet.
    fn of(&self, address: &str) -> Option<Subnet<'_>> {
        self.listed.get(address).copied().unwrap_or(self.newcomers)
    }
}

/// The group subnet each hardware address is served from: the appliance's address in it, and its
/// prefix. A device listed in a group the networks area doesn't name (the device the recovery admits)
/// is served from the LAN subnet, so it has none, and so is a newcomer while the DHCP area names no
/// group for newcomers.
fn served(serving: Serving<'_>) -> Served<'_> {
    let subnets: BTreeMap<&str, Subnet> =
        serving.networks.groups.iter().map(|g| (g.id.as_str(), (g.address.as_str(), g.prefix))).collect();
    let subnet = |id: &str| subnets.get(id).copied();
    let listed = serving
        .dhcp
        .groups
        .iter()
        .flat_map(|group| group.devices.iter().map(|device| (device.to_ascii_lowercase(), subnet(&group.id))))
        .collect();
    Served { listed, newcomers: serving.dhcp.newcomers.as_deref().and_then(subnet) }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use wrenway_hal::{DhcpGroup, GroupNetwork, HeardAddress};

    use super::*;
    use crate::{
        state::DeviceId,
        wiring::{Facts, wire},
    };

    const TABLET: &str = "02:00:00:00:00:01";
    const LAPTOP: &str = "02:00:00:00:00:02";
    const PRINTER: &str = "02:00:00:00:00:03";
    const HALL_SWITCH: &str = "02:00:00:00:00:21";
    /// The appliance's own address on the LAN, which the hall switch learns on its uplink.
    const THE_APPLIANCE: &str = "02:00:00:00:00:fe";
    /// The address the hall switch asks the appliance's RADIUS server from.
    const HALL_SWITCH_AT: &str = "192.0.2.21";

    fn hall() -> InfrastructureId {
        InfrastructureId("4".into())
    }

    /// The hall switch, which has asked the appliance's RADIUS server.
    fn doing_radius() -> DoingRadius {
        DoingRadius::from([(hall(), HALL_SWITCH_AT.to_string())])
    }

    fn disconnect(hardware_address: &str) -> Bounce {
        Bounce::Radius { client: HALL_SWITCH_AT.into(), hardware_address: hardware_address.into() }
    }

    fn device(id: &str, address: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![address.into()],
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    /// The tablet, the laptop and the printer.
    fn household() -> Vec<SeenDevice> {
        vec![device("1", TABLET), device("2", LAPTOP), device("3", PRINTER)]
    }

    /// The box with its WAN on port 1, having heard these addresses on these ports, and the hall
    /// switch a reported switch, which hasn't answered over SNMP.
    fn wired(heard: &[(&str, u32)], devices: &[SeenDevice]) -> Wiring {
        read(heard, devices, None)
    }

    /// The same, with these addresses heard on the box's own Wi-Fi too.
    fn wired_with_wifi(heard: &[(&str, u32)], wifi: &[&str], devices: &[SeenDevice]) -> Wiring {
        let heard = heard.iter().map(|(a, port)| HeardAddress::on_port(*a, *port));
        let heard: Vec<HeardAddress> = heard.chain(wifi.iter().map(|a| HeardAddress::on_wifi(*a))).collect();
        wire_heard(&heard, devices, None)
    }

    /// The same, with the hall switch's reading: its forwarding table learned these addresses on
    /// these of its eight ports, its uplink on port 8.
    fn read(heard: &[(&str, u32)], devices: &[SeenDevice], learned: Option<&[(&str, u32)]>) -> Wiring {
        let heard: Vec<HeardAddress> =
            heard.iter().map(|(a, port)| HeardAddress::on_port(a.to_string(), *port)).collect();
        wire_heard(&heard, devices, learned)
    }

    fn wire_heard(heard: &[HeardAddress], devices: &[SeenDevice], learned: Option<&[(&str, u32)]>) -> Wiring {
        use crate::readings::{ItemReading, Learned, ReadPort};
        let readings = learned.map(|learned| {
            let reading = ItemReading {
                firmware: None,
                ports: (1..=8)
                    .map(|port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false })
                    .collect(),
                neighbours: vec![],
                learned: learned
                    .iter()
                    .chain(&[(THE_APPLIANCE, 8)])
                    .map(|(a, port)| Learned { hardware_address: a.to_string(), port: *port })
                    .collect(),
                forwarding_table: true,
                stations: vec![],
                wifi_by_group: false,
                vlans: None,
                uplink: None,
                guard: Default::default(),
                poe: Default::default(),
                octets: Default::default(),
                octets_at: None,
            };
            (hall(), reading)
        });
        let readings = readings.into_iter().collect();
        let known = [(hall(), HALL_SWITCH.to_string())];
        // Everyone heard is on the network now.
        let online = heard.iter().map(|h| h.hardware_address.clone()).collect();
        wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard,
            online: &online,
            speeds: &BTreeMap::new(),
            devices,
            known: &known,
            untrusted: &[],
            black_holed: &[],
            readings: &readings,
            asked_radius: &Default::default(),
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

    /// The bounces from `before` to `after`, with no switch that does RADIUS.
    fn moved(before: &Areas, after: &Areas, devices: &[SeenDevice], wiring: &Wiring) -> Vec<Bounce> {
        moved_with(before, after, devices, wiring, &DoingRadius::new())
    }

    /// The bounces from `before` to `after`, with the switches in `radius` doing RADIUS.
    fn moved_with(
        before: &Areas,
        after: &Areas,
        devices: &[SeenDevice],
        wiring: &Wiring,
        radius: &DoingRadius,
    ) -> Vec<Bounce> {
        fn serving((networks, dhcp): &Areas) -> Serving<'_> {
            Serving { networks, dhcp }
        }
        bounces(serving(before), serving(after), devices, wiring, radius)
    }

    #[test]
    fn a_tablet_alone_on_a_box_port_moved_to_visitors_has_that_port_bounced() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2)], &devices);

        let bounces = moved(&serving(&[TABLET], &[]), &serving(&[], &[TABLET]), &devices, &wiring);

        assert_eq!(bounces, [Bounce::Port(2)]);
    }

    #[test]
    fn a_tablet_on_the_boxs_own_wifi_moved_to_visitors_is_taken_off_it_and_nobody_else_there_is() {
        // The laptop is on the box's Wi-Fi too, and stays in Home; the printer is alone on port 3.
        let devices = household();
        let wiring = wired_with_wifi(&[(PRINTER, 3)], &[TABLET, LAPTOP], &devices);

        let bounces = moved(
            &serving(&[TABLET, LAPTOP, PRINTER], &[]),
            &serving(&[LAPTOP], &[TABLET, PRINTER]),
            &devices,
            &wiring,
        );

        assert_eq!(bounces, [Bounce::Port(3), Bounce::Wifi { hardware_address: TABLET.into() }]);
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

    /// `areas` with Untrusted's subnet at `192.168.44.0/24`, serving newcomers from it, as from
    /// Activate on (#206), and these addresses listed in Untrusted and in the recovery group.
    fn with_newcomers((mut networks, mut dhcp): Areas, untrusted: &[&str], recovery: &[&str]) -> Areas {
        let address = "192.168.44.1".into();
        networks.groups.push(GroupNetwork { id: "untrusted".into(), address, prefix: 24, vlan: None });
        let group = |id: &str, devices: &[&str]| DhcpGroup {
            id: id.into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
        };
        dhcp.groups.extend([group("untrusted", untrusted), group("recovery", recovery)]);
        dhcp.newcomers = Some("untrusted".into());
        (networks, dhcp)
    }

    #[test]
    fn a_newcomer_placed_in_the_newcomers_group_stays_and_one_placed_elsewhere_moves() {
        // The tablet and the laptop, new, are served from Untrusted's subnet before the core places them.
        let devices = household();
        let wiring = wired(&[(TABLET, 2), (LAPTOP, 3)], &devices);
        let new = with_newcomers(serving(&[], &[]), &[], &[]);

        let placed = with_newcomers(serving(&[], &[]), &[TABLET], &[]);
        assert_eq!(moved(&new, &placed, &devices, &wiring), [], "it has its address in Untrusted's subnet already");
        let in_visitors = with_newcomers(serving(&[], &[LAPTOP]), &[TABLET], &[]);
        assert_eq!(moved(&new, &in_visitors, &devices, &wiring), [Bounce::Port(3)]);
    }

    #[test]
    fn the_device_the_recovery_admits_from_untrusted_onto_the_lan_subnet_and_back_is_not_bounced() {
        let devices = household();
        let wiring = wired(&[(TABLET, 2)], &devices);
        let in_untrusted = with_newcomers(serving(&[], &[]), &[TABLET], &[]);
        let admitted = with_newcomers(serving(&[], &[]), &[], &[TABLET]);

        assert_eq!(moved(&in_untrusted, &admitted, &devices, &wiring), [], "admitted");
        assert_eq!(moved(&admitted, &in_untrusted, &devices, &wiring), [], "the recovery closed");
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

    #[test]
    fn a_laptop_alone_on_a_port_of_a_switch_that_does_radius_gets_a_disconnect_there() {
        let devices = household();
        let wiring = read(&[(HALL_SWITCH, 4), (LAPTOP, 4)], &devices, Some(&[(LAPTOP, 5)]));

        let bounces =
            moved_with(&serving(&[LAPTOP], &[]), &serving(&[], &[LAPTOP]), &devices, &wiring, &doing_radius());

        assert_eq!(bounces, [disconnect(LAPTOP)], "the switch's port 4 on the box never drops");
    }

    #[test]
    fn a_laptop_on_a_switch_that_hasnt_shown_it_does_radius_is_left_to_its_next_renewal() {
        let devices = household();
        let wiring = read(&[(HALL_SWITCH, 4), (LAPTOP, 4)], &devices, Some(&[(LAPTOP, 5)]));

        let bounces = moved(&serving(&[LAPTOP], &[]), &serving(&[], &[LAPTOP]), &devices, &wiring);

        assert_eq!(bounces, [], "as behind an unmanaged switch");
    }

    #[test]
    fn a_laptop_behind_an_unmanaged_switch_on_a_port_of_a_switch_that_does_radius_is_left_to_its_next_renewal() {
        // The laptop and the printer behind the hall switch's port 5: an inferred switch, which the
        // hall switch doesn't authenticate per device.
        let devices = household();
        let wiring = read(&[(HALL_SWITCH, 4), (LAPTOP, 4), (PRINTER, 4)], &devices, Some(&[(LAPTOP, 5), (PRINTER, 5)]));

        let bounces = moved_with(
            &serving(&[LAPTOP, PRINTER], &[]),
            &serving(&[PRINTER], &[LAPTOP]),
            &devices,
            &wiring,
            &doing_radius(),
        );

        assert_eq!(bounces, []);
    }

    #[test]
    fn a_device_on_a_switch_that_does_radius_but_stays_in_its_group_gets_no_disconnect() {
        let devices = household();
        let wiring = read(&[(HALL_SWITCH, 4), (LAPTOP, 4), (TABLET, 4)], &devices, Some(&[(LAPTOP, 5), (TABLET, 6)]));

        let bounces = moved_with(
            &serving(&[LAPTOP, TABLET], &[]),
            &serving(&[TABLET], &[LAPTOP]),
            &devices,
            &wiring,
            &doing_radius(),
        );

        assert_eq!(bounces, [disconnect(LAPTOP)], "only the laptop moved");
    }

    #[test]
    fn a_tablet_alone_on_a_box_port_still_has_its_port_bounced_beside_a_disconnect_on_the_switch() {
        let devices = household();
        let wiring = read(&[(TABLET, 2), (HALL_SWITCH, 4), (LAPTOP, 4)], &devices, Some(&[(LAPTOP, 5)]));

        let bounces = moved_with(
            &serving(&[TABLET, LAPTOP], &[]),
            &serving(&[], &[TABLET, LAPTOP]),
            &devices,
            &wiring,
            &doing_radius(),
        );

        assert_eq!(bounces, [Bounce::Port(2), disconnect(LAPTOP)]);
    }

    #[test]
    fn activate_sends_no_disconnect_either() {
        let devices = household();
        let wiring = read(&[(HALL_SWITCH, 4), (LAPTOP, 4)], &devices, Some(&[(LAPTOP, 5)]));

        assert_eq!(moved_with(&serving(&[], &[]), &serving(&[LAPTOP], &[]), &devices, &wiring, &doing_radius()), []);
    }

    #[test]
    fn a_device_with_two_moved_addresses_on_a_switch_that_does_radius_gets_a_disconnect_for_each() {
        // Its cable and its Wi-Fi adapter, the switch having learned the newest.
        let laptop = SeenDevice { hardware_addresses: vec![PRINTER.into(), LAPTOP.into()], ..device("2", LAPTOP) };
        let devices = vec![laptop];
        let wiring = read(&[(HALL_SWITCH, 4), (LAPTOP, 4)], &devices, Some(&[(LAPTOP, 5)]));

        let bounces = moved_with(
            &serving(&[LAPTOP, &PRINTER.to_uppercase()], &[]),
            &serving(&[], &[LAPTOP, PRINTER]),
            &devices,
            &wiring,
            &doing_radius(),
        );

        assert_eq!(bounces, [disconnect(LAPTOP), disconnect(PRINTER)], "each by its lowercase address");
    }

    #[test]
    fn a_device_on_a_box_port_and_on_a_switch_that_does_radius_at_once_is_bounced_in_both_places() {
        // Its cable alone on the box's port 2, its Wi-Fi adapter behind the hall switch's port 5 (#256).
        let laptop = SeenDevice { hardware_addresses: vec![PRINTER.into(), LAPTOP.into()], ..device("2", LAPTOP) };
        let devices = vec![laptop];
        let wiring = read(&[(PRINTER, 2), (HALL_SWITCH, 4), (LAPTOP, 4)], &devices, Some(&[(LAPTOP, 5)]));

        let bounces = moved_with(
            &serving(&[LAPTOP, PRINTER], &[]),
            &serving(&[], &[LAPTOP, PRINTER]),
            &devices,
            &wiring,
            &doing_radius(),
        );

        assert_eq!(bounces, [Bounce::Port(2), disconnect(LAPTOP), disconnect(PRINTER)]);
    }
}
