use wrenway_hal::{AccessGroup, Reachability};

use super::devices::{placed_in, spec};
use crate::{
    observations::{SeenDevice, SeenInfrastructure},
    state::{GroupId, State},
};

/// The reachability area: every built-in group that routes (all but the Black hole), with its rules
/// (see [`GroupId::reach`]) and the management access its spec says, and who is in it.
///
/// Until Activate nothing is routed, so every device the appliance has seen is black-holed: its
/// traffic is logged and dropped. The one exception is the device driving setup, once the admin
/// password is saved: it is in Home, with the internet. From Activate on, each device is in its
/// access group: the one someone placed it in, or Untrusted. A device in the Black hole, or in a
/// group that doesn't exist, stays black-holed.
///
/// From Activate on, a device in a group that routes is paused while it is paused on its own or its
/// group is: it stays in its group and is listed in `paused` too. A black-holed device is only
/// black-holed, since it reaches nothing anyway. Nothing is paused before Activate, the device
/// driving setup included.
///
/// A switch or an access point (`infrastructure`) is no device: it is placed by its own access group
/// (Untrusted until someone moves it) before Activate too, by its hardware address, since the
/// appliance reads it over SNMP, for its check before Activate as afterwards, and a black-holed one
/// never answers. So only one in the Black hole (or in a group that doesn't exist) is black-holed.
/// From Activate on it is paused while its group is, as a device is.
pub fn reachability(state: &State, seen: &[SeenDevice], infrastructure: &[SeenInfrastructure]) -> Reachability {
    let access_groups = super::groups(state, None);
    let mut groups: Vec<AccessGroup> = access_groups
        .iter()
        .filter_map(|group| {
            let reach = group.id.reach()?;
            Some(AccessGroup {
                devices: vec![],
                reaches: reach.groups.into_iter().map(|g| g.0).collect(),
                internet: reach.internet,
                // Its management access is in its spec: Home's can be turned off.
                management: group.spec.management,
                id: group.id.0.clone(),
            })
        })
        .collect();
    let paused_groups: Vec<GroupId> = access_groups.into_iter().filter(|g| g.spec.paused).map(|g| g.id).collect();
    let (mut black_hole, mut paused) = (Vec::new(), Vec::new());
    for seen in seen {
        let addresses = seen.hardware_addresses.iter().cloned();
        let group = placed_in(state, seen);
        let Some(routed) = group.and_then(|g| groups.iter_mut().find(|routed| routed.id == g.0)) else {
            black_hole.extend(addresses);
            continue;
        };
        routed.devices.extend(addresses.clone());
        let spec = spec(state, seen);
        if state.activated && (spec.paused || paused_groups.contains(&spec.group)) {
            paused.extend(addresses);
        }
    }
    for item in infrastructure {
        let group = super::infrastructure_spec(state, item).group;
        let address = item.hardware_address.clone();
        let Some(routed) = groups.iter_mut().find(|routed| routed.id == group.0) else {
            black_hole.push(address);
            continue;
        };
        routed.devices.push(address.clone());
        if state.activated && paused_groups.contains(&group) {
            paused.push(address);
        }
    }
    for members in groups.iter_mut().map(|g| &mut g.devices).chain([&mut black_hole, &mut paused]) {
        members.sort();
        members.dedup();
    }
    Reachability { groups, black_hole, paused }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::AccessGroup;

    use super::*;
    use crate::state::{Account, AccountId, DeviceId, DeviceSpec, GroupId, GroupSpec, Role};

    fn seen(id: &str, addresses: &[&str]) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    fn group(id: &str, devices: &[&str], reaches: &[&str], management: bool) -> AccessGroup {
        AccessGroup {
            id: id.into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
            reaches: reaches.iter().map(|r| r.to_string()).collect(),
            internet: true,
            management,
        }
    }

    /// The built-in groups that route, with these devices in each.
    fn groups(home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Vec<AccessGroup> {
        vec![
            group("home", home, &["home"], true),
            group("visitors", visitors, &[], false),
            group("untrusted", untrusted, &[], false),
        ]
    }

    /// Setup driven by device `id`, with the admin password saved.
    fn driven_by(id: &str) -> State {
        let root = Account { role: Role::Owner, password_hash: "$argon2id$v=19$not-a-real-hash".into() };
        State {
            driving_setup: Some(DeviceId(id.into())),
            accounts: [(AccountId::root(), root)].into(),
            ..State::default()
        }
    }

    #[test]
    fn before_the_admin_password_is_saved_the_device_driving_setup_is_black_holed_like_every_other() {
        let state = State { driving_setup: Some(DeviceId("1".into())), ..State::default() };

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[]);

        assert_eq!((reach.groups, reach.black_hole), (groups(&[], &[], &[]), vec!["02:00:00:00:00:01".into()]));
    }

    fn placed(state: &mut State, id: &str, group: GroupId) {
        state.devices.insert(DeviceId(id.into()), DeviceSpec { name: format!("device {id}"), group, paused: false });
    }

    #[test]
    fn with_no_devices_every_group_is_listed_with_its_rules_and_nobody_in_it() {
        assert_eq!(
            reachability(&State::default(), &[], &[]),
            Reachability { groups: groups(&[], &[], &[]), black_hole: vec![], paused: vec![] }
        );
    }

    #[test]
    fn before_activate_every_address_of_every_device_is_black_holed_whatever_its_group() {
        let mut state = State::default();
        placed(&mut state, "1", GroupId::home());
        let devices = [seen("1", &["02:00:00:00:00:02"]), seen("2", &["02:00:00:00:00:01", "02:00:00:00:00:03"])];

        assert_eq!(
            reachability(&state, &devices, &[]),
            Reachability {
                groups: groups(&[], &[], &[]),
                black_hole: vec!["02:00:00:00:00:01".into(), "02:00:00:00:00:02".into(), "02:00:00:00:00:03".into()],
                paused: vec![],
            }
        );
    }

    #[test]
    fn before_activate_the_device_driving_setup_alone_is_routed_in_home_whatever_its_group() {
        let mut state = driven_by("2");
        placed(&mut state, "1", GroupId::home());
        placed(&mut state, "2", GroupId::visitors());
        let devices = [seen("1", &["02:00:00:00:00:01"]), seen("2", &["02:00:00:00:00:03", "02:00:00:00:00:02"])];

        assert_eq!(
            reachability(&state, &devices, &[]),
            Reachability {
                groups: groups(&["02:00:00:00:00:02", "02:00:00:00:00:03"], &[], &[]),
                black_hole: vec!["02:00:00:00:00:01".into()],
                paused: vec![],
            }
        );
    }

    #[test]
    fn before_activate_the_device_driving_setup_is_not_paused_whatever_is_paused() {
        let mut state = driven_by("1");
        placed(&mut state, "1", GroupId::home());
        pause_device(&mut state, "1", true);
        pause_group(&mut state, GroupId::home(), true);

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[]);

        assert_eq!(reach.groups[0].devices, ["02:00:00:00:00:01"]);
        assert_eq!(reach.paused, Vec::<String>::new());
    }

    #[test]
    fn after_activate_each_device_is_in_its_access_group_and_the_black_hole_stays_black_holed() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        placed(&mut state, "2", GroupId::visitors());
        placed(&mut state, "3", GroupId::black_hole());
        // Device 4 is one nobody touched: it is in Untrusted, where every new device lands.
        let devices = [
            seen("1", &["02:00:00:00:00:12", "02:00:00:00:00:11"]),
            seen("2", &["02:00:00:00:00:21"]),
            seen("3", &["02:00:00:00:00:31"]),
            seen("4", &["02:00:00:00:00:41"]),
        ];

        assert_eq!(
            reachability(&state, &devices, &[]),
            Reachability {
                groups: groups(
                    &["02:00:00:00:00:11", "02:00:00:00:00:12"],
                    &["02:00:00:00:00:21"],
                    &["02:00:00:00:00:41"]
                ),
                black_hole: vec!["02:00:00:00:00:31".into()],
                paused: vec![],
            }
        );
    }

    #[test]
    fn after_activate_a_device_in_a_group_that_does_not_exist_is_black_holed() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId("gone".into()));

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[]);

        assert_eq!(reach.black_hole, vec!["02:00:00:00:00:01".to_string()]);
        assert_eq!(reach.groups, groups(&[], &[], &[]));
    }

    #[test]
    fn home_with_its_management_access_turned_off_reaches_everything_else_it_did() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        state
            .groups
            .insert(GroupId::home(), GroupSpec { management: false, ..GroupId::home().default_spec().unwrap() });

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[]);

        let mut expected = groups(&["02:00:00:00:00:01"], &[], &[]);
        expected[0].management = false;
        assert_eq!(reach.groups, expected);
    }

    // ---- pauses ----

    fn pause_group(state: &mut State, id: GroupId, paused: bool) {
        let spec = GroupSpec { paused, ..id.default_spec().unwrap() };
        state.groups.insert(id, spec);
    }

    fn pause_device(state: &mut State, id: &str, paused: bool) {
        state.devices.get_mut(&DeviceId(id.into())).unwrap().paused = paused;
    }

    /// An activated appliance with two devices in Home (the first with two addresses) and one in
    /// Visitors.
    fn activated_with_home_and_visitors() -> (State, [SeenDevice; 3]) {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        placed(&mut state, "2", GroupId::home());
        placed(&mut state, "3", GroupId::visitors());
        let devices = [
            seen("1", &["02:00:00:00:00:12", "02:00:00:00:00:11"]),
            seen("2", &["02:00:00:00:00:21"]),
            seen("3", &["02:00:00:00:00:31"]),
        ];
        (state, devices)
    }

    #[test]
    fn pausing_a_group_puts_every_device_in_it_on_pause_and_they_stay_in_it() {
        let (mut state, devices) = activated_with_home_and_visitors();

        pause_group(&mut state, GroupId::home(), true);

        assert_eq!(
            reachability(&state, &devices, &[]),
            Reachability {
                groups: groups(
                    &["02:00:00:00:00:11", "02:00:00:00:00:12", "02:00:00:00:00:21"],
                    &["02:00:00:00:00:31"],
                    &[]
                ),
                black_hole: vec![],
                paused: vec!["02:00:00:00:00:11".into(), "02:00:00:00:00:12".into(), "02:00:00:00:00:21".into()],
            }
        );
    }

    #[test]
    fn pausing_a_device_pauses_only_that_device() {
        let (mut state, devices) = activated_with_home_and_visitors();

        pause_device(&mut state, "1", true);

        let reach = reachability(&state, &devices, &[]);
        assert_eq!(reach.paused, vec!["02:00:00:00:00:11".to_string(), "02:00:00:00:00:12".to_string()]);
        assert_eq!(
            reach.groups,
            reachability(&activated_with_home_and_visitors().0, &devices, &[]).groups,
            "its group is untouched"
        );
    }

    #[test]
    fn resuming_restores_the_earlier_reachability() {
        let (mut state, devices) = activated_with_home_and_visitors();
        let before = reachability(&state, &devices, &[]);
        pause_group(&mut state, GroupId::visitors(), true);
        pause_device(&mut state, "2", true);
        assert_ne!(reachability(&state, &devices, &[]), before);

        pause_group(&mut state, GroupId::visitors(), false);
        pause_device(&mut state, "2", false);

        assert_eq!(reachability(&state, &devices, &[]), before);
    }

    #[test]
    fn a_device_paused_on_its_own_stays_paused_when_its_group_is_paused_and_resumed() {
        let (mut state, devices) = activated_with_home_and_visitors();
        pause_device(&mut state, "2", true);

        pause_group(&mut state, GroupId::home(), true);
        pause_group(&mut state, GroupId::home(), false);

        assert_eq!(reachability(&state, &devices, &[]).paused, vec!["02:00:00:00:00:21".to_string()]);
    }

    #[test]
    fn a_new_device_that_lands_in_a_paused_untrusted_is_paused_too() {
        let mut state = State { activated: true, ..State::default() };
        pause_group(&mut state, GroupId::untrusted(), true);

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[]);

        assert_eq!(reach.groups, groups(&[], &[], &["02:00:00:00:00:01"]));
        assert_eq!(reach.paused, vec!["02:00:00:00:00:01".to_string()]);
    }

    #[test]
    fn a_black_holed_device_is_only_black_holed_whatever_is_paused() {
        let mut state = State { activated: false, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        pause_device(&mut state, "1", true);
        pause_group(&mut state, GroupId::home(), true);
        let devices = [seen("1", &["02:00:00:00:00:01"])];
        assert_eq!(reachability(&state, &devices, &[]).paused, Vec::<String>::new(), "before Activate");

        state.activated = true;
        placed(&mut state, "1", GroupId::black_hole());
        pause_device(&mut state, "1", true);
        pause_group(&mut state, GroupId::black_hole(), true);

        let reach = reachability(&state, &devices, &[]);
        assert_eq!((reach.black_hole, reach.paused), (vec!["02:00:00:00:00:01".to_string()], vec![]));
    }

    // ---- switches and access points ----

    fn switch(id: &str, address: &str) -> SeenInfrastructure {
        SeenInfrastructure {
            id: crate::state::InfrastructureId(id.into()),
            kind: crate::state::InfrastructureKind::Switch,
            hardware_address: address.into(),
            ip_address: "192.0.2.21".into(),
            name: Some(format!("switch {id}")),
            model: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    fn switch_in(state: &mut State, id: &str, group: GroupId) {
        let intent = crate::state::InfrastructureIntent { name: format!("switch {id}"), group, trusted: false };
        state.infrastructure.insert(crate::state::InfrastructureId(id.into()), intent);
    }

    #[test]
    fn a_switch_or_access_point_is_in_its_own_access_group_before_activate_too_so_it_answers_the_appliance() {
        let mut state = State::default();
        switch_in(&mut state, "2", GroupId::home());
        // Item 1 is one nobody touched: in Untrusted.
        let switches = [switch("1", "02:00:00:00:00:21"), switch("2", "02:00:00:00:00:22")];

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &switches);

        assert_eq!(reach.groups, groups(&["02:00:00:00:00:22"], &[], &["02:00:00:00:00:21"]));
        assert_eq!(reach.black_hole, vec!["02:00:00:00:00:01".to_string()], "only the device, before Activate");
        state.activated = true;
        assert_eq!(
            reachability(&state, &[], &switches).groups,
            groups(&["02:00:00:00:00:22"], &[], &["02:00:00:00:00:21"])
        );
    }

    #[test]
    fn a_switch_or_access_point_in_the_black_hole_is_black_holed() {
        let mut state = State::default();
        switch_in(&mut state, "1", GroupId::black_hole());
        switch_in(&mut state, "2", GroupId("gone".into()));
        let switches = [switch("1", "02:00:00:00:00:21"), switch("2", "02:00:00:00:00:22")];

        let reach = reachability(&state, &[], &switches);

        assert_eq!(reach.groups, groups(&[], &[], &[]));
        assert_eq!(reach.black_hole, vec!["02:00:00:00:00:21".to_string(), "02:00:00:00:00:22".to_string()]);
    }

    #[test]
    fn from_activate_a_switch_or_access_point_is_paused_while_its_group_is() {
        let mut state = State::default();
        pause_group(&mut state, GroupId::untrusted(), true);
        let switches = [switch("1", "02:00:00:00:00:21")];
        assert_eq!(reachability(&state, &[], &switches).paused, Vec::<String>::new(), "before Activate");

        state.activated = true;

        let reach = reachability(&state, &[], &switches);
        assert_eq!(reach.groups, groups(&[], &[], &["02:00:00:00:00:21"]));
        assert_eq!(reach.paused, vec!["02:00:00:00:00:21".to_string()]);
    }
}
