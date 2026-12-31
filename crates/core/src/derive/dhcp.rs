use std::collections::BTreeSet;

use wrenway_hal::{Dhcp, DhcpGroup};

use super::{devices, infrastructure, own_vlans, reserved_addresses, servers_on_the_lan, servers_on_vlans, wan_port};
use crate::{
    moves,
    observations::{Ports, SeenDevice, SeenInfrastructure},
    state::{GroupId, State},
};

/// The DHCP area: the appliance's DHCP server serves every port of the box except the WAN, where the
/// appliance asks for an address itself.
///
/// Until Activate it serves a port only once the HAL has listened there long enough to have heard
/// another router ([`Ports::listened`]): a box plugged into someone's network at its first boot
/// never answers a device there, not even for the seconds it takes to find the WAN. Nothing is
/// routed before Activate anyway, so holding a port back costs a few seconds of setup.
///
/// **Until Activate, while another DHCP server hands out addresses on the LAN untagged** (on a port
/// that isn't the WAN, [`servers_on_the_lan`], #318), its port is served all the same, in the LAN
/// with its VLANs, so that it and the switches behind it are found and adopted as on the
/// appliance's own LAN; but the appliance answers nobody on the LAN untagged, on any port
/// (`quiet_untagged`): two DHCP servers on one network are never acceptable. It goes on serving
/// its VLANs. The other server's answers are dropped where they come in (`block_other_servers`), so
/// devices on the box's other ports never hear it. And the appliance holds an address in that
/// server's range (`hold_addresses`), the lease it offers the port, where its management and mDNS
/// answer, so that a device on that network reaches setup: only an address in private space
/// (RFC 1918), since one elsewhere is someone's public network. Once the server is silenced the
/// appliance serves the LAN untagged again, and keeps that address until its lease ends.
///
/// **Until Activate the HAL listens for a DHCP server on each VLAN the appliance uses** (`listen_vlans`,
/// [`own_vlans`], #319): its group VLANs and the Infrastructure network's, tagged, on every port it
/// serves. One heard there, on a port that isn't the WAN ([`servers_on_vlans`]), means the box is
/// likely cabled into someone else's network, which runs that VLAN already: the appliance answers
/// nobody at all, on any port or VLAN, untagged or tagged (`quiet_everywhere`), and only warns. Once
/// none has been heard for a while it serves again, by the rules above.
///
/// **From Activate on, every port but the WAN is served**, whatever the ports see: the ports' roles
/// are settled. A link that comes up is served at once, since holding it back would cut the
/// household's devices off for those seconds at every replug and every restart. And another DHCP
/// server on a port is blocked rather than followed (`block_other_servers`, #312): the HAL drops its
/// answers and IPv6 router advertisements where they come in, so a device plugged in with a DHCP
/// server of its own, a travel router or a new access point at its factory settings, never takes
/// the port, often the whole LAN, out of the LAN. It is still named among the other routers
/// ([`super::other_routers`]).
///
/// **While an activated appliance doesn't know its internet port** ([`super::internet_port_unknown`],
/// #488), any port may be the one the internet comes in on, so it serves only the ports its owner is
/// on ([`owners_ports`]), until someone sets the WAN.
///
/// **From Activate on, each device is served from its access group's subnet** (`groups`), by its
/// hardware address: the group it is placed in, as every area places it, if that group has a
/// subnet. Every access group is listed, even with no devices.
///
/// **Each switch and access point the owner trusted is served from the Infrastructure network's
/// subnet** (`infrastructure`, #179), before Activate as after, as soon as the appliance has picked
/// it: one in the Black hole isn't, until Activate is in the setup group.
///
/// **The one device the recovery admits** (`admitted`) is served from the LAN subnet while the
/// recovery lasts, from Activate on: it is listed in the recovery group (`recovery`), which has no
/// subnet. It is alone with the box, so it shares that subnet with nobody, and the recovery sign-in
/// moves it into Home, whose subnet is the LAN subnet on a box set up since #203: there it keeps its
/// address, and its page the router.
///
/// **A newcomer**, a device the core hasn't placed yet (one it hasn't heard of, a switch or an access
/// point nobody trusted yet), is listed in no group: it is served from the subnet of the group the
/// area names for it (`newcomers`, [`super::newcomers`]). From Activate on that is
/// Untrusted's, from its very first address, so it never shares Home's subnet unless it is placed in
/// Home (#206). Before Activate it is the LAN subnet, as for every device then: so a device found
/// during setup, in Home, whose subnet is the LAN subnet, keeps its address through Activate (#203).
///
/// **An address reserved for a device** (`reserved`, #496) is handed with the device that is served from
/// the subnet it is in, and for nobody while its device is served from another. A device the appliance has never seen is listed in that subnet's group already,
/// so its first address is the one reserved for it.
///
/// **Leases are short**, so an address follows a move by itself: 2 minutes on the LAN subnet
/// ([`moves::LAN_LEASE_SECONDS`]) and 4 on a group subnet ([`moves::GROUP_LEASE_SECONDS`]), before
/// Activate and after alike.
pub fn dhcp(
    state: &State,
    ports: &Ports,
    seen: &[SeenDevice],
    items: &[SeenInfrastructure],
    admitted: Option<&str>,
) -> Dhcp {
    let (seen, items) = (super::known_devices(state, seen), super::known_infrastructure(state, items));
    let (seen, items) = (seen.as_ref(), items.as_ref());
    let wan = wan_port(state, Some(ports)).or_else(|| super::waiting(state, ports));
    let owners = super::internet_port_unknown(state, ports).then(|| owners_ports(state, ports, seen));
    let settled = |port: &u32| match &owners {
        Some(owners) => owners.contains(port),
        None => state.activated || ports.listened.contains(port),
    };
    let served = ports.all.iter().copied().filter(|p| Some(*p) != wan && settled(p));
    let others = servers_on_the_lan(state, Some(ports));
    let private = |port: &u32| {
        let address = ports.leases.get(port).and_then(|lease| lease.address.parse::<std::net::Ipv4Addr>().ok());
        address.is_some_and(|address| address.is_private())
    };
    let hold_addresses = others.iter().map(|(port, _)| *port).filter(private).collect();
    let mut groups = match state.activated {
        false => Vec::new(),
        true => super::groups(state, None)
            .into_iter()
            .filter(|group| group.spec.subnet.is_some())
            .map(|group| {
                let placed = seen.iter().filter(|device| devices::placed_in(state, device) == group.id);
                let mut addresses: Vec<String> = placed
                    .flat_map(|device| device.hardware_addresses.iter().cloned())
                    .filter(|address| Some(address.as_str()) != admitted)
                    .collect();
                addresses.sort();
                addresses.dedup();
                DhcpGroup { id: group.id.0, devices: addresses }
            })
            .collect(),
    };
    if state.infrastructure_network.is_some() {
        let trusted = items.iter().filter(|item| infrastructure::placed_in(state, item) == GroupId::infrastructure());
        let mut addresses: Vec<String> = trusted
            .map(|item| item.hardware_address.clone())
            .filter(|address| Some(address.as_str()) != admitted)
            .collect();
        addresses.sort();
        addresses.dedup();
        groups.push(DhcpGroup { id: GroupId::infrastructure().0, devices: addresses });
    }
    let mut reserved = match state.activated {
        true => reserved_addresses::serve(state, seen, items, &mut groups),
        false => Vec::new(),
    };
    if let Some(address) = admitted.filter(|_| state.activated) {
        // One the appliance has never seen may have been listed for its reserved address.
        groups.iter_mut().for_each(|group| group.devices.retain(|device| device != address));
        for reservation in &mut reserved {
            reservation.hardware_address.take_if(|device| device == address);
        }
        groups.push(DhcpGroup { id: GroupId::recovery().0, devices: vec![address.to_string()] });
    }
    Dhcp {
        ports: served.collect(),
        groups,
        lan_lease_seconds: Some(moves::LAN_LEASE_SECONDS),
        group_lease_seconds: Some(moves::GROUP_LEASE_SECONDS),
        newcomers: super::newcomers(state).map(|group| group.0),
        block_other_servers: state.activated || !others.is_empty(),
        quiet_untagged: !others.is_empty(),
        hold_addresses,
        listen_vlans: if state.activated { Vec::new() } else { own_vlans(state) },
        quiet_everywhere: !servers_on_vlans(state, Some(ports)).is_empty(),
        reserved,
    }
}

