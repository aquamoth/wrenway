//! Host routes (pure): which devices the box reaches through a group VLAN's device rather than the
//! bridge.
//!
//! A group's subnet is on two links at once: on the bridge, untagged, for the group's devices the
//! DHCP server serves by hardware address, and on the group VLAN's device, for those a switch or an
//! access point put on the group's VLAN. The bridge holds the subnet's route, so the box would send
//! everything for the subnet out untagged. So each device the box hears on a group VLAN's device
//! gets a route of its own there (`/32`), for as long as the neighbour table has an entry for it
//! there that came from it; and the bridge answers ARP for it (a proxy entry), so the group's
//! devices on the untagged LAN reach it through the box, in the subnet they share. The VLAN's
//! device answers ARP for those in turn (`proxy_arp`, a sysctl the renderer sets).
//!
//! When an address answers on the bridge again (`REACHABLE`), its route goes. The neighbour
//! watcher skips that bridge entry while the same host still answers on its VLAN too. Its
//! bridge entry from before it moved onto the VLAN tells nothing: it still carries the device's
//! hardware address while the kernel probes it (`STALE`, `DELAY`, `PROBE`), until it fails (#199).
//! The route goes too once the VLAN's entry failed or went. Only an address in the VLAN's own group subnet counts, so a
//! device can't draw another's traffic to it by answering for an address elsewhere. The neighbour
//! table's edge ([`crate::neighbours`]) feeds this each entry, and carries out each change.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr},
};

use crate::presence::{Entry, Key, State};

/// The routing protocol the box's host routes carry, by which it tells them from any other route.
pub const PROTOCOL: u8 = 87;

/// A group VLAN's device, as the box has it now: its interface's index, its VLAN, and the
/// appliance's address on it with the prefix of the group's subnet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VlanDevice {
    pub index: u32,
    /// The VLAN's ID, from the device's name (`lan.<id>`).
    pub id: u16,
    pub address: Ipv4Addr,
    pub prefix: u8,
}

impl VlanDevice {
    /// Whether `ip` is a device's address in the VLAN's subnet: neither the appliance's, nor the
    /// subnet's own, nor its broadcast.
    pub(crate) fn holds(&self, ip: Ipv4Addr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix)).unwrap_or(0);
        let (network, ip) = (u32::from(self.address) & mask, u32::from(ip));
        ip & mask == network && ip != network && ip != network | !mask && ip != u32::from(self.address)
    }
}

/// Where an entry of the neighbour table is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// On a group VLAN's device.
    Vlan(VlanDevice),
    /// On the bridge, the LAN untagged.
    Bridge,
    /// Anywhere else.
    Elsewhere,
}

impl Link {
    /// The VLAN an entry here is on: a VLAN's device's; none on the bridge, or anywhere else.
    pub fn vlan(self) -> Option<VlanDevice> {
        match self {
            Link::Vlan(device) => Some(device),
            Link::Bridge | Link::Elsewhere => None,
        }
    }
}

/// A host route: a device's address, through a group VLAN's device, by its interface's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Route {
    pub ip: Ipv4Addr,
    pub interface: u32,
}

/// What to change on the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Add the route, and the bridge's proxy entry for its address.
    Add(Route),
    /// Delete the route, and the bridge's proxy entry for its address.
    Remove(Route),
}

/// The host routes the box has, as this run made them.
#[derive(Debug, Default)]
pub struct HostRoutes {
    /// Each device's address, with the VLAN device's index it is routed through.
    routes: BTreeMap<Ipv4Addr, u32>,
}

impl HostRoutes {
    /// The kernel reported `entry`, new or changed, on `link`.
    pub fn seen(&mut self, entry: &Entry, link: Link) -> Vec<Change> {
        let IpAddr::V4(ip) = entry.ip else { return vec![] };
        let from_the_device =
            entry.hardware_address.is_some() && matches!(entry.state, State::Confirmed | State::Unproven);
        let routed = self.routes.get(&ip).copied();
        match link {
            Link::Vlan(vlan) if vlan.holds(ip) && from_the_device && routed != Some(vlan.index) => {
                let mut changes: Vec<Change> = self.remove(ip).into_iter().collect();
                self.routes.insert(ip, vlan.index);
                changes.push(Change::Add(Route { ip, interface: vlan.index }));
                changes
            }
            Link::Vlan(vlan) if entry.state == State::Failed && routed == Some(vlan.index) => {
                self.remove(ip).into_iter().collect()
            }
            // Only an answer: the bridge's entry from before it moved onto the VLAN still carries its
            // hardware address while the kernel probes it (`STALE`, `DELAY`, `PROBE`), until it fails.
            Link::Bridge if entry.hardware_address.is_some() && entry.state == State::Confirmed => {
                self.remove(ip).into_iter().collect()
            }
            _ => vec![],
        }
    }

    /// The kernel deleted the entry for `key`.
    pub fn deleted(&mut self, (interface, ip): Key) -> Vec<Change> {
        match ip {
            IpAddr::V4(ip) if self.routes.get(&ip) == Some(&interface) => self.remove(ip).into_iter().collect(),
            _ => vec![],
        }
    }

    /// The whole table now, each entry on its link, and the host routes the box has (`routed`, as
    /// listed, perhaps from before the HAL restarted): what to change so the routes follow it.
    pub fn listed(&mut self, entries: &[(Entry, Link)], routed: &[Route]) -> Vec<Change> {
        self.routes.clear();
        for (entry, link) in entries {
            // Remembers each route the entries call for; the box's are compared below.
            let _ = self.seen(entry, *link);
        }
        let wanted: BTreeSet<Route> =
            self.routes.iter().map(|(ip, interface)| Route { ip: *ip, interface: *interface }).collect();
        let had: BTreeSet<Route> = routed.iter().copied().collect();
        let removed = had.difference(&wanted).map(|r| Change::Remove(*r));
        let added = wanted.difference(&had).map(|r| Change::Add(*r));
        removed.chain(added).collect()
    }

