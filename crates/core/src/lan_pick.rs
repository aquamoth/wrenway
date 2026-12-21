//! The LAN subnet pick: which subnet the LAN is on. Pure: the randomness is an input (`draw`),
//! as are the upstream leases and whether the appliance is activated, so every rule is a plain
//! unit test. It sits beside the WAN pick ([`crate::wan_pick`]).
//!
//! The subnet is a random `192.168.x.0/24`, so that it seldom clashes with whatever network the
//! appliance is plugged into. It skips the `/24`s that common home routers, modems, mesh systems,
//! phone hotspots and virtual machine hosts ship with ([`SKIPPED`]), since the network upstream,
//! or a laptop on the LAN, is most likely on one of those. All of `10.0.0.0/8` is avoided, which
//! many work VPNs use.

use std::net::Ipv4Addr;

use crate::{observations::PortLeases, state::LanSubnet};

/// The `192.168.x.0/24` networks the pick never takes, by `x`: those that common home routers,
/// modems, mesh systems, phone hotspots and virtual machine hosts use by default.
pub const SKIPPED: [u8; 29] = [
    0, 1, 2, 3, // most home routers, and some modems
    8, 10, 11, 12, // mobile broadband routers, and other routers' defaults
    15, 20, 31, // other routers' defaults
    42, 43, 44, 49, // phone hotspots and tethering, and Wi-Fi Direct
    50, 68, 86, 88, // mesh systems and other routers' defaults
    56, 122, 137, // virtual machine hosts, and a computer that shares its connection
    100, 123, 178, 188, 199, // modems' own pages, and other routers' defaults
    254, 255, // the ends of the range, which some devices use
];

/// The LAN subnet, from the one picked before (`current`, `None` at first start), the leases every
/// port got from upstream, whether the appliance is activated, the access groups' subnets (`taken`),
/// and `draw`, which draws a random number below the one it is given ([`crate::random::below`]).
///
/// - At first start: a random `192.168.x.0/24`, never one of [`SKIPPED`], none an upstream lease is
///   in, and none of `taken`.
/// - Before Activate, a subnet an upstream lease is in is picked again, the same way: the appliance
///   may sit behind another router whose network it is.
/// - From Activate on the subnet stays, whatever lands in it. (A clash then waits for the owner's
///   configuration UI.)
pub fn pick(
    current: Option<LanSubnet>,
    leases: &PortLeases,
    activated: bool,
    taken: &[LanSubnet],
    draw: impl FnOnce(usize) -> usize,
) -> LanSubnet {
    match current {
        Some(lan) if activated || !clashes(&lan, leases) => return lan,
        _ => {}
    }
    let free = free(leases, taken);
    // There are 227 to pick from, and a box has a handful of ports, so one is always free. Should
    // none be, the subnet stays, or is the first there is.
    let fallback = || current.unwrap_or(LanSubnet::slash_24(192, 168, 4));
    match free.len() {
        0 => fallback(),
        n => free[draw(n)],
    }
}

/// Whether an upstream lease (its address or its gateway) is in `subnet`: the network upstream is
/// the same one.
pub fn clashes(subnet: &LanSubnet, leases: &PortLeases) -> bool {
    leases.values().any(|lease| {
        let addresses = std::iter::once(&lease.address).chain(&lease.gateway);
        addresses.filter_map(|a| a.parse::<Ipv4Addr>().ok()).any(|a| subnet.contains(a))
    })
}

