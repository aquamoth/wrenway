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
//!
//! A device that answered on the bridge before its route was added answers there still, as far as
//! the table tells, until its entry leaves `REACHABLE`: that answer is from before it moved, so only
//! one after that, the kernel's probe of it answered again, takes the route away.
//!
//! **A device that roams between the LAN untagged and its group's VLAN** (#253), between an access
//! point that bridges its Wi-Fi onto the LAN untagged and one that puts it on its group's VLAN, asks
//! the box for nothing: it keeps its address and talks on, and the neighbour table would hear it on
//! the VLAN only once it asked for the box's hardware address again, up to a minute later. So the
//! bridge's learning counts too ([`HostRoutes::learned`]):
//!
//! - the moment the bridge learns a hardware address on a group VLAN, each address of that device
//!   in the VLAN's subnet (by the neighbour entries that came from it, on the bridge or a VLAN's
//!   device) is routed through the VLAN's device;
//! - the moment it learns one on the LAN untagged, the kernel probes the entry of each of that
//!   device's addresses routed through a VLAN's device there, at once: one that left the VLAN fails
//!   the probe within seconds, and its route goes (above). Learning takes no route away by itself:
//!   one device may talk both ways, as a switch whose management is on the Infrastructure network's
//!   VLAN does, and that one answers the probe;
//! - either way, once something moved, the bridge forgets where it learned the device on the other
//!   side (the LAN untagged, or each group VLAN its addresses are routed through), so that it learns
//!   it there afresh, and says so, when the device comes back, however soon. A device that talks
//!   both ways ends this after one round: its route is where it is already.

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Add the route, and the bridge's proxy entry for its address.
    Add(Route),
    /// Delete the route, and the bridge's proxy entry for its address.
    Remove(Route),
    /// Have the bridge forget where it learned `hardware_address` on `vlan`, on whichever port.
    Forget { hardware_address: String, vlan: u16 },
    /// Have the kernel probe the entry for the route's address on its VLAN's device, at
    /// `hardware_address`, now.
    Probe { route: Route, hardware_address: String },
}

/// The VLAN the LAN is on, untagged on every served port.
pub const UNTAGGED: u16 = 1;

/// Where the bridge learned a hardware address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Learned {
    /// On a group VLAN, whose device is this.
    Vlan(VlanDevice),
    /// On the LAN untagged.
    Untagged,
}

/// The host routes the box has, as this run made them.
#[derive(Debug, Default)]
pub struct HostRoutes {
    /// Each device's address, with the VLAN's device it is routed through.
    routes: BTreeMap<Ipv4Addr, VlanDevice>,
    /// Each address on the LAN side, with the hardware address of the device whose entry last
    /// carried it, on the bridge or a VLAN's device.
    owners: BTreeMap<Ipv4Addr, String>,
    /// The routed addresses whose bridge entry hasn't left `REACHABLE` since their route was added:
    /// its answer is from before the device moved.
    answered_before: BTreeSet<Ipv4Addr>,
}

impl HostRoutes {
    /// The kernel reported `entry`, new or changed, on `link`.
    pub fn seen(&mut self, entry: &Entry, link: Link) -> Vec<Change> {
        let IpAddr::V4(ip) = entry.ip else { return vec![] };
        let from_the_device =
            entry.hardware_address.is_some() && matches!(entry.state, State::Confirmed | State::Unproven);
        let routed = self.routes.get(&ip).map(|vlan| vlan.index);
        if let (Some(owner), true, Link::Vlan(_) | Link::Bridge) = (&entry.hardware_address, from_the_device, link) {
            self.owners.insert(ip, owner.clone());
        }
        match link {
            Link::Vlan(vlan) if vlan.holds(ip) && from_the_device && routed != Some(vlan.index) => self.route(ip, vlan),
            Link::Vlan(vlan) if entry.state == State::Failed && routed == Some(vlan.index) => {
                self.remove(ip).into_iter().collect()
            }
            // Only an answer: the bridge's entry from before it moved onto the VLAN still carries its
            // hardware address while the kernel probes it (`STALE`, `DELAY`, `PROBE`), until it fails,
            // and still says `REACHABLE` until then if it answered just before.
            Link::Bridge if entry.state != State::Confirmed => {
                self.answered_before.remove(&ip);
                vec![]
            }
            Link::Bridge if entry.hardware_address.is_some() && !self.answered_before.contains(&ip) => {
                self.remove(ip).into_iter().collect()
            }
            _ => vec![],
        }
    }

