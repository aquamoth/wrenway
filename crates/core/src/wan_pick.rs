//! The WAN pick: which port is the WAN, or mobile internet, from the leases the ports have now. Pure: time is an
//! input (when each port got its lease, and when it first reached the internet, both by the HAL's
//! clock), so every rule is a plain unit test. The rules are The WAN in `docs/design/first-boot.md`.

use crate::{
    observations::Ports,
    state::{Internet, State},
};

/// Where the internet comes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wan {
    Port(u32),
    /// A phone on USB alone, or nothing at all (#507): every port belongs to the home.
    Mobile,
}

/// The WAN, or `None` when no port has a lease and no phone shares its internet.
///
/// - The port whose lease reached the internet first is the WAN, without waiting for the other
///   ports. It stays the WAN while its lease lasts, even while the internet is down again: a modem
///   whose line drops for a moment doesn't move the WAN to another port.
/// - With no port that has reached the internet, a phone that shares its own is the WAN.
/// - With neither, the port that got its lease first is
///   the WAN: the appliance may sit behind another router that isn't online yet, and nobody is
///   asked about it.
/// - Two ports at the same moment: the lower port number, so the answer never depends on order.
pub fn pick(ports: &Ports) -> Option<Wan> {
    let leases = &ports.leases;
    // Each candidate is a pair (time, port). Rust compares pairs by their first part, then by
    // their second, so the smallest pair is the earliest time, and the lower port on a tie.
    // `?` inside the closure skips a lease that hasn't reached the internet.
    let first_online = leases.iter().filter_map(|(port, lease)| Some((lease.reached_internet?, *port))).min();
    let first_leased = || leases.iter().map(|(port, lease)| (lease.obtained, *port)).min();
    match first_online {
        None if !ports.phone_leases.is_empty() => Some(Wan::Mobile),
        first => first.or_else(first_leased).map(|(_, port)| Wan::Port(port)),
    }
}

/// The port that would be the WAN if it weren't for a phone that shares its internet: it has a lease and no
/// internet yet. Setup keeps it out of the LAN while the pick is mobile internet, so that it is still
/// checked, and becomes the WAN once its internet comes.
pub fn waiting(ports: &Ports) -> Option<u32> {
    let first = ports.leases.iter().map(|(port, lease)| (lease.obtained, *port)).min();
    first.map(|(_, port)| port).filter(|_| pick(ports) == Some(Wan::Mobile))
}

/// `state` with the internet port `current` has when it names none of the box's `ports` (`None`
/// while no HAL is connected): a rollback or a restore to a state with no WAN, or with one another
/// box had, never leaves an activated appliance without the port it knows (#488).
pub fn kept_from(mut state: State, current: &State, ports: Option<&Ports>) -> State {
    let names_one = |wan: u32| ports.is_none_or(|ports| ports.all.contains(&wan));
    let known = match state.internet() {
        Some(Internet::Port(port)) => names_one(port),
        other => other.is_some(),
    };
    if !known {
        state.set_internet(current.internet().or(state.internet()));
    }
    state
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;

    fn at(minute: u32) -> Time {
        Time(format!("2030-01-01T10:{minute:02}:00Z").parse().unwrap())
    }

    /// A lease obtained at minute `obtained`, which first reached the internet at minute `reached`,
    /// if it has, with the internet up now or not.
    fn lease(obtained: u32, reached: Option<u32>, internet: bool) -> UpstreamLease {
        UpstreamLease {
            address: "198.51.100.102".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: at(obtained),
            internet,
            reached_internet: reached.map(at),
            server_hardware_address: None,
        }
    }

    fn ports(leases: impl IntoIterator<Item = (u32, UpstreamLease)>) -> Ports {
        Ports { leases: leases.into_iter().collect(), ..Ports::default() }
    }

    #[test]
    fn with_no_lease_on_any_port_there_is_no_wan() {
        assert_eq!(pick(&ports([])), None);
    }

    #[test]
    fn a_port_with_a_lease_but_no_internet_is_the_wan() {
        assert_eq!(pick(&ports([(2, lease(0, None, false))])), Some(Wan::Port(2)));
    }

    #[test]
    fn with_leases_but_no_internet_the_first_port_that_got_a_lease_is_the_wan() {
        let leases = ports([(1, lease(5, None, false)), (2, lease(3, None, false)), (3, lease(4, None, false))]);

        assert_eq!(pick(&leases), Some(Wan::Port(2)));
    }

    #[test]
    fn the_first_lease_that_reaches_the_internet_makes_its_port_the_wan_at_once() {
        // Port 1 got its lease first, but port 2 reached the internet: the other ports are not
        // waited for.
        assert_eq!(pick(&ports([(1, lease(0, None, false)), (2, lease(5, Some(6), true))])), Some(Wan::Port(2)));
    }

    #[test]
    fn a_slower_port_reaching_the_internet_later_does_not_take_the_wan() {
        assert_eq!(pick(&ports([(1, lease(0, Some(9), true)), (2, lease(5, Some(6), true))])), Some(Wan::Port(2)));
    }

    #[test]
    fn a_lease_that_reached_the_internet_keeps_the_wan_while_its_internet_is_down() {
        // Port 1 is an old router with no internet; port 2 is the modem, whose line dropped.
        assert_eq!(pick(&ports([(1, lease(0, None, false)), (2, lease(5, Some(6), false))])), Some(Wan::Port(2)));
    }

    #[test]
    fn two_ports_at_the_same_moment_go_to_the_lower_port_number() {
        assert_eq!(pick(&ports([(3, lease(0, None, false)), (2, lease(0, None, false))])), Some(Wan::Port(2)));
        assert_eq!(pick(&ports([(3, lease(0, Some(1), true)), (2, lease(0, Some(1), true))])), Some(Wan::Port(2)));
    }

    #[test]
    fn a_phone_is_the_wan_while_no_port_has_ever_reached_the_internet() {
        let with_a_phone = |leases: &[(u32, UpstreamLease)]| Ports {
            phone_leases: [(101, lease(0, None, false))].into(),
            ..ports(leases.iter().cloned())
        };
        assert_eq!(pick(&with_a_phone(&[])), Some(Wan::Mobile));
        let no_internet = with_a_phone(&[(1, lease(4, None, false)), (2, lease(3, None, false))]);
        assert_eq!((pick(&no_internet), waiting(&no_internet)), (Some(Wan::Mobile), Some(2)));
        assert_eq!(waiting(&ports([(1, lease(0, None, false))])), None, "it is the WAN");
        assert_eq!(pick(&with_a_phone(&[(1, lease(0, Some(1), true))])), Some(Wan::Port(1)));
    }

    #[test]
    fn a_rollback_or_a_restore_keeps_mobile_internet_and_none_at_all_as_it_keeps_a_port() {
        let mobile = State { activated: true, wan_mobile: true, ..State::default() };
        let port = State { activated: true, wan_port: Some(2), ..State::default() };
        let none = State { activated: true, ..State::default() };
        let ports = Ports { all: vec![1, 2], ..Ports::default() };
        let offline = State { activated: true, wan_offline: true, ..State::default() };
        assert_eq!(kept_from(none.clone(), &offline, Some(&ports)), offline);
        assert_eq!(kept_from(offline.clone(), &port, Some(&ports)), offline);
        assert_eq!(kept_from(none, &mobile, Some(&ports)), mobile);
        assert_eq!(kept_from(mobile.clone(), &port, Some(&ports)), mobile);
        assert_eq!(kept_from(port.clone(), &mobile, Some(&ports)), port);
    }
}
