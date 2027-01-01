use wrenway_hal::{GroupNetwork, Networks};

use super::line;
use crate::{
    mobile,
    observations::Ports,
    state::{GroupId, LanSubnet, State},
    wiring::Wiring,
};

/// The networks area: the line the internet goes over, the WAN port (the one set by hand or else the
/// one the WAN pick chose) or a phone, with the phone it is leaving and those to check (#507); the
/// LAN subnet the appliance picked, with its own address in it, the subnet's first; each access
/// group's group subnet, with the appliance on its first address too (Home's is the LAN subnet itself
/// from first boot, #203), before Activate as well (no
/// device is served from one until then, see [`super::dhcp`]), and its group VLAN from Activate on;
/// then the Infrastructure network (#179, [`GroupId::infrastructure`]), its subnet with the appliance
/// on its first address and its VLAN, before Activate too; and the trunks: the box's ports with a
/// switch or an access point the appliance knows (reported) behind them ([`Wiring::trunks`]), which
/// carry every VLAN the area names tagged. So before Activate they carry the Infrastructure VLAN
/// alone, which keeps a trusted switch reachable once its management is on it, and a tagged device
/// can't leave the setup group: a frame on the Infrastructure VLAN gets the Infrastructure network's
/// rules, which reach nothing but the appliance. The engine picks the subnets before it hands the
/// HAL anything; until then the LAN fields are empty and there are no groups.
pub fn networks(state: &State, ports: &Ports, wiring: &Wiring) -> Networks {
    let (lan_address, lan_prefix) = state.lan.map(|lan| (lan.address().to_string(), lan.prefix)).unwrap_or_default();
    let network = |id: GroupId, subnet: LanSubnet, vlan: Option<u16>| GroupNetwork {
        id: id.0,
        address: subnet.address().to_string(),
        prefix: subnet.prefix,
        vlan,
    };
    let groups = super::groups(state, None)
        .into_iter()
        .filter_map(|group| {
            let vlan = group.spec.vlan.filter(|_| state.activated);
            Some(network(group.id, group.spec.subnet?, vlan))
        })
        .chain(state.infrastructure_network.map(|i| network(GroupId::infrastructure(), i.subnet, Some(i.vlan))))
        .collect();
    Networks {
        wan: line(state, Some(ports)),
        lan_address,
        lan_prefix,
        groups,
        trunks: wiring.trunks.clone(),
        leaving: ports.line.leaving.map(|leaving| leaving.phone),
        checked: mobile::checked(state, ports),
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;
    use crate::state::{GroupId, GroupSpec, LanSubnet};

    fn modem_on(port: u32) -> Ports {
        let now = Time("2030-01-01T10:00:00Z".parse().unwrap());
        let lease = UpstreamLease {
            address: "198.51.100.102".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: now,
            internet: true,
            reached_internet: Some(now),
            server_hardware_address: None,
        };
        Ports { leases: [(port, lease)].into(), ..Ports::default() }
    }

    #[test]
    fn the_wan_is_the_port_the_wan_pick_chose_until_one_is_set_by_hand() {
        assert_eq!(networks(&State::default(), &modem_on(2), &Wiring::default()).wan, Some(2));
        assert_eq!(networks(&State::default(), &Ports::default(), &Wiring::default()).wan, None);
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
    fn each_group_with_a_subnet_is_there_with_the_appliance_on_its_first_address_and_its_vlan_from_activate_on() {
        let mut state = State { lan: Some(LanSubnet::slash_24(192, 168, 37)), activated: true, ..State::default() };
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
            connected: None,
            speed_mbps: None,
            both_can_mbps: None,
            link: Some(InfrastructureId(link.into())),
            device: None,
            poe: None,
            traffic: None,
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
    fn the_port_to_a_reported_switch_is_a_trunk_before_activate_and_after() {
        let before = State::default();
        let after = State { activated: true, ..State::default() };

        assert_eq!(networks(&before, &modem_on(2), &a_reported_switch_on_port_3()).trunks, [3]);
        assert_eq!(networks(&after, &modem_on(2), &a_reported_switch_on_port_3()).trunks, [3]);
    }

    #[test]
    fn before_activate_a_group_has_its_subnet_but_no_vlan_so_no_port_carries_one() {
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
            [GroupNetwork { id: "home".into(), address: "192.168.42.1".into(), prefix: 24, vlan: None }]
        );
    }

    #[test]
    fn the_infrastructure_network_is_there_with_its_vlan_before_activate_and_after() {
        for activated in [false, true] {
            let subnet = LanSubnet::slash_24(192, 168, 61);
            let state = State {
                lan: Some(LanSubnet::slash_24(192, 168, 37)),
                infrastructure_network: Some(crate::state::InfrastructureNetwork { subnet, vlan: 99 }),
                activated,
                ..State::default()
            };

            let area = networks(&state, &modem_on(2), &Wiring::default());

            let infrastructure = GroupNetwork {
                id: "infrastructure".into(),
                address: "192.168.61.1".into(),
                prefix: 24,
                vlan: Some(99),
            };
            assert_eq!(area.groups, [infrastructure], "{activated}");
        }
    }
}