/// Every `192.168.x.0/24` a pick may take: none of [`SKIPPED`], none an upstream lease is in, and
/// none that overlaps any of `taken`.
pub fn free(leases: &PortLeases, taken: &[LanSubnet]) -> Vec<LanSubnet> {
    (0..=u8::MAX)
        .filter(|x| !SKIPPED.contains(x))
        .map(|x| LanSubnet::slash_24(192, 168, x))
        .filter(|subnet| !clashes(subnet, leases) && !taken.iter().any(|t| t.overlaps(subnet)))
        .collect()
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;

    /// A draw that is always `random`, wrapped below the number it is given.
    fn drawn(random: usize) -> impl FnOnce(usize) -> usize {
        move |n| random % n
    }

    /// Port `port` got a lease at `address`, with a gateway in the same `/24`.
    fn lease_at(port: u32, address: &str) -> PortLeases {
        let gateway = address.rsplit_once('.').map(|(net, _)| format!("{net}.1"));
        let lease = UpstreamLease {
            address: address.into(),
            gateway,
            obtained: Time("2030-01-01T10:00:00Z".parse().unwrap()),
            internet: true,
            reached_internet: None,
            server_hardware_address: None,
        };
        PortLeases::from([(port, lease)])
    }

    fn third_octet(lan: LanSubnet) -> u8 {
        lan.network.octets()[2]
    }

    #[test]
    fn at_first_start_it_is_a_192_168_x_0_24() {
        let lan = pick(None, &PortLeases::new(), false, &[], drawn(7));

        assert_eq!((lan.network.octets()[..2].to_vec(), lan.network.octets()[3], lan.prefix), (vec![192, 168], 0, 24));
    }

    #[test]
    fn the_pick_never_returns_a_skipped_range_or_anything_in_10_0_0_0_8() {
        let ten: LanSubnet = LanSubnet { network: Ipv4Addr::new(10, 0, 0, 0), prefix: 8 };
        let mut picked = std::collections::BTreeSet::new();
        for random in 0..2000 {
            let lan = pick(None, &PortLeases::new(), false, &[], drawn(random));
            assert!(!SKIPPED.contains(&third_octet(lan)), "{lan} is skipped");
            assert!(!ten.contains(lan.network) && !ten.contains(lan.address()), "{lan} is in 10.0.0.0/8");
            picked.insert(third_octet(lan));
        }
        assert_eq!(picked.len(), 256 - SKIPPED.len(), "every other /24 can be picked");
    }

    #[test]
    fn the_random_number_decides_which() {
        assert_ne!(
            pick(None, &PortLeases::new(), false, &[], drawn(1)),
            pick(None, &PortLeases::new(), false, &[], drawn(2))
        );
        assert_eq!(
            pick(None, &PortLeases::new(), false, &[], drawn(5)),
            pick(None, &PortLeases::new(), false, &[], drawn(5))
        );
    }

    #[test]
    fn at_first_start_no_subnet_an_upstream_lease_is_in_is_picked() {
        let fresh = pick(None, &PortLeases::new(), false, &[], drawn(0));
        let upstream = lease_at(2, &format!("192.168.{}.50", third_octet(fresh)));

        let lan = pick(None, &upstream, false, &[], drawn(0));

        assert_ne!(lan, fresh);
    }

    #[test]
    fn a_subnet_that_clashes_with_nothing_stays() {
        let current = LanSubnet::slash_24(192, 168, 37);

        assert_eq!(pick(Some(current), &PortLeases::new(), false, &[], drawn(99)), current);
        assert_eq!(pick(Some(current), &lease_at(1, "198.51.100.102"), false, &[], drawn(99)), current);
    }

    #[test]
    fn before_activate_an_upstream_lease_in_the_subnet_makes_it_pick_again() {
        let current = LanSubnet::slash_24(192, 168, 37);

        for random in 0..300 {
            let lan = pick(Some(current), &lease_at(2, "192.168.37.20"), false, &[], drawn(random));
            assert_ne!(lan, current);
            assert!(!SKIPPED.contains(&third_octet(lan)));
        }
    }

    #[test]
    fn an_upstream_gateway_in_the_subnet_is_a_clash_too() {
        let current = LanSubnet::slash_24(192, 168, 37);
        let mut leases = lease_at(2, "198.51.100.102");
        leases.get_mut(&2).unwrap().gateway = Some("192.168.37.1".into());

        assert_ne!(pick(Some(current), &leases, false, &[], drawn(0)), current);
    }

    #[test]
    fn after_activate_the_subnet_stays_even_when_an_upstream_lease_lands_in_it() {
        let current = LanSubnet::slash_24(192, 168, 37);

        assert_eq!(pick(Some(current), &lease_at(2, "192.168.37.20"), true, &[], drawn(0)), current);
    }

    #[test]
    fn the_pick_never_takes_a_subnet_an_access_group_has() {
        let groups: Vec<LanSubnet> = (0..=u8::MAX)
            .filter(|x| !SKIPPED.contains(x) && *x != 37)
            .map(|x| LanSubnet::slash_24(192, 168, x))
            .collect();

        for random in 0..50 {
            let lan = pick(None, &PortLeases::new(), false, &groups, drawn(random));
            assert_eq!(lan, LanSubnet::slash_24(192, 168, 37), "the only one left");
        }
    }

    #[test]
    fn an_upstream_address_that_does_not_read_clashes_with_nothing() {
        let current = LanSubnet::slash_24(192, 168, 37);

        assert_eq!(pick(Some(current), &lease_at(2, "not an address"), false, &[], drawn(0)), current);
    }
}
