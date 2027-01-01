use jiff::Zoned;

use super::HandedOver;
use crate::{
    observations::{Online, SeenDevice},
    resources::{AttachmentPoint, Device, DeviceStatus, Group, Separation},
    state::{DeviceSpec, GroupId, State},
    wiring::Wiring,
};

/// A device as clients see it: its spec (see [`spec`]), and what was observed: it is online while
/// the HAL sees any of its hardware addresses on the network (`online`), and it is where `wiring`
/// has it, with the Wi-Fi signal its access point told while it is online, and whether its address
/// is on its way to the subnet it is served from, as at `now`, by when it was handed over there
/// (`handed`; #197, #200).
pub fn device(
    state: &State,
    seen: &SeenDevice,
    online: &Online,
    wiring: &Wiring,
    handed: &HandedOver,
    now: Option<&Zoned>,
) -> Device {
    describe(state, seen, online, wiring, handed, now, &super::groups(state, None))
}

fn describe(
    state: &State,
    seen: &SeenDevice,
    online: &Online,
    wiring: &Wiring,
    handed: &HandedOver,
    now: Option<&Zoned>,
    groups: &[Group],
) -> Device {
    let attachment = wiring.attachments.get(&seen.id);
    let spec = spec(state, seen);
    let online_now = seen.is_online(online);
    let shown = online_now || spec.group != GroupId::untrusted();
    let lockout = Some(crate::rules::lockouts(groups, &spec));
    Device {
        id: seen.id.clone(),
        spec,
        status: DeviceStatus {
            online: online_now,
            shown,
            lockout,
            hardware_addresses: seen.hardware_addresses.clone(),
            ip_address: seen.ip_address.clone(),
            hostname: seen.hostname.clone(),
            first_seen: seen.first_seen,
            last_seen: seen.last_seen,
            // Whose device it is depends on who asks: the API marks it for each caller.
            this_device: false,
            attachment_point: attachment.map(|a| a.point.clone()),
            attachment_points: wiring
                .attachment_points(&seen.id)
                .map(|a| AttachmentPoint {
                    at: a.point.clone(),
                    separation: a.separation,
                    link_speed_mbps: a.link_speed_mbps,
                    signal_dbm: a.signal_dbm.filter(|_| online_now),
                    unknown: a.unknown,
                })
                .collect(),
            // The weakest of its places: another group's device can reach it there (#256).
            separation: wiring.attachment_points(&seen.id).map(|a| a.separation).reduce(|weakest, s| match s {
                Separation::Weak => s,
                Separation::Strong => weakest,
            }),
            link_speed_mbps: attachment.and_then(|a| a.link_speed_mbps),
            signal_dbm: attachment.and_then(|a| a.signal_dbm).filter(|_| online_now),
            moving: super::addresses::moving(state, seen, online, handed, now),
            likely_os: seen.likely_os(),
            likely_kind: seen.told.announced_kind,
            dhcp_server: false,
            old_ip: false,
        },
    }
}

/// A device's spec: the one someone set, or else the default one: in Home before Activate, as every
/// device found during setup is (#203), and in Untrusted from Activate on; named after the name it
/// announces for itself on the network (#506), or else the one it gave the DHCP server, or after the end of
/// its hardware address when it gave none. With an address
/// reserved for it (#496) it is in the group whose subnet that is in, under the name given with it. A
/// device merged
/// into another has the other's (#287), since it is part of that machine.
pub fn spec(state: &State, seen: &SeenDevice) -> DeviceSpec {
    let id = super::machine(state, &seen.id);
    state.devices.get(id).cloned().unwrap_or_else(|| default_spec(state, seen))
}

/// Which of two devices the appliance knew first: the one first seen earlier, or with the same
/// time, the one with the lower id. When the owner says two devices are one machine, this one keeps
/// what was set for it (#287).
pub fn knew_first<'a>(a: &'a SeenDevice, b: &'a SeenDevice) -> &'a SeenDevice {
    let order = |s: &SeenDevice| (s.first_seen, s.id.0.parse::<u64>().unwrap_or(u64::MAX), s.id.0.clone());
    if order(b) < order(a) { b } else { a }
}

/// `state`, not activated yet, as Activate leaves its devices: each of `seen` that nobody placed is
/// placed in Home, where it was found (#203), under the name it shows, since from Activate on a
/// device nobody placed is in Untrusted. A device someone placed keeps its group, and a forgotten
/// one stays forgotten. So the devices found during setup stay in Home, served from the subnet they
/// were served from, and only one the owner placed in another group moves at Activate.
pub fn kept_where_found(mut state: State, seen: &[SeenDevice]) -> State {
    for seen in super::known_devices(&state, seen).iter() {
        if !state.devices.contains_key(&seen.id) {
            let spec = default_spec(&state, seen);
            state.devices.insert(seen.id.clone(), spec);
        }
    }
    state
}

