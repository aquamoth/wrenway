use wrenway_hal::{Dhcp, Radius, RadiusDevice};

use super::infrastructure::spec;
use crate::{
    moves::DoingRadius,
    observations::SeenInfrastructure,
    state::{GroupId, State},
};

/// The RADIUS area: the appliance's RADIUS server answers the MAC authentication (MAB) of the
/// switches and access points the owner trusted (reported), but those in the Black hole, each by
/// the address it was last found at, with the appliance's secret ([`crate::radius`]).
///
/// **Each device's VLAN is that of the subnet the DHCP server serves it from** (`dhcp`, as
/// [`super::dhcp`] works it out): a device served from its access group's subnet gets that group's
/// VLAN, so it lands on the same subnet wherever it is plugged in, and a switch or an access point the
/// owner trusted, served from the Infrastructure network's (#179), gets that network's VLAN. From
/// Activate on, the other switches and access points and the one device the recovery admits
/// (`admitted`), which the DHCP server serves from the LAN subnet, are accepted with no VLAN, on the
/// LAN untagged; any other hardware address gets Untrusted's VLAN, as it gets Untrusted's rules.
/// Before Activate everyone is accepted with no VLAN: every device is on the LAN subnet then, and no
/// port of the box carries a group VLAN ([`super::networks`]).
pub fn radius(state: &State, dhcp: &Dhcp, infrastructure: &[SeenInfrastructure], admitted: Option<&str>) -> Radius {
    let infrastructure = super::known_infrastructure(state, infrastructure);
    let infrastructure = infrastructure.as_ref();
    let vlan_of = |id: &GroupId| match *id == GroupId::infrastructure() {
        true => state.infrastructure_network.map(|network| network.vlan),
        false => super::group(state, id, None).and_then(|group| group.spec.vlan),
    };
    let clients = clients(state, infrastructure).map(|(_, address)| address).collect();
    let mut devices = Vec::new();
    let mut default_vlan = None;
    if state.activated {
        for group in &dhcp.groups {
            let vlan = vlan_of(&GroupId(group.id.clone()));
            let served = group.devices.iter().map(|address| RadiusDevice { hardware_address: address.clone(), vlan });
            devices.extend(served);
        }
        let untagged = infrastructure.iter().map(|seen| seen.hardware_address.as_str()).chain(admitted);
        devices.extend(untagged.map(|address| RadiusDevice { hardware_address: address.into(), vlan: None }));
        devices.sort_by(|a, b| a.hardware_address.cmp(&b.hardware_address));
        devices.dedup_by(|a, b| a.hardware_address == b.hardware_address);
        default_vlan = vlan_of(&GroupId::untrusted());
    }
    Radius { secret: state.radius_secret.clone().unwrap_or_default(), clients, devices, default_vlan }
}

/// The reported switches and access points that do RADIUS, each with the address it asks from: the
/// RADIUS area's clients ([`radius`]) that have asked the appliance's RADIUS server
/// (`SeenInfrastructure::radius_asked`), once is enough, since the store keeps it. A device moved there gets
/// a RADIUS Disconnect ([`crate::moves`]); one on a switch that hasn't asked yet follows at its next
/// renewal, as behind an unmanaged switch.
pub fn doing_radius(state: &State, infrastructure: &[SeenInfrastructure]) -> DoingRadius {
    let infrastructure = super::known_infrastructure(state, infrastructure);
    clients(state, &infrastructure)
        .filter(|(seen, _)| seen.radius_asked.is_some())
        .map(|(seen, address)| (seen.id.clone(), address))
        .collect()
}

