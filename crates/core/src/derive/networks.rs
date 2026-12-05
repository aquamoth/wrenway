use wrenway_hal::{GroupNetwork, Networks};

use super::wan_port;
use crate::{observations::PortLeases, state::State, wiring::Wiring};

/// The networks area: the WAN port, the one set by hand or else the one the WAN pick chose; the
/// LAN subnet the appliance picked, with its own address in it, the subnet's first; each access
/// group's group subnet, with the appliance on its first address too, and its group VLAN, before
/// Activate as well (no device is served from one until then, see [`super::dhcp`]); and, from
/// Activate on, the trunks: the box's ports with a switch or an access point the appliance knows
/// (reported) behind them ([`Wiring::trunks`]), which carry every group VLAN tagged. Before Activate
/// no port carries one, so a tagged device can't leave the setup group. The engine picks the
/// subnets before it hands the HAL anything; until then the LAN fields are empty and there are no
/// groups.
pub fn networks(state: &State, leases: &PortLeases, wiring: &Wiring) -> Networks {
    let (lan_address, lan_prefix) = state.lan.map(|lan| (lan.address().to_string(), lan.prefix)).unwrap_or_default();
    let groups = super::groups(state, None)
        .into_iter()
        .filter_map(|group| {
            let subnet = group.spec.subnet?;
            Some(GroupNetwork {
                id: group.id.0,
                address: subnet.address().to_string(),
                prefix: subnet.prefix,
                vlan: group.spec.vlan,
            })
        })
        .collect();
    let trunks = if state.activated { wiring.trunks.clone() } else { Vec::new() };
    Networks { wan: wan_port(state, Some(leases)), lan_address, lan_prefix, groups, trunks }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;
    use crate::state::{GroupId, GroupSpec, LanSubnet};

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
        assert_eq!(networks(&State::default(), &modem_on(2), &Wiring::default()).wan, Some(2));
        assert_eq!(networks(&State::default(), &PortLeases::new(), &Wiring::default()).wan, None);
    }

    #[test]
    fn a_wan_set_by_hand_wins_over_the_pick_even_with_no_lease() {
        let state = State { wan_port: Some(4), ..State::default() };

        assert_eq!(networks(&state, &modem_on(2), &Wiring::default()).wan, Some(4));
    }

    #[test]
    fn after_activate_the_wan_stays_where_it_was_fixed_and_a_lease_elsewhere_does_not_move_it() {
        let fixed = State { activated: true, wan_port: Some(1), ..State::default() };
        let none = State { activated: true, wan_port: None, ..State::default() };

        assert_eq!(networks(&fixed, &modem_on(2), &Wiring::default()).wan, Some(1));
        assert_eq!(
            networks(&none, &modem_on(2), &Wiring::default()).wan,
            None,
            "no WAN at Activate: none appears by itself"
        );
    }

    #[test]
    fn the_lan_is_the_picked_subnet_with_the_appliance_on_its_first_address() {
        let state = State { lan: Some(LanSubnet::slash_24(192, 168, 37)), ..State::default() };

        let area = networks(&state, &modem_on(2), &Wiring::default());

        assert_eq!((area.lan_address.as_str(), area.lan_prefix), ("192.168.37.1", 24));
    }

    #[test]
    fn each_group_with_a_subnet_is_there_with_the_appliance_on_its_first_address_and_its_vlan_before_activate_too() {
        let mut state = State { lan: Some(LanSubnet::slash_24(192, 168, 37)), ..State::default() };
        let home = GroupSpec {
            subnet: Some(LanSubnet::slash_24(192, 168, 42)),
            vlan: Some(10),
            ..GroupId::home().default_spec().unwrap()
        };
        state.groups.insert(GroupId::home(), home);

        let area = networks(&state, &modem_on(2), &Wiring::default());

        assert_eq!(
            area.groups,
            [GroupNetwork { id: "home".into(), address: "192.168.42.1".into(), prefix: 24, vlan: Some(10) }],
            "only the groups that have one"
        );
    }

    /// The box's port 3 leads to a reported switch, port 2 to an inferred one.
    fn a_reported_switch_on_port_3() -> Wiring {
        use crate::{state::InfrastructureId, wiring::WiredPort};
        let port = |port: u32, link: &str| WiredPort {
            port,
            wan: false,
            wifi: false,
            speed_mbps: None,
            both_can_mbps: None,
            link: Some(InfrastructureId(link.into())),
            device: None,
        };
        let inferred = crate::wiring::InferredSwitch {
            id: InfrastructureId("inferred-appliance-2".into()),
            on: crate::resources::ItemPort { item: crate::wiring::appliance(), port: Some(2) },
            heard: vec![],
        };
        Wiring {
            ports: vec![port(2, "inferred-appliance-2"), port(3, "hall-switch")],
            inferred: vec![inferred],
            trunks: vec![3],
            ..Wiring::default()
        }
    }

    #[test]
    fn from_activate_on_the_port_to_a_reported_switch_carries_the_group_vlans_and_none_before() {
        let before = State::default();
        let after = State { activated: true, ..State::default() };

        assert_eq!(networks(&before, &modem_on(2), &a_reported_switch_on_port_3()).trunks, Vec::<u32>::new());
        assert_eq!(networks(&after, &modem_on(2), &a_reported_switch_on_port_3()).trunks, [3]);
    }
}
