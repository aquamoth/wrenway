use crate::{
    observations::Ports,
    resources::{Wan, WanId, WanLease, WanSpec, WanStatus},
    state::State,
};

use super::wan_port;

/// The WANs as clients see them: one, on the port set by hand or else the one the WAN pick chose,
/// with that port's lease and whether the internet comes through it now, the box's ports, and
/// every other port where another router hands out addresses.
///
/// `ports` is `None` while no HAL is connected: then nobody can tell what the ports see, and the
/// WAN says it is being checked rather than that there is no cable.
pub fn wans(state: &State, ports: Option<&Ports>) -> Vec<Wan> {
    let leases = ports.map(|p| &p.leases);
    let port = wan_port(state, leases);
    let wan_lease = port.and_then(|p| leases?.get(&p));
    let other_routers = leases.map(|l| l.keys().copied().filter(|p| Some(*p) != port).collect());
    vec![Wan {
        id: WanId::first(),
        spec: WanSpec { port },
        status: WanStatus {
            checking: ports.is_none(),
            lease: wan_lease.map(|l| WanLease { address: l.address.clone(), gateway: l.gateway.clone() }),
            internet: wan_lease.is_some_and(|l| l.internet),
            ports: ports.map(|p| p.all.clone()).unwrap_or_default(),
            other_routers: other_routers.unwrap_or_default(),
        },
    }]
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
        };
        (port, lease)
    }

    /// A box with four ports, with these leases.
    fn four_ports(leases: impl IntoIterator<Item = (u32, UpstreamLease)>) -> Ports {
        Ports { all: vec![1, 2, 3, 4], leases: leases.into_iter().collect() }
    }

    fn status(checking: bool, ports: Vec<u32>) -> WanStatus {
        WanStatus { checking, lease: None, internet: false, ports, other_routers: vec![] }
    }

    #[test]
    fn while_no_hal_is_connected_the_one_wan_is_being_checked() {
        assert_eq!(
            wans(&State::default(), None),
            vec![Wan { id: WanId("1".into()), spec: WanSpec { port: None }, status: status(true, vec![]) }]
        );
    }

    #[test]
    fn with_no_lease_there_is_one_wan_on_no_port_with_no_lease_and_no_internet_on_a_box_of_four_ports() {
        assert_eq!(
            wans(&State::default(), Some(&four_ports([])))[0],
            Wan { id: WanId("1".into()), spec: WanSpec { port: None }, status: status(false, vec![1, 2, 3, 4]) }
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
}