/// The access group the HAL is to treat a device as in. From Activate on it is the device's own: the
/// one someone placed it in, or Untrusted (the Black hole and a group that doesn't exist route
/// nobody, so the device is black-holed). Until Activate every device is in the setup group
/// ([`GroupId::setup`]), whatever its own group says, but the device driving setup once the admin
/// password is saved: that one is in Home, since the claim gives it Home's access, the internet and
/// the management, until Activate routes it as its group says. Every area that depends on a
/// device's group places it by this, so they all agree.
pub(super) fn placed_in(state: &State, seen: &SeenDevice) -> GroupId {
    if state.activated {
        return spec(state, seen).group;
    }
    if state.password_saved() && state.driving_setup.as_ref() == Some(&seen.id) {
        GroupId::home()
    } else {
        GroupId::setup()
    }
}

fn default_spec(state: &State, seen: &SeenDevice) -> DeviceSpec {
    let reserved = super::reserved_for(state, seen).filter(|_| state.activated);
    let reserved_as = reserved.and_then(|reserved| reserved.name.as_ref());
    let given = [reserved_as, seen.told.announced_name.as_ref(), seen.hostname.as_ref()];
    let name = match given.into_iter().flatten().map(|name| name.trim()).find(|name| !name.is_empty()) {
        Some(name) => name.to_string(),
        _ => {
            let address = seen.hardware_addresses.first().map(String::as_str).unwrap_or("");
            let tail = address.get(address.len().saturating_sub(5)..).unwrap_or(address);
            format!("Device {tail}")
        }
    };
    let group = match reserved.and_then(|reserved| super::group_at(state, reserved.ip_address)) {
        Some(group) => group,
        None if state.activated => GroupId::untrusted(),
        None => GroupId::home(),
    };
    DeviceSpec { name, group, paused: false, icon: None }
}