/// The switches and access points the owner trusted (reported), but those in the Black hole, each
/// with the IPv4 address it was last found at; one found at an address that isn't IPv4 is none.
fn clients<'a>(
    state: &'a State,
    infrastructure: &'a [SeenInfrastructure],
) -> impl Iterator<Item = (&'a SeenInfrastructure, String)> + 'a {
    infrastructure
        .iter()
        .filter(|seen| {
            let spec = spec(state, seen);
            spec.trusted && !spec.black_hole
        })
        .filter_map(|seen| Some((seen, seen.address()?.to_string())))
}

#[cfg(test)]
mod tests {
    use wrenway_hal::DhcpGroup;

    use super::*;
    use crate::state::{GroupSpec, InfrastructureId, InfrastructureIntent, InfrastructureKind};

    const TABLET: &str = "02:00:00:00:00:01";
    const LAPTOP: &str = "02:00:00:00:00:02";
    const SWITCH: &str = "02:00:00:00:00:21";

    /// An activated appliance whose groups have the VLANs 10, 20, 30 and 40, in order, and a secret.
    fn activated() -> State {
        let mut state = State { activated: true, radius_secret: Some("an-example-secret".into()), ..State::default() };
        for (n, id) in GroupId::built_in().into_iter().enumerate() {
            let spec = GroupSpec { vlan: Some(10 * (n as u16 + 1)), ..id.default_spec().unwrap() };
            state.groups.insert(id, spec);
        }
        state
    }

    /// The DHCP area serving these devices from each group's subnet.
    fn serving(groups: &[(&str, &[&str])]) -> Dhcp {
        let groups = groups
            .iter()
            .map(|(id, devices)| DhcpGroup { id: (*id).into(), devices: devices.iter().map(|d| (*d).into()).collect() })
            .collect();
        Dhcp { groups, ..Dhcp::default() }
    }

    fn switch(id: u64, address: &str, ip_address: &str) -> SeenInfrastructure {
        let at = "2030-01-01T10:00:00Z".parse().unwrap();
        SeenInfrastructure {
            id: InfrastructureId(id.to_string()),
            kind: InfrastructureKind::Switch,
            hardware_address: address.into(),
            ip_address: Some(ip_address.into()),
            name: Some("hall-switch".into()),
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

    fn set(state: &mut State, id: u64, black_hole: bool, trusted: bool) {
        let intent = InfrastructureIntent {
            name: "Hall switch".into(),
            black_hole,
            trusted,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId(id.to_string()), intent);
    }

    fn device(address: &str, vlan: Option<u16>) -> RadiusDevice {
        RadiusDevice { hardware_address: address.into(), vlan }
    }

    #[test]
    fn each_device_gets_the_vlan_of_the_group_it_is_served_from_and_anyone_else_untrusteds() {
        let dhcp = serving(&[("home", &[TABLET]), ("visitors", &[]), ("untrusted", &[LAPTOP])]);

        let radius = radius(&activated(), &dhcp, &[], None);

        assert_eq!(radius.devices, vec![device(TABLET, Some(10)), device(LAPTOP, Some(30))]);
        assert_eq!(radius.default_vlan, Some(30), "Untrusted's");
        assert_eq!(radius.secret, "an-example-secret");
    }

    #[test]
    fn a_device_moved_to_another_group_gets_its_new_groups_vlan() {
        let before = radius(&activated(), &serving(&[("home", &[TABLET])]), &[], None);
        let after = radius(&activated(), &serving(&[("visitors", &[TABLET])]), &[], None);

        assert_eq!((before.devices, after.devices), (vec![device(TABLET, Some(10))], vec![device(TABLET, Some(20))]));
    }

    #[test]
    fn a_trusted_switch_served_from_the_infrastructure_network_gets_its_vlan() {
        let mut state = activated();
        let subnet = crate::state::LanSubnet::slash_24(192, 168, 61);
        state.infrastructure_network = Some(crate::state::InfrastructureNetwork { subnet, vlan: 99 });

        let radius =
            radius(&state, &serving(&[("infrastructure", &[SWITCH])]), &[switch(1, SWITCH, "192.168.61.20")], None);

        assert_eq!(radius.devices, vec![device(SWITCH, Some(99))]);
    }

    #[test]
    fn the_switches_and_access_points_nobody_trusted_and_the_device_the_recovery_admits_stay_on_the_lan_untagged() {
        let radius = radius(&activated(), &serving(&[]), &[switch(1, SWITCH, "192.168.37.20")], Some(TABLET));

        assert_eq!(radius.devices, vec![device(TABLET, None), device(SWITCH, None)]);
    }

    #[test]
    fn only_switches_and_access_points_the_owner_trusted_out_of_the_black_hole_may_ask() {
        let mut state = activated();
        set(&mut state, 1, false, true);
        set(&mut state, 3, true, true);
        let seen = [
            switch(1, SWITCH, "192.168.37.20"),
            switch(2, "02:00:00:00:00:22", "192.168.37.21"),
            switch(3, "02:00:00:00:00:23", "192.168.37.22"),
        ];

        assert_eq!(radius(&state, &serving(&[]), &seen, None).clients, vec!["192.168.37.20".to_string()]);
    }

    #[test]
    fn before_activate_everyone_is_accepted_with_no_vlan_and_the_trusted_switches_may_ask_already() {
        let mut state = State { radius_secret: Some("an-example-secret".into()), ..activated() };
        state.activated = false;
        set(&mut state, 1, false, true);

        let radius = radius(&state, &Dhcp::default(), &[switch(1, SWITCH, "192.168.37.20")], None);

        assert_eq!(
            radius,
            Radius {
                secret: "an-example-secret".into(),
                clients: vec!["192.168.37.20".into()],
                devices: vec![],
                default_vlan: None,
            }
        );
    }

    #[test]
    fn with_no_secret_picked_yet_the_secret_is_empty_so_nobody_is_answered() {
        assert_eq!(radius(&State::default(), &Dhcp::default(), &[], None).secret, "");
    }

    #[test]
    fn a_reported_switch_does_radius_once_it_has_asked_and_one_in_the_black_hole_or_untrusted_never() {
        let mut state = activated();
        set(&mut state, 1, false, true);
        set(&mut state, 2, false, true);
        set(&mut state, 3, true, true);
        let asked = |seen: SeenInfrastructure| SeenInfrastructure { radius_asked: Some(seen.last_seen), ..seen };
        let seen = [
            asked(switch(1, SWITCH, "192.168.37.20")),
            switch(2, "02:00:00:00:00:22", "192.168.37.21"),
            asked(switch(3, "02:00:00:00:00:23", "192.168.37.22")),
            asked(switch(4, "02:00:00:00:00:24", "192.168.37.23")),
        ];

        assert_eq!(
            doing_radius(&state, &seen),
            DoingRadius::from([(InfrastructureId("1".into()), "192.168.37.20".to_string())]),
            "the second hasn't asked, the third is in the Black hole, nobody trusted the fourth"
        );
    }
}