    /// The bridge learned `hardware_address` where `learned` says: what to change so its device's
    /// addresses follow it ([`HostRoutes`] above).
    pub fn learned(&mut self, hardware_address: &str, learned: Learned) -> Vec<Change> {
        let addresses: Vec<Ipv4Addr> =
            self.owners.iter().filter(|(_, owner)| owner.as_str() == hardware_address).map(|(ip, _)| *ip).collect();
        match learned {
            Learned::Vlan(vlan) => {
                let moved: Vec<Ipv4Addr> = addresses
                    .into_iter()
                    .filter(|ip| vlan.holds(*ip) && self.routes.get(ip).map(|v| v.index) != Some(vlan.index))
                    .collect();
                let forget = (!moved.is_empty())
                    .then(|| Change::Forget { hardware_address: hardware_address.into(), vlan: UNTAGGED });
                moved.into_iter().flat_map(|ip| self.route(ip, vlan)).chain(forget).collect()
            }
            Learned::Untagged => {
                let routed: Vec<(Ipv4Addr, VlanDevice)> =
                    addresses.iter().filter_map(|ip| Some((*ip, *self.routes.get(ip)?))).collect();
                let vlans: BTreeSet<u16> = routed.iter().map(|(_, vlan)| vlan.id).collect();
                let forget =
                    vlans.into_iter().map(|vlan| Change::Forget { hardware_address: hardware_address.into(), vlan });
                let probe = routed.into_iter().map(|(ip, vlan)| Change::Probe {
                    route: Route { ip, interface: vlan.index },
                    hardware_address: hardware_address.into(),
                });
                forget.chain(probe).collect()
            }
        }
    }

    /// Routes `ip` through `vlan`'s device, in place of wherever it was routed.
    fn route(&mut self, ip: Ipv4Addr, vlan: VlanDevice) -> Vec<Change> {
        let mut changes: Vec<Change> = self.remove(ip).into_iter().collect();
        self.routes.insert(ip, vlan);
        self.answered_before.insert(ip);
        changes.push(Change::Add(Route { ip, interface: vlan.index }));
        changes
    }

    /// The kernel deleted the entry for `key`.
    pub fn deleted(&mut self, (interface, ip): Key) -> Vec<Change> {
        match ip {
            IpAddr::V4(ip) if self.routes.get(&ip).map(|vlan| vlan.index) == Some(interface) => {
                self.remove(ip).into_iter().collect()
            }
            _ => vec![],
        }
    }

    /// The whole table now, each entry on its link, and the host routes the box has (`routed`, as
    /// listed, perhaps from before the HAL restarted): what to change so the routes follow it.
    pub fn listed(&mut self, entries: &[(Entry, Link)], routed: &[Route]) -> Vec<Change> {
        self.routes.clear();
        self.owners.clear();
        self.answered_before.clear();
        for (entry, link) in entries {
            // Remembers each route the entries call for; the box's are compared below.
            let _ = self.seen(entry, *link);
        }
        let wanted: BTreeSet<Route> =
            self.routes.iter().map(|(ip, vlan)| Route { ip: *ip, interface: vlan.index }).collect();
        let had: BTreeSet<Route> = routed.iter().copied().collect();
        let removed = had.difference(&wanted).map(|r| Change::Remove(*r));
        let added = wanted.difference(&had).map(|r| Change::Add(*r));
        removed.chain(added).collect()
    }