    fn remove(&mut self, ip: Ipv4Addr) -> Option<Change> {
        self.routes.remove(&ip).map(|interface| Change::Remove(Route { ip, interface }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: VlanDevice = VlanDevice { index: 20, id: 10, address: Ipv4Addr::new(192, 168, 42, 1), prefix: 24 };
    const PHONE: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 55);

    fn entry(interface: u32, ip: Ipv4Addr, state: State, from_a_device: bool) -> Entry {
        Entry {
            interface,
            vlan: None,
            ip: IpAddr::V4(ip),
            state,
            hardware_address: from_a_device.then(|| "02:00:00:00:00:01".to_string()),
            managed: false,
        }
    }

    fn on_home(ip: Ipv4Addr, state: State, from_a_device: bool) -> (Entry, Link) {
        (entry(HOME.index, ip, state, from_a_device), Link::Vlan(HOME))
    }

    fn route(ip: Ipv4Addr) -> Route {
        Route { ip, interface: HOME.index }
    }

    #[test]
    fn a_device_heard_on_a_group_vlan_is_routed_there_until_its_entry_fails() {
        let mut routes = HostRoutes::default();
        let (heard, on) = on_home(PHONE, State::Unproven, true);

        assert_eq!(routes.seen(&heard, on), [Change::Add(route(PHONE))]);
        assert_eq!(routes.seen(&entry(HOME.index, PHONE, State::Confirmed, true), on), [], "once");
        assert_eq!(routes.seen(&entry(HOME.index, PHONE, State::Failed, false), on), [Change::Remove(route(PHONE))]);
    }

    #[test]
    fn an_address_only_asked_for_or_outside_the_vlans_subnet_or_the_appliances_is_never_routed() {
        let mut routes = HostRoutes::default();

        for (ip, state, from_a_device) in [
            (PHONE, State::Unproven, false),
            (Ipv4Addr::new(8, 8, 8, 8), State::Confirmed, true),
            (Ipv4Addr::new(192, 168, 43, 5), State::Confirmed, true),
            (HOME.address, State::Confirmed, true),
            (Ipv4Addr::new(192, 168, 42, 255), State::Confirmed, true),
        ] {
            let (heard, on) = on_home(ip, state, from_a_device);
            assert_eq!(routes.seen(&heard, on), [], "{ip}");
        }
    }

    #[test]
    fn a_device_that_answers_on_the_bridge_again_or_whose_entry_went_is_routed_there_no_more() {
        let mut routes = HostRoutes::default();
        let (heard, on) = on_home(PHONE, State::Confirmed, true);
        routes.seen(&heard, on);

        assert_eq!(routes.seen(&entry(7, PHONE, State::Unproven, false), Link::Bridge), [], "only asked for");
        assert_eq!(routes.seen(&entry(7, PHONE, State::Unproven, true), Link::Bridge), [], "proves nothing");
        assert_eq!(routes.seen(&entry(7, PHONE, State::Confirmed, true), Link::Bridge), [Change::Remove(route(PHONE))]);
        routes.seen(&heard, on);
        assert_eq!(routes.deleted((7, IpAddr::V4(PHONE))), [], "another link's entry");
        assert_eq!(routes.deleted((HOME.index, IpAddr::V4(PHONE))), [Change::Remove(route(PHONE))]);
    }

    #[test]
    fn a_device_that_moved_onto_a_group_vlan_stays_routed_there_while_its_bridge_entry_is_probed_and_fails() {
        let mut routes = HostRoutes::default();
        let on_the_bridge = |state, from_a_device| entry(7, PHONE, state, from_a_device);
        assert_eq!(routes.seen(&on_the_bridge(State::Confirmed, true), Link::Bridge), [], "untagged");

        // Served on the VLAN: dnsmasq puts it in the ARP cache there (STALE), and then the kernel
        // probes the bridge's entry, which still carries its hardware address until it fails.
        let (served, on) = on_home(PHONE, State::Unproven, true);
        assert_eq!(routes.seen(&served, on), [Change::Add(route(PHONE))]);
        for (state, what) in [(State::Unproven, "STALE"), (State::Unproven, "DELAY"), (State::Unproven, "PROBE")] {
            assert_eq!(routes.seen(&on_the_bridge(state, true), Link::Bridge), [], "{what} proves nothing");
        }
        assert_eq!(routes.seen(&on_the_bridge(State::Failed, false), Link::Bridge), []);
        assert_eq!(routes.seen(&entry(HOME.index, PHONE, State::Confirmed, true), on), [], "still routed there");

        // Back untagged, it answers the bridge's probe.
        assert_eq!(routes.seen(&on_the_bridge(State::Confirmed, true), Link::Bridge), [Change::Remove(route(PHONE))]);
    }

    #[test]
    fn a_listing_keeps_the_routes_still_called_for_removes_the_rest_and_adds_what_is_missing() {
        let mut routes = HostRoutes::default();
        let tablet = Ipv4Addr::new(192, 168, 42, 56);
        let gone = Ipv4Addr::new(192, 168, 42, 57);

        let changes = routes.listed(
            &[on_home(PHONE, State::Confirmed, true), on_home(tablet, State::Unproven, true)],
            &[route(PHONE), route(gone)],
        );

        assert_eq!(changes, [Change::Remove(route(gone)), Change::Add(route(tablet))]);
        assert_eq!(routes.deleted((HOME.index, IpAddr::V4(tablet))), [Change::Remove(route(tablet))]);
    }
}