/// Every device, in the order they were first seen.
pub fn devices(
    state: &State,
    seen: &[SeenDevice],
    online: &Online,
    wiring: &Wiring,
    handed: &HandedOver,
    now: Option<&Zoned>,
) -> Vec<Device> {
    let seen = super::known_devices(state, seen);
    let groups = super::groups(state, None);
    seen.iter().map(|s| describe(state, s, online, wiring, handed, now, &groups)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DeviceId;

    fn seen(id: &str, hostname: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![format!("02:00:00:00:4f:2{id}")],
            ip_address: Some(format!("192.0.2.1{id}")),
            hostname: (!hostname.is_empty()).then(|| hostname.into()),
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-02T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    #[test]
    fn a_device_nobody_touched_has_the_default_spec_and_what_was_observed() {
        let d = device(
            &State::default(),
            &seen("1", "tablet"),
            &Online::new(),
            &Wiring::default(),
            &HandedOver::new(),
            None,
        );

        assert_eq!(d.id, DeviceId("1".into()));
        assert_eq!(
            d.spec,
            DeviceSpec { name: "tablet".into(), group: GroupId::home(), paused: false, icon: None },
            "found in setup"
        );
        assert_eq!(d.status.hardware_addresses, vec!["02:00:00:00:4f:21".to_string()]);
        assert_eq!(d.status.ip_address.as_deref(), Some("192.0.2.11"));
        assert_eq!(d.status.first_seen, "2030-01-01T00:00:00Z".parse().unwrap());
        assert_eq!(d.status.last_seen, "2030-01-02T00:00:00Z".parse().unwrap());
    }

    #[test]
    fn a_device_nobody_placed_is_in_home_before_activate_and_in_untrusted_from_activate_on() {
        let tablet = seen("1", "tablet");
        let activated = State { activated: true, ..State::default() };

        assert_eq!(spec(&State::default(), &tablet).group, GroupId::home());
        assert_eq!(spec(&activated, &tablet).group, GroupId::untrusted());
    }

    #[test]
    fn activate_keeps_each_device_found_during_setup_where_it_is_and_one_found_after_lands_in_untrusted() {
        let mut state = State::default();
        let visitors = DeviceSpec { name: "Guest phone".into(), group: GroupId::visitors(), paused: false, icon: None };
        state.devices.insert(DeviceId("2".into()), visitors.clone());
        let found = [seen("1", "tablet"), seen("2", "phone")];

        let kept = State { activated: true, ..kept_where_found(state, &found) };

        assert_eq!(
            kept.devices[&DeviceId("1".into())],
            DeviceSpec { name: "tablet".into(), group: GroupId::home(), paused: false, icon: None }
        );
        assert_eq!(kept.devices[&DeviceId("2".into())], visitors, "placed on the Devices step");
        assert_eq!(spec(&kept, &seen("9", "laptop")).group, GroupId::untrusted(), "found after Activate");
    }

    #[test]
    fn a_device_is_named_after_what_it_announces_before_its_hostname_until_it_is_placed() {
        let announces = |name: &str, hostname: &str| SeenDevice {
            told: crate::observations::Told { announced_name: Some(name.into()), ..Default::default() },
            ..seen("1", hostname)
        };
        let named = |name: &str| DeviceSpec { name: name.into(), group: GroupId::home(), paused: false, icon: None };
        let given = State {
            devices: [(DeviceId("1".into()), named("Grandma's TV"))].into(),
            activated: true,
            ..State::default()
        };

        assert_eq!(spec(&State::default(), &announces("Living Room", "tv-1")).name, "Living Room");
        assert_eq!(spec(&State::default(), &announces("Living Room", "")).name, "Living Room");
        assert_eq!(spec(&State::default(), &announces(" ", "tv-1")).name, "tv-1");
        assert_eq!(spec(&given, &announces("Living Room", "tv-1")), named("Grandma's TV"), "the owner named it");
    }

    #[test]
    fn a_device_that_gave_no_hostname_is_named_after_the_end_of_its_hardware_address() {
        assert_eq!(
            device(&State::default(), &seen("1", ""), &Online::new(), &Wiring::default(), &HandedOver::new(), None)
                .spec
                .name,
            "Device 4f:21"
        );
        assert_eq!(
            device(&State::default(), &seen("1", "  "), &Online::new(), &Wiring::default(), &HandedOver::new(), None)
                .spec
                .name,
            "Device 4f:21"
        );
    }

    #[test]
    fn a_device_someone_set_something_for_has_that_spec() {
        let mut state = State::default();
        let named =
            DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted(), paused: false, icon: None };
        state.devices.insert(DeviceId("1".into()), named.clone());

        assert_eq!(spec(&state, &seen("1", "tablet")), named);
    }

    #[test]
    fn a_device_is_online_while_the_hal_sees_any_of_its_hardware_addresses() {
        let online: Online = ["02:00:00:00:4f:21".to_string()].into();

        assert!(
            device(&State::default(), &seen("1", "tablet"), &online, &Wiring::default(), &HandedOver::new(), None)
                .status
                .online
        );
        assert!(
            !device(&State::default(), &seen("2", "laptop"), &online, &Wiring::default(), &HandedOver::new(), None)
                .status
                .online
        );
        assert!(
            !device(
                &State::default(),
                &seen("1", "tablet"),
                &Online::new(),
                &Wiring::default(),
                &HandedOver::new(),
                None
            )
            .status
            .online
        );
    }

    #[test]
    fn only_an_offline_device_in_untrusted_is_hidden() {
        let tablet = seen("1", "tablet");
        let mut state = State::default();
        for group in GroupId::built_in() {
            state.devices.insert(tablet.id.clone(), DeviceSpec { group: group.clone(), ..spec(&state, &tablet) });
            let shown = |online: &Online| {
                device(&state, &tablet, online, &Wiring::default(), &HandedOver::new(), None).status.shown
            };
            assert_eq!(shown(&Online::new()), group != GroupId::untrusted());
            assert!(shown(&tablet.hardware_addresses.iter().cloned().collect()));
        }
    }

    #[test]
    fn a_device_in_several_places_lists_each_and_has_the_weakest_separation() {
        use crate::{
            resources::ItemPort,
            state::InfrastructureId,
            wiring::{Attachment, appliance},
        };
        let laptop = seen("1", "laptop");
        let on_wifi = ItemPort { item: InfrastructureId("3".into()), port: None };
        let on_port = ItemPort { item: appliance(), port: Some(2) };
        let place = |point: &ItemPort, separation, link_speed_mbps, signal_dbm| Attachment {
            point: point.clone(),
            separation,
            link_speed_mbps,
            signal_dbm,
            hardware_addresses: vec![],
            unknown: false,
        };
        let mut wiring = Wiring::default();
        wiring.attachments.insert(laptop.id.clone(), place(&on_port, Separation::Strong, Some(1000), None));
        wiring.elsewhere.insert(laptop.id.clone(), vec![place(&on_wifi, Separation::Weak, None, Some(-60))]);
        let online: Online = laptop.hardware_addresses.iter().cloned().collect();
        let status =
            |online: &Online| device(&State::default(), &laptop, online, &wiring, &HandedOver::new(), None).status;

        let now = status(&online);
        assert_eq!(now.attachment_point, Some(on_port.clone()), "where its newest address is");
        assert_eq!((now.link_speed_mbps, now.signal_dbm), (Some(1000), None), "there");
        assert_eq!(
            now.attachment_points,
            [
                AttachmentPoint {
                    at: on_port,
                    separation: Separation::Strong,
                    link_speed_mbps: Some(1000),
                    signal_dbm: None,
                    unknown: false,
                },
                AttachmentPoint {
                    at: on_wifi,
                    separation: Separation::Weak,
                    link_speed_mbps: None,
                    signal_dbm: Some(-60),
                    unknown: false,
                },
            ]
        );
        assert_eq!(now.separation, Some(Separation::Weak), "another group's device can reach it on the Wi-Fi");
        assert_eq!(status(&Online::new()).attachment_points[1].signal_dbm, None, "offline");
    }
}
