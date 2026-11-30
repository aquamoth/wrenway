use wrenway_hal::Networks;

use super::wan_port;
use crate::{observations::PortLeases, state::State};

/// The networks area: so far only the WAN port, the one set by hand or else the one the WAN pick
/// chose.
pub fn networks(state: &State, leases: &PortLeases) -> Networks {
    Networks { wan: wan_port(state, Some(leases)) }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;

    fn modem_on(port: u32) -> PortLeases {
        let now = Time("2030-01-01T10:00:00Z".parse().unwrap());
        let lease = UpstreamLease {
            address: "198.51.100.102".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: now,
            internet: true,
            reached_internet: Some(now),
        };
        PortLeases::from([(port, lease)])
    }

    #[test]
    fn the_wan_is_the_port_the_wan_pick_chose_until_one_is_set_by_hand() {
        assert_eq!(networks(&State::default(), &modem_on(2)).wan, Some(2));
        assert_eq!(networks(&State::default(), &PortLeases::new()).wan, None);
    }

    #[test]
    fn a_wan_set_by_hand_wins_over_the_pick_even_with_no_lease() {
        let state = State { wan_port: Some(4), ..State::default() };

        assert_eq!(networks(&state, &modem_on(2)).wan, Some(4));
    }

    #[test]
    fn after_activate_the_wan_stays_where_it_was_fixed_and_a_lease_elsewhere_does_not_move_it() {
        let fixed = State { activated: true, wan_port: Some(1), ..State::default() };
        let none = State { activated: true, wan_port: None, ..State::default() };

        assert_eq!(networks(&fixed, &modem_on(2)).wan, Some(1));
        assert_eq!(networks(&none, &modem_on(2)).wan, None, "no WAN at Activate: none appears by itself");
    }
}
