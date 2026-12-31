use crate::{
    observations::Ports,
    resources::{HeldAddress, MobileInternet, VlanServer, Wan, WanId, WanLease, WanSpec, WanStatus},
    state::{LanSubnet, State},
};

use super::{other_routers, servers_on_the_lan, servers_on_vlans, wan};
use crate::wan_pick::Wan as Pick;

/// The id of the internet cable beside the phones' ([`MobileInternet::id`]), in what each line carried.
pub const CABLE: &str = "cable";

/// The WANs as clients see them: one, on the port set by hand or else the one the WAN pick chose,
/// with that port's lease and whether the internet comes through it now, the box's ports, every
/// other port where another router hands out addresses, the appliance's addresses in such a
/// router's range (#318), and each DHCP server heard on a VLAN the appliance uses (#319).
///
/// `ports` is `None` while no HAL is connected: then nobody can tell what the ports see, and the
/// WAN says it is being checked rather than that there is no cable.
pub fn wans(state: &State, ports: Option<&Ports>) -> Vec<Wan> {
    let leases = ports.map(|p| &p.leases);
    let picked = wan(state, ports);
    let port = picked.and_then(|wan| match wan {
        Pick::Port(port) => Some(port),
        Pick::Mobile => None,
    });
    let mobile = state.internet().map(|internet| internet.mobile).or(picked.map(|_| true));
    let told = |l: &wrenway_hal::UpstreamLease| WanLease { address: l.address.clone(), gateway: l.gateway.clone() };
    let wan_lease = port.and_then(|p| leases?.get(&p));
    vec![Wan {
        id: WanId::first(),
        spec: WanSpec { port, mobile, end_mobile_after: state.end_mobile_after },
        status: WanStatus {
            checking: ports.is_none(),
            lease: wan_lease.map(told),
            internet: wan_lease.is_some_and(|l| l.internet),
            ports: ports.map(|p| p.all.clone()).unwrap_or_default(),
            other_routers: other_routers(state, ports),
            held_addresses: ports
                .map(|p| {
                    p.held
                        .iter()
                        .map(|h| HeldAddress { port: h.port, address: h.address.clone(), until: h.until.0 })
                        .collect()
                })
                .unwrap_or_default(),
            vlan_servers: servers_on_vlans(state, ports)
                .into_iter()
                .map(|s| VlanServer { port: s.port, vlan: s.vlan })
                .collect(),
            mobile: ports
                .map(|p| {
                    let phone = |phone: &wrenway_hal::MobileConnection| {
                        let lease = p.phone_leases.get(&phone.number);
                        MobileInternet {
                            id: phone.serial.clone(),
                            name: phone.name.clone(),
                            sharing: phone.sharing,
                            in_use: p.line.phone == Some(phone.number),
                            internet: lease.is_some_and(|l| l.internet),
                            lease: lease.map(told),
                        }
                    };
                    p.phones.iter().map(phone).collect()
                })
                .unwrap_or_default(),
        },
    }]
}

/// The old address the appliance holds that a request came to (#320): one of
/// `arrived_at`, the addresses the request was made to, held in another DHCP server's range
/// ([`Ports::held`], #318) once that server is silenced, so that nothing hands out addresses on its
/// port any more ([`other_routers`]). The appliance serves its own range again by then, but keeps
/// that address until its lease there ends, and a browser that came by it is on a device still in
/// the old range: reconnecting gets it a new address. `None` for any other request, and while the
/// server still hands out addresses, since reconnecting would only get one of its own again.
pub fn old_address<'a>(
    state: &State,
    ports: &'a Ports,
    arrived_at: &[std::net::IpAddr],
) -> Option<&'a wrenway_hal::HeldAddress> {
    let serving = other_routers(state, Some(ports));
    ports.held.iter().find(|held| {
        let at = held.address.parse::<std::net::IpAddr>().is_ok_and(|address| arrived_at.contains(&address));
        at && !serving.contains(&held.port)
    })
}

