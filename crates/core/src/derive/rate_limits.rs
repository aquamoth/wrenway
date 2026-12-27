use wrenway_hal::{GroupRateLimit, RateLimits};

use super::devices::placed_in;
use crate::{
    observations::{SeenDevice, SeenInfrastructure},
    state::State,
};

/// The rate limits area: every access group whose devices are limited, with its limit and who is in
/// it: Untrusted, throttled both ways ([`crate::state::GroupId::rate_limit`]), and each group whose
/// downloads or uploads the owner limited ([`crate::state::GroupSpec::download_limit_kbps`], #472, and
/// [`crate::state::GroupSpec::upload_limit_kbps`], #454).
///
/// Devices, switches and access points are placed as the reachability area places them (see
/// `placed_in`): until Activate every one is in the setup group but the device driving setup, which
/// is in Home, and the trusted switches and access points, in the Infrastructure network, so nobody
/// is throttled; from Activate on, each device is in its access group, and one moved out of Untrusted
/// is no longer throttled, and a switch or an access point nobody trusted yet is throttled with
/// Untrusted, until it is trusted (#179).
pub fn rate_limits(state: &State, seen: &[SeenDevice], infrastructure: &[SeenInfrastructure]) -> RateLimits {
    let (seen, infrastructure) =
        (super::known_devices(state, seen), super::known_infrastructure(state, infrastructure));
    let (seen, infrastructure) = (seen.as_ref(), infrastructure.as_ref());
    let mut groups: Vec<GroupRateLimit> = state
        .group_ids()
        .into_iter()
        .filter_map(|id| {
            let (download_kbps, upload_kbps) = match id.rate_limit() {
                Some(limit) => (Some(limit.download_kbps), Some(limit.upload_kbps)),
                None => {
                    let spec = state.groups.get(&id)?;
                    (spec.download_limit_kbps, spec.upload_limit_kbps)
                }
            };
            if download_kbps.is_none() && upload_kbps.is_none() {
                return None;
            }
            Some(GroupRateLimit { devices: vec![], download_kbps, upload_kbps, id: id.0 })
        })
        .collect();
    for seen in seen {
        let group = placed_in(state, seen);
        if let Some(limited) = groups.iter_mut().find(|limited| limited.id == group.0) {
            limited.devices.extend(seen.hardware_addresses.iter().cloned());
        }
    }
    for item in infrastructure {
        let group = super::infrastructure::placed_in(state, item);
        if let Some(limited) = groups.iter_mut().find(|limited| limited.id == group.0) {
            limited.devices.push(item.hardware_address.clone());
        }
    }
    for limited in &mut groups {
        limited.devices.sort();
        limited.devices.dedup();
    }
    RateLimits { groups }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{DeviceId, DeviceSpec, GroupId};

    fn seen(id: &str, addresses: &[&str]) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    fn placed(state: &mut State, id: &str, group: GroupId) {
        state
            .devices
            .insert(DeviceId(id.into()), DeviceSpec { name: format!("device {id}"), group, paused: false, icon: None });
    }

    /// The rate limits area with only Untrusted throttled, to a megabit each way, with these devices.
    fn untrusted(devices: &[&str]) -> RateLimits {
        RateLimits {
            groups: vec![GroupRateLimit {
                id: "untrusted".into(),
                devices: devices.iter().map(|d| d.to_string()).collect(),
                download_kbps: Some(1000),
                upload_kbps: Some(1000),
            }],
        }
    }

    #[test]
    fn a_group_the_owner_limited_is_listed_with_its_devices_and_only_the_limits_it_has() {
        let mut state = State { activated: true, ..State::default() };
        let things = GroupId::own(1);
        let spec = crate::state::GroupSpec {
            name: "Things".into(),
            download_limit_kbps: Some(20_000),
            upload_limit_kbps: Some(5000),
            ..GroupId::visitors().default_spec().unwrap()
        };
        state.groups.insert(things.clone(), spec);
        placed(&mut state, "1", things.clone());
        placed(&mut state, "2", GroupId::home());
        let devices = [seen("1", &["02:00:00:00:00:01"]), seen("2", &["02:00:00:00:00:02"])];
        let limited = |download_kbps, upload_kbps| GroupRateLimit {
            id: "1".into(),
            devices: vec!["02:00:00:00:00:01".into()],
            download_kbps,
            upload_kbps,
        };

        let first = rate_limits(&state, &devices, &[]);
        let mut changed = |download, upload| {
            let spec = state.groups.get_mut(&things).unwrap();
            (spec.download_limit_kbps, spec.upload_limit_kbps) = (download, upload);
            rate_limits(&state, &devices, &[])
        };
        let up_alone = changed(None, Some(300));
        let down_alone = changed(Some(300), None);
        let removed = changed(None, None);

        assert_eq!(first.groups, [vec![limited(Some(20_000), Some(5000))], untrusted(&[]).groups].concat());
        assert_eq!(up_alone.groups[0], limited(None, Some(300)));
        assert_eq!(down_alone.groups[0], limited(Some(300), None));
        assert_eq!(removed, untrusted(&[]));
    }

    #[test]
    fn with_no_devices_untrusted_is_throttled_with_nobody_in_it() {
        assert_eq!(rate_limits(&State::default(), &[], &[]), untrusted(&[]));
    }

    #[test]
    fn before_activate_nobody_is_throttled_since_every_device_is_in_the_setup_group_but_the_one_driving_setup_in_home()
    {
        // Device 3 drives setup, though someone placed it in Untrusted: until Activate it is in Home.
        let mut state = State { driving_setup: Some(DeviceId("3".into())), ..State::default() };
        placed(&mut state, "1", GroupId::untrusted());
        placed(&mut state, "3", GroupId::untrusted());
        // Device 2 is one nobody touched: in Untrusted.
        let devices =
            [seen("1", &["02:00:00:00:00:01"]), seen("2", &["02:00:00:00:00:02"]), seen("3", &["02:00:00:00:00:03"])];

        assert_eq!(rate_limits(&state, &devices, &[]), untrusted(&[]));
    }

    #[test]
    fn after_activate_every_address_of_each_device_in_untrusted_is_throttled_and_no_other_device_is() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::untrusted());
        placed(&mut state, "2", GroupId::home());
        placed(&mut state, "3", GroupId::visitors());
        placed(&mut state, "4", GroupId::black_hole());
        placed(&mut state, "5", GroupId("gone".into()));
        // Device 6 is one nobody touched: in Untrusted, where every new device lands.
        let devices = [
            seen("1", &["02:00:00:00:00:12", "02:00:00:00:00:11"]),
            seen("2", &["02:00:00:00:00:21"]),
            seen("3", &["02:00:00:00:00:31"]),
            seen("4", &["02:00:00:00:00:41"]),
            seen("5", &["02:00:00:00:00:51"]),
            seen("6", &["02:00:00:00:00:61"]),
        ];

        assert_eq!(
            rate_limits(&state, &devices, &[]),
            untrusted(&["02:00:00:00:00:11", "02:00:00:00:00:12", "02:00:00:00:00:61"])
        );
    }

    #[test]
    fn a_device_moved_out_of_untrusted_is_no_longer_throttled_and_one_moved_back_is_again() {
        let mut state = State { activated: true, ..State::default() };
        let devices = [seen("1", &["02:00:00:00:00:01"])];
        assert_eq!(rate_limits(&state, &devices, &[]), untrusted(&["02:00:00:00:00:01"]));

        placed(&mut state, "1", GroupId::home());
        assert_eq!(rate_limits(&state, &devices, &[]), untrusted(&[]));

        placed(&mut state, "1", GroupId::untrusted());
        assert_eq!(rate_limits(&state, &devices, &[]), untrusted(&["02:00:00:00:00:01"]));
    }

    #[test]
    fn a_switch_or_access_point_nobody_trusted_is_throttled_from_activate_on_and_one_trusted_or_black_holed_is_not() {
        let access_point = SeenInfrastructure {
            id: crate::state::InfrastructureId("1".into()),
            kind: crate::state::InfrastructureKind::AccessPoint,
            hardware_address: "02:00:00:00:00:21".into(),
            ip_address: Some("192.0.2.21".into()),
            name: None,
            model: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            radius_asked: None,
            connected_unasked: None,
            // Reached over Wi-Fi, so trusted only as the owner says (#203).
            over_wifi: true,
            found_after_activate: false,
        };
        let mut state = State::default();
        let before = rate_limits(&state, &[], std::slice::from_ref(&access_point));
        assert_eq!(before, untrusted(&[]), "in the setup group before Activate, which isn't throttled");

        state.activated = true;
        assert_eq!(rate_limits(&state, &[], std::slice::from_ref(&access_point)), untrusted(&["02:00:00:00:00:21"]));

        let trusted = crate::state::InfrastructureIntent {
            name: "attic".into(),
            black_hole: false,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(access_point.id.clone(), trusted);
        assert_eq!(rate_limits(&state, &[], std::slice::from_ref(&access_point)), untrusted(&[]), "Infrastructure");

        let intent = crate::state::InfrastructureIntent {
            name: "attic".into(),
            black_hole: true,
            trusted: false,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(access_point.id.clone(), intent);
        assert_eq!(rate_limits(&state, &[], &[access_point]), untrusted(&[]));
    }
}
