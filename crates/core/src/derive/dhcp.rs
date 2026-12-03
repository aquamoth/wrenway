use wrenway_hal::Dhcp;

use super::{other_routers, wan_port};
use crate::{observations::Ports, state::State};

/// The DHCP area: the appliance's DHCP server serves every port of the box except the WAN, where the
/// appliance asks for an address itself, and any port where another router hands out addresses
/// already, so that the household's devices never get two answers.
///
/// Until Activate it serves a port only once the HAL has listened there long enough to have heard
/// another router ([`Ports::listened`]): a box plugged into someone's network at its first boot
/// never answers a device there, not even for the seconds it takes to find the WAN. Nothing is
/// routed before Activate anyway, so holding a port back costs a few seconds of setup. From Activate
/// on, the ports' roles are settled, and a link that comes up is served at once: holding it back
/// would cut the household's devices off for those seconds at every replug and every restart.
pub fn dhcp(state: &State, ports: &Ports) -> Dhcp {
    let wan = wan_port(state, Some(&ports.leases));
    let others = other_routers(state, Some(&ports.leases));
    let heard = |port: &u32| state.activated || ports.listened.contains(port);
    let served = ports.all.iter().copied().filter(|p| Some(*p) != wan && !others.contains(p) && heard(p));
    Dhcp { ports: served.collect() }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;

    /// A box with four ports, every one listened on, and a lease on each of `leased`, with no
    /// internet.
    fn ports(leased: &[u32]) -> Ports {
        let lease = |port: u32| UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: Time(format!("2030-01-01T10:0{port}:00Z").parse().unwrap()),
            internet: false,
            reached_internet: None,
        };
        Ports {
            all: vec![1, 2, 3, 4],
            leases: leased.iter().map(|p| (*p, lease(*p))).collect(),
            listened: [1, 2, 3, 4].into(),
            hearing: None,
            speeds: Default::default(),
        }
    }

    /// The same box, with only the ports in `listened` listened on.
    fn listened_on(listened: &[u32], leased: &[u32]) -> Ports {
        Ports { listened: listened.iter().copied().collect(), ..ports(leased) }
    }

    fn by_hand(port: u32) -> State {
        State { wan_port: Some(port), ..State::default() }
    }

    fn activated() -> State {
        State { activated: true, ..State::default() }
    }

    #[test]
    fn with_nothing_upstream_every_port_is_served() {
        assert_eq!(dhcp(&State::default(), &ports(&[])).ports, vec![1, 2, 3, 4]);
    }

    #[test]
    fn neither_the_wan_nor_a_port_where_another_router_hands_out_addresses_is_served() {
        // Port 2 got its lease first, so it is the WAN; port 3 is another router.
        assert_eq!(dhcp(&State::default(), &ports(&[2, 3])).ports, vec![1, 4]);
    }

    #[test]
    fn a_wan_set_by_hand_is_not_served_even_with_no_lease() {
        assert_eq!(dhcp(&by_hand(4), &ports(&[2])).ports, vec![1, 3]);
    }

    #[test]
    fn with_no_ports_known_nothing_is_served() {
        assert_eq!(dhcp(&State::default(), &Ports::default()).ports, Vec::<u32>::new());
    }

    #[test]
    fn before_activate_a_port_the_hal_has_not_listened_on_yet_is_not_served() {
        // At first boot: nothing listened yet, then ports 1 and 2, the household's router heard on 1.
        assert_eq!(dhcp(&State::default(), &listened_on(&[], &[])).ports, Vec::<u32>::new());
        assert_eq!(dhcp(&State::default(), &listened_on(&[], &[1])).ports, Vec::<u32>::new());
        assert_eq!(dhcp(&State::default(), &listened_on(&[1, 2], &[1])).ports, vec![2]);
        assert_eq!(dhcp(&by_hand(4), &listened_on(&[2], &[])).ports, vec![2]);
    }

    #[test]
    fn from_activate_on_a_port_is_served_whether_listened_on_or_not() {
        let fixed = State { wan_port: Some(1), ..activated() };

        assert_eq!(dhcp(&fixed, &listened_on(&[], &[])).ports, vec![2, 3, 4]);
        assert_eq!(dhcp(&fixed, &listened_on(&[2], &[3])).ports, vec![2, 4], "another router on port 3");
    }
}