/// The subnets of old IPs (#321): the subnet of each address the appliance holds in another DHCP server's
/// range ([`Ports::held`], #318), while the appliance serves its own range on the LAN untagged:
/// before Activate once no other DHCP server hands out addresses there ([`servers_on_the_lan`]) nor
/// on a VLAN the appliance uses ([`servers_on_vlans`]), and from Activate on always. A device online
/// at an address in one of them still holds a lease from a server that has gone silent, and gets
/// one of the appliance's own once it asks again: unplugging it and plugging it in again does that.
/// Meanwhile it reaches the appliance only at the held address, until that lease ends. None while
/// another server still hands out addresses, since asking again could only get one of its own again,
/// or nothing at all.
pub fn old_ip_subnets(state: &State, ports: Option<&Ports>) -> Vec<LanSubnet> {
    let Some(ports) = ports else { return Vec::new() };
    let quiet = !servers_on_the_lan(state, Some(ports)).is_empty() || !servers_on_vlans(state, Some(ports)).is_empty();
    if quiet {
        return Vec::new();
    }
    let subnet = |held: &wrenway_hal::HeldAddress| {
        let address = held.address.parse::<std::net::Ipv4Addr>().ok()?;
        // Private space is no wider than a /8: a wider mask names no network the box could hold.
        (8..=32).contains(&held.prefix).then_some(LanSubnet { network: address, prefix: held.prefix })
    };
    ports.held.iter().filter_map(subnet).collect()
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;

    fn lease(port: u32, obtained: &str, reached: Option<&str>, internet: bool) -> (u32, UpstreamLease) {
        let lease = UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: Time(obtained.parse().unwrap()),
            internet,
            reached_internet: reached.map(|t| Time(t.parse().unwrap())),
            server_hardware_address: None,
        };
        (port, lease)
    }

    /// A box with four ports, with these leases.
    fn four_ports(leases: impl IntoIterator<Item = (u32, UpstreamLease)>) -> Ports {
        Ports { all: vec![1, 2, 3, 4], leases: leases.into_iter().collect(), ..Ports::default() }
    }

    fn status(checking: bool, ports: Vec<u32>) -> WanStatus {
        WanStatus {
            checking,
            lease: None,
            internet: false,
            ports,
            other_routers: vec![],
            held_addresses: vec![],
            vlan_servers: vec![],
            mobile: vec![],
        }
    }

    fn spec(port: Option<u32>) -> WanSpec {
        WanSpec { port, mobile: port.map(|_| true), end_mobile_after: Default::default() }
    }

    #[test]
    fn while_no_hal_is_connected_the_one_wan_is_being_checked() {
        assert_eq!(
            wans(&State::default(), None),
            vec![Wan { id: WanId("1".into()), spec: spec(None), status: status(true, vec![]) }]
        );
    }

    #[test]
    fn with_no_lease_there_is_one_wan_on_no_port_with_no_lease_and_no_internet_on_a_box_of_four_ports() {
        assert_eq!(
            wans(&State::default(), Some(&four_ports([])))[0],
            Wan { id: WanId("1".into()), spec: spec(None), status: status(false, vec![1, 2, 3, 4]) }
        );
    }

    #[test]
    fn the_wan_shows_the_lease_and_the_internet_now_of_the_picked_port_and_the_other_port_is_another_router() {
        let ports = four_ports([
            lease(1, "2030-01-01T10:00:00Z", None, false),
            lease(2, "2030-01-01T10:05:00Z", Some("2030-01-01T10:06:00Z"), false),
        ]);

        let wan = &wans(&State::default(), Some(&ports))[0];

        assert_eq!(wan.spec.port, Some(2));
        assert_eq!(
            wan.status,
            WanStatus {
                checking: false,
                lease: Some(WanLease { address: "198.51.100.102".into(), gateway: Some("198.51.100.1".into()) }),
                internet: false,
                ports: vec![1, 2, 3, 4],
                other_routers: vec![1],
                held_addresses: vec![],
                vlan_servers: vec![],
                mobile: vec![],
            }
        );
    }

    #[test]
    fn a_wan_set_by_hand_is_on_its_port_and_every_port_with_a_lease_is_another_router() {
        let state = State { wan_port: Some(4), ..State::default() };
        let ports = four_ports([lease(2, "2030-01-01T10:00:00Z", Some("2030-01-01T10:00:00Z"), true)]);

        let wan = &wans(&state, Some(&ports))[0];

        assert_eq!(wan.spec.port, Some(4));
        assert_eq!((&wan.status.lease, wan.status.internet), (&None, false));
        assert_eq!(wan.status.other_routers, vec![2]);
    }

    #[test]
    fn a_wan_set_by_hand_shows_its_own_lease_once_it_has_one() {
        let state = State { wan_port: Some(3), ..State::default() };
        let ports = four_ports([lease(3, "2030-01-01T10:00:00Z", None, false)]);

        assert_eq!(
            wans(&state, Some(&ports))[0].status.lease.as_ref().map(|l| l.address.as_str()),
            Some("198.51.100.103")
        );
    }

    #[test]
    fn while_checking_a_wan_set_by_hand_still_names_its_port() {
        let state = State { wan_port: Some(4), ..State::default() };

        let wan = &wans(&state, None)[0];

        assert_eq!((wan.spec.port, wan.status.checking), (Some(4), true));
    }

    /// A box whose WAN is port 1, holding `192.168.1.100` on port 3, in the range of an access point
    /// at its factory settings: still handing out addresses there, or silenced.
    fn holding_on_port_3(silenced: bool) -> Ports {
        let mut leases = vec![lease(1, "2030-01-01T10:00:00Z", Some("2030-01-01T10:00:00Z"), true)];
        if !silenced {
            leases.push(lease(3, "2030-01-01T10:01:00Z", None, false));
        }
        let until = wrenway_hal::Time("2030-01-01T11:01:00Z".parse().unwrap());
        let held = wrenway_hal::HeldAddress { port: 3, address: "192.168.1.100".into(), prefix: 24, until };
        Ports { held: vec![held], ..four_ports(leases) }
    }

    #[test]
    fn a_request_to_an_old_address_is_told_once_that_server_is_silenced() {
        let held = ["192.168.1.100".parse().unwrap()];
        let ports = holding_on_port_3(true);

        let old = old_address(&State::default(), &ports, &held);

        assert_eq!(old.map(|h| (h.port, h.until)), Some((3, ports.held[0].until)));
    }

    #[test]
    fn no_request_is_at_an_old_address_while_its_server_still_hands_out_addresses_or_at_another_address() {
        let held = ["192.168.1.100".parse().unwrap()];
        let elsewhere = ["192.168.37.1".parse().unwrap(), "127.0.0.1".parse().unwrap()];

        assert_eq!(
            old_address(&State::default(), &holding_on_port_3(false), &held),
            None,
            "reconnecting gets its address again"
        );
        assert_eq!(old_address(&State::default(), &holding_on_port_3(true), &elsewhere), None);
        assert_eq!(old_address(&State::default(), &holding_on_port_3(true), &[]), None);
    }

    #[test]
    fn an_old_ip_is_in_the_held_addresss_subnet_once_the_appliance_serves_its_own_range_again() {
        let in_it = |subnets: &[LanSubnet], address: &str| subnets.iter().any(|s| s.contains(address.parse().unwrap()));

        let old = old_ip_subnets(&State::default(), Some(&holding_on_port_3(true)));

        assert!(in_it(&old, "192.168.1.50"));
        assert!(!in_it(&old, "192.168.2.50"));
        assert!(!in_it(&old, "127.0.2.100"));
        let activated = State { activated: true, ..State::default() };
        assert!(
            in_it(&old_ip_subnets(&activated, Some(&holding_on_port_3(true))), "192.168.1.50"),
            "after Activate too, until the lease there ends"
        );
    }

    #[test]
    fn there_is_no_old_ip_while_another_server_hands_out_addresses_or_nothing_is_held() {
        assert_eq!(
            old_ip_subnets(&State::default(), Some(&holding_on_port_3(false))),
            vec![],
            "the box serves nobody untagged"
        );
        // Someone else's network behind port 4 runs the Infrastructure network's VLAN (#319).
        let infrastructure =
            crate::state::InfrastructureNetwork { subnet: LanSubnet::slash_24(192, 168, 99), vlan: 99 };
        let state = State { infrastructure_network: Some(infrastructure), ..State::default() };
        let server = wrenway_hal::VlanServer { port: 4, vlan: 99, hardware_address: "02:00:00:00:01:02".into() };
        let on_a_vlan = Ports { vlan_servers: vec![server], ..holding_on_port_3(true) };
        assert_eq!(old_ip_subnets(&state, Some(&on_a_vlan)), vec![], "the box serves nobody at all");
        assert_eq!(old_ip_subnets(&State::default(), Some(&Ports { held: vec![], ..holding_on_port_3(true) })), vec![]);
        assert_eq!(old_ip_subnets(&State::default(), None), vec![]);
    }
}
