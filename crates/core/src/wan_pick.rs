//! The WAN pick: which port is the WAN, from the leases the ports have now. Pure: time is an
//! input (when each port got its lease, and since when it reaches the internet), so every rule is
//! a plain unit test. The rules are The WAN in `docs/design/first-boot.md`.

use crate::observations::SeenUpstream;

/// The WAN port, or `None` when no port has a lease.
///
/// - The port that reached the internet first is the WAN, without waiting for the other ports.
/// - With leases but no internet, the port that got its lease first is the WAN: the appliance may
///   sit behind another router that isn't online yet, and nobody is asked about it.
/// - Two ports at the same moment: the lower port number, so the answer never depends on order.
pub fn pick(upstreams: &[SeenUpstream]) -> Option<u32> {
    let first_online = upstreams.iter().filter_map(|u| Some((u.internet_since?, u.port))).min();
    let first_leased = || upstreams.iter().map(|u| (u.leased_at, u.port)).min();
    first_online.or_else(first_leased).map(|(_, port)| port)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: u32) -> jiff::Timestamp {
        format!("2030-01-01T10:{minute:02}:00Z").parse().unwrap()
    }

    /// Port `port` got its lease at minute `leased`, and reaches the internet since minute
    /// `online`, if it does.
    fn upstream(port: u32, leased: u32, online: Option<u32>) -> SeenUpstream {
        SeenUpstream {
            port,
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            leased_at: at(leased),
            internet_since: online.map(at),
        }
    }

    #[test]
    fn with_no_lease_on_any_port_there_is_no_wan() {
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn a_port_with_a_lease_but_no_internet_is_the_wan() {
        assert_eq!(pick(&[upstream(2, 0, None)]), Some(2));
    }

    #[test]
    fn with_leases_but_no_internet_the_first_port_that_got_a_lease_is_the_wan() {
        assert_eq!(pick(&[upstream(1, 5, None), upstream(2, 3, None), upstream(3, 4, None)]), Some(2));
    }

    #[test]
    fn the_first_lease_that_reaches_the_internet_makes_its_port_the_wan_at_once() {
        // Port 1 got its lease first, but port 2 reached the internet: the other ports are not
        // waited for.
        assert_eq!(pick(&[upstream(1, 0, None), upstream(2, 5, Some(6))]), Some(2));
    }

    #[test]
    fn a_slower_port_reaching_the_internet_later_does_not_take_the_wan() {
        assert_eq!(pick(&[upstream(1, 0, Some(9)), upstream(2, 5, Some(6))]), Some(2));
    }

    #[test]
    fn two_ports_at_the_same_moment_go_to_the_lower_port_number() {
        assert_eq!(pick(&[upstream(3, 0, None), upstream(2, 0, None)]), Some(2));
        assert_eq!(pick(&[upstream(3, 0, Some(1)), upstream(2, 0, Some(1))]), Some(2));
    }
}
