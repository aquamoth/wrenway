use wrenway_hal::{AccessGroup, Reachability};

use super::devices::spec;
use crate::{
    observations::SeenDevice,
    state::{GroupId, State},
};

/// The reachability area: every built-in group that routes (all but the Black hole), with its rules
/// (see [`GroupId::reach`]), and who is in it.
///
/// Until Activate nothing is routed, so every device the appliance has seen is black-holed: its
/// traffic is logged and dropped. From Activate on, each device is in its access group: the one
/// someone placed it in, or Untrusted. A device in the Black hole, or in a group that doesn't
/// exist, stays black-holed.
pub fn reachability(state: &State, seen: &[SeenDevice]) -> Reachability {
    let mut groups: Vec<AccessGroup> = GroupId::built_in()
        .into_iter()
        .filter_map(|id| {
            let reach = id.reach()?;
            Some(AccessGroup {
                devices: vec![],
                reaches: reach.groups.into_iter().map(|g| g.0).collect(),
                internet: reach.internet,
                management: reach.management,
                id: id.0,
            })
        })
        .collect();
    let mut black_hole = Vec::new();
    for seen in seen {
        let group = state.activated.then(|| spec(state, seen).group);
        let members = match group.and_then(|g| groups.iter_mut().find(|routed| routed.id == g.0)) {
            Some(routed) => &mut routed.devices,
            None => &mut black_hole,
        };
        members.extend(seen.hardware_addresses.iter().cloned());
    }
    for members in groups.iter_mut().map(|g| &mut g.devices).chain([&mut black_hole]) {
        members.sort();
        members.dedup();
    }
    Reachability { groups, black_hole }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::AccessGroup;

    use super::*;
    use crate::state::{DeviceId, DeviceSpec, GroupId};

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

    fn placed(state: &mut State, id: &str, group: GroupId) {
        state.devices.insert(DeviceId(id.into()), DeviceSpec { name: format!("device {id}"), group });
    }

    #[test]
    fn with_no_devices_every_group_is_listed_with_its_rules_and_nobody_in_it() {
        assert_eq!(
            reachability(&State::default(), &[]),
            Reachability { groups: groups(&[], &[], &[]), black_hole: vec![] }
        );
    }

    #[test]
    fn before_activate_every_address_of_every_device_is_black_holed_whatever_its_group() {
        let mut state = State::default();
        placed(&mut state, "1", GroupId::home());
        let devices = [seen("1", &["02:00:00:00:00:02"]), seen("2", &["02:00:00:00:00:01", "02:00:00:00:00:03"])];

        assert_eq!(
            reachability(&state, &devices),
            Reachability {
                groups: groups(&[], &[], &[]),
                black_hole: vec!["02:00:00:00:00:01".into(), "02:00:00:00:00:02".into(), "02:00:00:00:00:03".into()],
            }
        );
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
            reachability(&state, &devices),
            Reachability {
                groups: groups(
                    &["02:00:00:00:00:11", "02:00:00:00:00:12"],
                    &["02:00:00:00:00:21"],
                    &["02:00:00:00:00:41"]
                ),
                black_hole: vec!["02:00:00:00:00:31".into()],
            }
        );
    }

    #[test]
    fn after_activate_a_device_in_a_group_that_does_not_exist_is_black_holed() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId("gone".into()));

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])]);

        assert_eq!(reach.black_hole, vec!["02:00:00:00:00:01".to_string()]);
        assert_eq!(reach.groups, groups(&[], &[], &[]));
    }
}