    fn remove(&mut self, ip: Ipv4Addr) -> Option<Change> {
        self.answered_before.remove(&ip);
        self.routes.remove(&ip).map(|vlan| Change::Remove(Route { ip, interface: vlan.index }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: VlanDevice = VlanDevice { index: 20, id: 10, address: Ipv4Addr::new(192, 168, 42, 1), prefix: 24 };
    const PHONE: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 55);
    /// The phone's hardware address, as [`entry`] gives it.
    const PHONES: &str = "02:00:00:00:00:01";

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
    fn a_device_the_bridge_learns_on_its_groups_vlan_is_routed_there_at_once_without_asking_anything() {
        let mut routes = HostRoutes::default();
        assert_eq!(routes.seen(&entry(7, PHONE, State::Confirmed, true), Link::Bridge), [], "untagged");

        // It roamed onto Home's VLAN, keeping its address: the bridge learns it there, and forgets it
        // untagged, so it learns it there afresh when it comes back.
        let forget_untagged = Change::Forget { hardware_address: PHONES.into(), vlan: UNTAGGED };
        assert_eq!(routes.learned(PHONES, Learned::Vlan(HOME)), [Change::Add(route(PHONE)), forget_untagged.clone()]);
        assert_eq!(routes.learned(PHONES, Learned::Vlan(HOME)), [], "once");
        assert_eq!(routes.seen(&entry(HOME.index, PHONE, State::Confirmed, true), Link::Vlan(HOME)), []);
        let answered_before = entry(7, PHONE, State::Confirmed, true);
        assert_eq!(routes.seen(&answered_before, Link::Bridge), [], "its bridge entry, from before it moved");

        // Back untagged: its entry on Home's VLAN is probed, and fails; the bridge forgets it there.
        let forget = Change::Forget { hardware_address: PHONES.into(), vlan: HOME.id };
        let probe = Change::Probe { route: route(PHONE), hardware_address: PHONES.into() };
        assert_eq!(routes.learned(PHONES, Learned::Untagged), [forget, probe]);
        let failed = entry(HOME.index, PHONE, State::Failed, false);
        assert_eq!(routes.seen(&failed, Link::Vlan(HOME)), [Change::Remove(route(PHONE))]);
        assert_eq!(routes.learned(PHONES, Learned::Untagged), [], "routed through no VLAN");
        assert_eq!(
            routes.learned(PHONES, Learned::Vlan(HOME)),
            [Change::Add(route(PHONE)), forget_untagged],
            "and back again"
        );
    }

    #[test]
    fn a_device_that_talks_both_ways_settles_after_one_round() {
        let mut routes = HostRoutes::default();
        routes.seen(&entry(HOME.index, PHONE, State::Confirmed, true), Link::Vlan(HOME));

        // Its untagged frames: its entry on the VLAN is probed, which it answers, and the bridge
        // forgets it on the VLAN, where it learns it again at once, routed there already.
        assert_eq!(routes.learned(PHONES, Learned::Untagged).len(), 2);
        assert_eq!(routes.seen(&entry(HOME.index, PHONE, State::Confirmed, true), Link::Vlan(HOME)), []);
        assert_eq!(routes.learned(PHONES, Learned::Vlan(HOME)), [], "nothing more to forget");
    }

    #[test]
    fn learning_routes_only_that_devices_addresses_in_the_vlans_subnet_and_from_the_device() {
        let mut routes = HostRoutes::default();
        let visitors = Ipv4Addr::new(192, 168, 43, 5);
        routes.seen(&entry(7, visitors, State::Confirmed, true), Link::Bridge);
        routes.seen(&entry(7, PHONE, State::Unproven, false), Link::Bridge);

        assert_eq!(routes.learned(PHONES, Learned::Vlan(HOME)), [], "only asked for, or in another subnet");
        assert_eq!(routes.learned("02:00:00:00:00:02", Learned::Vlan(HOME)), [], "another device");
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