/// The ports that are surely part of the home network, though nobody said which one is the
/// internet's: where the HAL last heard a device someone signed in on, or a switch or an access point
/// the appliance adopted. A device's access group doesn't tell: one found during setup is in Home
/// whatever port it was on. Nor does being the one device the recovery would admit: one alone may be
/// on the internet side.
fn owners_ports(state: &State, ports: &Ports, seen: &[SeenDevice]) -> BTreeSet<u32> {
    let signed_in = seen.iter().filter(|device| device.told.user_agent.is_some());
    let owners: BTreeSet<&str> = signed_in
        .flat_map(|device| device.hardware_addresses.iter().map(String::as_str))
        .chain(state.adopted.keys().map(String::as_str))
        .collect();
    let heard = ports.heard();
    heard.iter().filter(|h| owners.contains(h.hardware_address.as_str())).filter_map(|h| h.port).collect()
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;
    use crate::state::{DeviceId, DeviceSpec, GroupId, GroupSpec, LanSubnet};

    /// A box with four ports, every one listened on, and a lease on each of `leased`, with no
    /// internet.
    fn ports(leased: &[u32]) -> Ports {
        let lease = |port: u32| UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: Time(format!("2030-01-01T10:0{port}:00Z").parse().unwrap()),
            internet: false,
            reached_internet: None,
            server_hardware_address: None,
        };
        Ports {
            all: vec![1, 2, 3, 4],
            leases: leased.iter().map(|p| (*p, lease(*p))).collect(),
            listened: [1, 2, 3, 4].into(),
            hearing: None,
            speeds: Default::default(),
            dropped: Vec::new(),
            lldp: Vec::new(),
            answers_on: Default::default(),
            heard_before: Vec::new(),
            box_address: None,
            held: Default::default(),
            vlan_servers: Vec::new(),
            ..Ports::default()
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
        assert_eq!(dhcp(&State::default(), &ports(&[]), &[], &[], None).ports, vec![1, 2, 3, 4]);
    }

    #[test]
    fn the_wan_is_not_served_and_before_activate_a_port_with_another_dhcp_server_is_but_nobody_untagged() {
        // Port 2 got its lease first, so it is the WAN; port 3 is another DHCP server on the LAN
        // (#318): its port stays in the LAN, and the box answers nobody on the LAN untagged.
        let area = dhcp(&State::default(), &ports(&[2, 3]), &[], &[], None);

        assert_eq!(area.ports, vec![1, 3, 4]);
        assert!(area.quiet_untagged);
        assert!(area.block_other_servers, "its answers reach no other port");
        assert_eq!(area.hold_addresses, Vec::<u32>::new(), "198.51.100.103 is nobody's private range");
    }

    /// The same box, with a factory access point on port 3 handing out `192.168.1.0/24` from
    /// `02:00:00:00:00:31`.
    fn with_a_factory_access_point() -> Ports {
        let mut ports = ports(&[2, 3]);
        let lease = ports.leases.get_mut(&3).unwrap();
        lease.address = "192.168.1.152".into();
        lease.gateway = Some("192.168.1.1".into());
        lease.server_hardware_address = Some("02:00:00:00:00:31".into());
        ports
    }

    #[test]
    fn before_activate_the_box_holds_an_address_in_another_dhcp_servers_private_range_and_never_on_the_wan() {
        let area = dhcp(&State::default(), &with_a_factory_access_point(), &[], &[], None);

        assert_eq!(area.hold_addresses, vec![3], "not port 2, the WAN, whatever its range");
        assert_eq!(
            servers_on_the_lan(&State::default(), Some(&with_a_factory_access_point())),
            [(3, Some("02:00:00:00:00:31".into()))]
        );
    }

    #[test]
    fn once_the_other_dhcp_server_is_silenced_the_box_serves_the_lan_untagged_again() {
        // No offer heard for a while: the HAL reports port 3 with no lease.
        let area = dhcp(&State::default(), &ports(&[2]), &[], &[], None);

        assert!(!area.quiet_untagged);
        assert!(!area.block_other_servers);
        assert_eq!(area.hold_addresses, Vec::<u32>::new());
        assert_eq!(area.ports, vec![1, 3, 4]);
    }

    #[test]
    fn from_activate_on_no_dhcp_server_on_the_lan_quiets_the_box_or_has_it_hold_an_address() {
        let fixed = State { wan_port: Some(2), ..activated() };

        let area = dhcp(&fixed, &with_a_factory_access_point(), &[], &[], None);

        assert!(!area.quiet_untagged, "#312 blocks it instead");
        assert_eq!(area.hold_addresses, Vec::<u32>::new());
        assert!(servers_on_the_lan(&fixed, Some(&with_a_factory_access_point())).is_empty());
    }

    #[test]
    fn a_wan_set_by_hand_is_not_served_even_with_no_lease() {
        // The lease on port 2 is another DHCP server's, on the LAN side: port 2 is served (#318).
        assert_eq!(dhcp(&by_hand(4), &ports(&[2]), &[], &[], None).ports, vec![1, 2, 3]);
    }

    #[test]
    fn with_no_ports_known_nothing_is_served() {
        assert_eq!(dhcp(&State::default(), &Ports::default(), &[], &[], None).ports, Vec::<u32>::new());
    }

    #[test]
    fn before_activate_a_port_the_hal_has_not_listened_on_yet_is_not_served() {
        // At first boot: nothing listened yet, then ports 1 and 2, the household's router heard on 1.
        assert_eq!(dhcp(&State::default(), &listened_on(&[], &[]), &[], &[], None).ports, Vec::<u32>::new());
        assert_eq!(dhcp(&State::default(), &listened_on(&[], &[1]), &[], &[], None).ports, Vec::<u32>::new());
        assert_eq!(dhcp(&State::default(), &listened_on(&[1, 2], &[1]), &[], &[], None).ports, vec![2]);
        assert_eq!(dhcp(&by_hand(4), &listened_on(&[2], &[]), &[], &[], None).ports, vec![2]);
    }

    #[test]
    fn from_activate_on_a_port_is_served_whether_listened_on_or_not() {
        let fixed = State { wan_port: Some(1), ..activated() };

        assert_eq!(dhcp(&fixed, &listened_on(&[], &[]), &[], &[], None).ports, vec![2, 3, 4]);
    }

    #[test]
    fn from_activate_on_a_port_where_another_router_hands_out_addresses_is_served_and_that_router_blocked() {
        // An access point at its factory settings plugged in behind port 3, the box's one LAN port
        // in use (#312).
        let fixed = State { wan_port: Some(1), ..activated() };

        let area = dhcp(&fixed, &listened_on(&[2], &[1, 3]), &[], &[], None);

        assert_eq!(area.ports, vec![2, 3, 4]);
        assert!(area.block_other_servers);
        assert_eq!(super::super::other_routers(&fixed, Some(&ports(&[1, 3]))), vec![3], "still named");
    }

    #[test]
    fn activated_with_no_wan_a_device_alone_with_the_box_opens_its_port_only_if_someone_signed_in_on_it() {
        let heard_before = vec![wrenway_hal::HeardAddress::on_port("02:00:00:00:00:01", 3)];
        let ports = Ports { heard_before, ..ports(&[]) };

        let mut laptop = SeenDevice {
            id: DeviceId("1".into()),
            hardware_addresses: vec!["02:00:00:00:00:01".into()],
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T10:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T10:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        };
        let served = |laptop: &SeenDevice| {
            let admitted = Some("02:00:00:00:00:01");
            dhcp(&activated(), &ports, std::slice::from_ref(laptop), &[], admitted).ports
        };

        assert_eq!(served(&laptop), Vec::<u32>::new());
        laptop.told.user_agent = Some("A browser".into());
        assert_eq!(served(&laptop), vec![3]);
    }

    #[test]
    fn before_activate_with_no_other_dhcp_server_nothing_is_blocked_or_quiet() {
        for area in
            [dhcp(&State::default(), &ports(&[2]), &[], &[], None), dhcp(&by_hand(4), &ports(&[]), &[], &[], None)]
        {
            assert!(!area.block_other_servers);
            assert!(!area.quiet_untagged);
        }
    }

    /// Every built-in group with its group VLAN (10, 20, 30, 40) and the Infrastructure network on
    /// VLAN 99, the WAN set by hand on port 1.
    fn with_vlans(activated: bool) -> State {
        let mut state = State { activated, wan_port: Some(1), ..State::default() };
        for (n, id) in GroupId::built_in().into_iter().enumerate() {
            let (subnet, vlan) = (LanSubnet::slash_24(192, 168, 40 + n as u8), 10 * (n as u16 + 1));
            state
                .groups
                .insert(id.clone(), GroupSpec { subnet: Some(subnet), vlan: Some(vlan), ..id.default_spec().unwrap() });
        }
        let subnet = LanSubnet::slash_24(192, 168, 99);
        state.infrastructure_network = Some(crate::state::InfrastructureNetwork { subnet, vlan: 99 });
        state
    }

    /// The same box, hearing a DHCP server tagged on `port` with each of `vlans`.
    fn hearing_on_vlans(port: u32, vlans: &[u16]) -> Ports {
        let server =
            |vlan: &u16| wrenway_hal::VlanServer { port, vlan: *vlan, hardware_address: "02:00:00:00:01:01".into() };
        Ports { vlan_servers: vlans.iter().map(server).collect(), ..ports(&[]) }
    }

    #[test]
    fn before_activate_the_hal_listens_on_each_vlan_the_appliance_uses_and_on_none_from_activate_on() {
        assert_eq!(dhcp(&with_vlans(false), &ports(&[]), &[], &[], None).listen_vlans, [10, 20, 30, 40, 99]);
        assert_eq!(dhcp(&with_vlans(true), &ports(&[]), &[], &[], None).listen_vlans, Vec::<u16>::new());
    }

    #[test]
    fn before_activate_a_dhcp_server_on_a_vlan_the_appliance_uses_quiets_it_everywhere() {
        // Someone else's network on port 3, running Visitors' VLAN (#319).
        let area = dhcp(&with_vlans(false), &hearing_on_vlans(3, &[20]), &[], &[], None);

        assert!(area.quiet_everywhere);
        assert_eq!(area.ports, vec![2, 3, 4], "the ports stay as they are");
        assert!(!area.quiet_untagged && !area.block_other_servers, "it only warns");
        let infrastructure = dhcp(&with_vlans(false), &hearing_on_vlans(2, &[99]), &[], &[], None);
        assert!(infrastructure.quiet_everywhere, "the Infrastructure network's VLAN too");
    }

    #[test]
    fn a_dhcp_server_on_a_vlan_the_appliance_doesnt_use_on_the_wan_or_once_silenced_quiets_nothing() {
        for (state, ports) in [
            (with_vlans(false), hearing_on_vlans(3, &[50])),
            (with_vlans(false), hearing_on_vlans(1, &[20])),
            (with_vlans(false), hearing_on_vlans(3, &[])),
            (with_vlans(true), hearing_on_vlans(3, &[20])),
        ] {
            assert!(!dhcp(&state, &ports, &[], &[], None).quiet_everywhere, "{:?}", ports.vlan_servers);
        }
    }

    fn seen(id: &str, address: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![address.into()],
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    /// Every built-in group with a subnet of its own, the tablet (device 1) moved to Home, the phone
    /// (device 2) left in Untrusted.
    fn with_group_subnets(activated: bool) -> (State, Vec<SeenDevice>) {
        let mut state = State { activated, wan_port: Some(1), ..State::default() };
        for (n, id) in GroupId::built_in().into_iter().enumerate() {
            let subnet = LanSubnet::slash_24(192, 168, 40 + n as u8);
            state.groups.insert(id.clone(), GroupSpec { subnet: Some(subnet), ..id.default_spec().unwrap() });
        }
        let tablet = DeviceSpec { name: "tablet".into(), group: GroupId::home(), paused: false, icon: None };
        state.devices.insert(DeviceId("1".into()), tablet);
        (state, vec![seen("1", "02:00:00:00:00:01"), seen("2", "02:00:00:00:00:02")])
    }

    fn served_from(dhcp: &Dhcp) -> Vec<(String, Vec<String>)> {
        dhcp.groups.iter().map(|g| (g.id.clone(), g.devices.clone())).collect()
    }

    #[test]
    fn before_activate_every_device_stays_on_the_lan_subnet() {
        let (state, seen) = with_group_subnets(false);

        assert!(dhcp(&state, &ports(&[]), &seen, &[], None).groups.is_empty());
    }

    #[test]
    fn from_activate_on_each_device_is_served_from_its_groups_subnet_and_every_group_is_listed() {
        let (state, seen) = with_group_subnets(true);

        let area = dhcp(&state, &ports(&[]), &seen, &[], None);

        assert_eq!(
            served_from(&area),
            [
                ("home".into(), vec!["02:00:00:00:00:01".into()]),
                ("visitors".into(), vec![]),
                ("untrusted".into(), vec!["02:00:00:00:00:02".into()]),
                ("black_hole".into(), vec![]),
            ]
        );
    }

    #[test]
    fn the_device_the_recovery_admits_is_served_from_the_lan_subnet_in_the_recovery_group() {
        let (state, seen) = with_group_subnets(true);

        let area = dhcp(&state, &ports(&[]), &seen, &[], Some("02:00:00:00:00:02"));

        assert_eq!(area.groups[2], DhcpGroup { id: "untrusted".into(), devices: vec![] });
        let recovery = DhcpGroup { id: "recovery".into(), devices: vec!["02:00:00:00:00:02".into()] };
        assert_eq!(area.groups.last(), Some(&recovery), "a group with no subnet: the LAN subnet, not Untrusted's");
        let (before, seen) = with_group_subnets(false);
        assert!(dhcp(&before, &ports(&[]), &seen, &[], Some("02:00:00:00:00:02")).groups.is_empty(), "before Activate");
    }

    #[test]
    fn a_newcomer_is_served_from_the_lan_subnet_before_activate_and_from_untrusteds_after() {
        let (before, seen) = with_group_subnets(false);
        let (after, _) = with_group_subnets(true);
        let (mut no_subnet, _) = with_group_subnets(true);
        no_subnet.groups.get_mut(&GroupId::untrusted()).unwrap().subnet = None;

        assert_eq!(dhcp(&before, &ports(&[]), &seen, &[], None).newcomers, None, "Home's, the LAN subnet (#203)");
        assert_eq!(dhcp(&after, &ports(&[]), &seen, &[], None).newcomers.as_deref(), Some("untrusted"), "#206");
        assert_eq!(dhcp(&no_subnet, &ports(&[]), &seen, &[], None).newcomers, None, "Untrusted with no subnet");
    }

    #[test]
    fn leases_last_two_minutes_on_the_lan_subnet_and_four_on_a_group_subnet_before_activate_and_after() {
        for activated in [false, true] {
            let (state, seen) = with_group_subnets(activated);

            let area = dhcp(&state, &ports(&[]), &seen, &[], None);

            assert_eq!((area.lan_lease_seconds, area.group_lease_seconds), (Some(120), Some(240)), "{activated}");
        }
    }

    #[test]
    fn a_group_without_a_subnet_serves_nobody_from_one() {
        let (mut state, seen) = with_group_subnets(true);
        state.groups.get_mut(&GroupId::home()).unwrap().subnet = None;

        let ids: Vec<String> = dhcp(&state, &ports(&[]), &seen, &[], None).groups.into_iter().map(|g| g.id).collect();

        assert_eq!(ids, ["visitors", "untrusted", "black_hole"]);
    }

    fn item(id: &str, address: &str) -> SeenInfrastructure {
        let at = "2030-01-01T10:00:00Z".parse().unwrap();
        SeenInfrastructure {
            id: crate::state::InfrastructureId(id.into()),
            kind: crate::state::InfrastructureKind::Switch,
            hardware_address: address.into(),
            ip_address: Some("192.168.37.21".into()),
            name: None,
            model: None,
            first_seen: at,
            last_seen: at,
            radius_asked: None,
            connected_unasked: None,
            // Reached over Wi-Fi, so trusted only as the owner says (#203).
            over_wifi: true,
            found_after_activate: false,
            generation: 0,
        }
    }

    /// Switch 1, nobody touched; 2, trusted; 3, trusted, in the Black hole; with the Infrastructure
    /// network picked.
    fn with_switches(activated: bool) -> (State, Vec<SeenInfrastructure>) {
        let (mut state, _) = with_group_subnets(activated);
        let subnet = LanSubnet::slash_24(192, 168, 61);
        state.infrastructure_network = Some(crate::state::InfrastructureNetwork { subnet, vlan: 99 });
        for (id, black_hole) in [("2", false), ("3", true)] {
            let intent = crate::state::InfrastructureIntent {
                name: format!("switch {id}"),
                black_hole,
                trusted: true,
                untrusted: false,
                poe_off: Default::default(),
                unadopted: false,
            };
            state.infrastructure.insert(crate::state::InfrastructureId(id.into()), intent);
        }
        let items = ["1", "2", "3"].map(|n| item(n, &format!("02:00:00:00:00:2{n}")));
        (state, items.to_vec())
    }

    #[test]
    fn a_trusted_switch_is_served_from_the_infrastructure_network_before_activate_and_after() {
        for activated in [false, true] {
            let (state, items) = with_switches(activated);

            let area = dhcp(&state, &ports(&[]), &[], &items, None);

            let infrastructure = area.groups.last().unwrap();
            assert_eq!(infrastructure.id, "infrastructure", "{activated}");
            assert_eq!(infrastructure.devices, ["02:00:00:00:00:22"], "neither one untrusted nor the Black hole's");
        }
        let (state, items) = with_switches(false);
        assert_eq!(dhcp(&state, &ports(&[]), &[], &items, None).groups.len(), 1, "before Activate it alone serves");
    }

    #[test]
    fn with_no_infrastructure_network_picked_yet_a_trusted_switch_stays_on_the_lan_subnet() {
        let (mut state, items) = with_switches(true);
        state.infrastructure_network = None;

        let area = dhcp(&state, &ports(&[]), &[], &items, None);

        assert!(area.groups.iter().all(|g| g.id != "infrastructure"));
    }
}
