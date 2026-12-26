//! Which subnet each device is served from, and whether its address has followed (#197).
//!
//! A device's group's rules apply at once, by its hardware address, whatever its address; the
//! address follows when the device next asks for one ([`crate::moves`]). Until then it holds an
//! address from another of the appliance's subnets: it is **moving**, which clients see on it
//! ([`moving`]), and once a full lease of that subnet (and [`FOLLOW_GRACE`]) has passed since it was
//! handed over, it didn't follow, which the core logs as a warning (#200: [`HandedOver`]). What is
//! observed is the device's latest lease, and the subnet the appliance serves it from now, as the DHCP
//! area hands it; when the hand-over was, the engine keeps in memory. Nothing of it is stored.

use std::{collections::BTreeMap, net::Ipv4Addr};

use jiff::{SignedDuration, Timestamp, Zoned};

use super::devices::placed_in;
use crate::{
    moves::{GROUP_LEASE_SECONDS, LAN_LEASE_SECONDS},
    observations::{Online, SeenDevice},
    resources::{Moment, Moving},
    state::{DeviceId, GroupId, LanSubnet, State},
};

/// How long after the end of its lease a device that is to move has to ask for an address and get
/// one: a DHCP exchange takes a few seconds (dnsmasq pings an address for three before it offers it).
pub const FOLLOW_GRACE: SignedDuration = SignedDuration::from_secs(30);

/// When each device that holds an address from another of the appliance's subnets than the one it
/// is served from began to wait for it to follow (#200): the hand-over that changed where it is
/// served from, or the latest renewal of its old address that the DHCP server granted after that,
/// whichever is later. A device can't follow before it is handed over, and its lease, however old,
/// lasts a full lease time from its latest renewal at most: so a full lease time and the grace after
/// this, it didn't follow. Not from its latest lease the core heard of: dnsmasq tells no renewal by
/// itself, and tells every lease again when it starts or reloads, which a hand-over does.
///
/// The engine keeps it in memory, as it keeps why each device moved, and notes each device at the
/// hand-over to the HAL. After a restart of the core nothing is known until the first hand-over,
/// which the engine takes for one, so the core warns late rather than falsely.
pub type HandedOver = BTreeMap<DeviceId, Timestamp>;

/// The subnet the appliance serves `seen` from now, as the DHCP area hands it ([`super::dhcp`]):
/// from Activate on, the subnet of the access group it is placed in, when that group has one; else
/// the LAN subnet, which is Home's on a box set up since #203 ([`lan_group`]), so a device placed in
/// Home before Activate is served from the same subnet after it. (The one device the recovery admits
/// is served from the LAN subnet while it lasts, which this leaves out: it lasts minutes, and only
/// after a power cycle.) `None` while the appliance has picked no subnet for it yet.
pub fn served_from(state: &State, seen: &SeenDevice) -> Option<LanSubnet> {
    if state.activated
        && let Some(subnet) = group_subnet(state, &placed_in(state, seen))
    {
        return Some(subnet);
    }
    state.lan
}

/// The subnet of access group `id`, if it has one.
pub fn group_subnet(state: &State, id: &GroupId) -> Option<LanSubnet> {
    state.groups.get(id).cloned().or_else(|| id.default_spec())?.subnet
}

/// The access group whose subnet is the LAN subnet: Home, on a box set up since #203, whose first
/// network is Home's ([`crate::group_addressing`]). `None` on a box activated before, where Home's
/// subnet is one of its own.
pub fn lan_group(state: &State) -> Option<GroupId> {
    let lan = state.lan?;
    state.group_ids().into_iter().find(|id| group_subnet(state, id) == Some(lan))
}

/// The access group whose subnet serves a newcomer: a device the core hasn't placed yet (one it
/// hasn't heard of, a switch or an access point nobody trusted yet), which the DHCP area lists in no
/// group ([`super::dhcp`]). From Activate on, Untrusted, where a new device lands, when it has a subnet
/// (#206): so a newcomer's very first address is in Untrusted's subnet, and never in Home's unless it
/// is placed in Home. Before Activate, none: the LAN subnet, which is Home's on a box set up since
/// #203, where every device found then is placed.
pub fn newcomers(state: &State) -> Option<GroupId> {
    let untrusted = GroupId::untrusted();
    (state.activated && group_subnet(state, &untrusted).is_some()).then_some(untrusted)
}

/// Where a newcomer is served from ([`newcomers`]), with the group that is: the LAN subnet, with
/// its group ([`lan_group`]), when no group serves newcomers.
pub fn newcomers_served(state: &State) -> Option<Served> {
    match newcomers(state) {
        Some(group) => group_subnet(state, &group).map(|subnet| Served { group: Some(group), subnet }),
        None => state.lan.map(|subnet| Served { group: lan_group(state), subnet }),
    }
}

/// Every subnet the appliance hands out addresses from, each with the access group it is (`None` for
/// the LAN subnet and the Infrastructure network's). The LAN subnet is listed once: as its group's
/// when it is one's ([`lan_group`]).
pub fn subnets(state: &State) -> Vec<(Option<GroupId>, LanSubnet)> {
    let groups = state.group_ids().into_iter().filter_map(|id| Some((Some(id.clone()), group_subnet(state, &id)?)));
    let lan = state.lan.filter(|_| lan_group(state).is_none());
    lan.map(|lan| (None, lan))
        .into_iter()
        .chain(groups)
        .chain(state.infrastructure_network.map(|network| (None, network.subnet)))
        .collect()
}

/// Whether `seen` holds an address from one of the appliance's subnets other than the one it is
/// served from now, and if so, which it is served from and how long a lease of the subnet it holds
/// an address from lasts: the LAN subnet's leases are the LAN's, whichever group it is ([`super::dhcp`]).
/// An address in none of the appliance's subnets wasn't handed out by it (one set by hand, or the
/// hardware simulator's on the loopback), so nothing can be said of it.
fn old(state: &State, seen: &SeenDevice) -> Option<(LanSubnet, Option<GroupId>, SignedDuration)> {
    let address: Ipv4Addr = seen.ip_address.as_deref()?.parse().ok()?;
    let to = served_from(state, seen)?;
    if to.contains(address) {
        return None;
    }
    let (group, subnet) = subnets(state).into_iter().find(|(_, subnet)| subnet.contains(address))?;
    let lease = match group {
        Some(_) if state.lan != Some(subnet) => GROUP_LEASE_SECONDS,
        _ => LAN_LEASE_SECONDS,
    };
    Some((to, group, SignedDuration::from_secs(lease.into())))
}

/// Whether `seen` holds an address from another of the appliance's subnets ([`old`]), and if so,
/// which it is served from and by when its address follows: a full lease of the subnet it holds an
/// address from, with [`FOLLOW_GRACE`], after it was handed over or last renewed its old address
/// (`handed`). Until the engine has noted that, which it does as it hands the HAL the areas (a
/// hand-over under way), it is a full lease from `now`, or from its latest lease when that is later:
/// so it is never overdue before it was handed over.
fn pending(
    state: &State,
    seen: &SeenDevice,
    handed: &HandedOver,
    now: Option<Timestamp>,
) -> Option<(LanSubnet, Option<GroupId>, Timestamp)> {
    let (to, from_group, lease) = old(state, seen)?;
    let since = match handed.get(&seen.id) {
        Some(since) => *since,
        None => now.map_or(seen.last_seen, |now| now.max(seen.last_seen)),
    };
    let by = since.checked_add(lease).ok()?.checked_add(FOLLOW_GRACE).ok()?;
    Some((to, from_group, by))
}

/// `seen` on its way to the subnet it is served from, while it is online (offline, there is nothing to
/// wait for: it asks when it is back), as clients see it at `now`, with when it was handed over
/// (`handed`): overdue once `by` has passed.
pub fn moving(
    state: &State,
    seen: &SeenDevice,
    online: &Online,
    handed: &HandedOver,
    now: Option<&Zoned>,
) -> Option<Moving> {
    if !seen.is_online(online) {
        return None;
    }
    let (to, from_group, by) = pending(state, seen, handed, now.map(Zoned::timestamp))?;
    Some(Moving {
        from_group,
        subnet: to.to_string(),
        router_address: to.address().to_string(),
        by: Moment(by.to_zoned(state.time_zone())),
        overdue: now.is_some_and(|now| now.timestamp() >= by),
    })
}

/// The next moment a device's address is due to have followed, after `now`, so that the core is
/// woken then and tells whether it did: the alarm ([`super::alarm`]). Offline devices count too,
/// since one may come online meanwhile; being woken for nothing changes nothing.
pub fn next_due(state: &State, seen: &[SeenDevice], handed: &HandedOver, now: Option<&Zoned>) -> Option<Timestamp> {
    let now = now?.timestamp();
    super::known_devices(state, seen)
        .iter()
        .filter_map(|seen| pending(state, seen, handed, Some(now)))
        .map(|(_, _, by)| by)
        .filter(|by| *by > now)
        .min()
}

/// Where a device is served from, by the access group whose subnet it is (`None` for the LAN subnet
/// when it is no group's): what the log compares from one hand-over to the next, to say why a
/// device's address is to change (#196).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub group: Option<GroupId>,
    pub subnet: LanSubnet,
}

/// Where the appliance serves `seen` from now ([`served_from`]), with the group that is: before
/// Activate the LAN subnet, which is Home's on a box set up since #203 ([`lan_group`]), so a device
/// that stays in Home is served from the same place after Activate.
pub fn served(state: &State, seen: &SeenDevice) -> Option<Served> {
    let group = placed_in(state, seen);
    match group_subnet(state, &group) {
        Some(subnet) if state.activated => Some(Served { group: Some(group), subnet }),
        _ => state.lan.map(|subnet| Served { group: lan_group(state), subnet }),
    }
}

/// Which of the appliance's subnets `address` is in, as the log names it: `the LAN subnet
/// 192.168.7.0/24`, `access group "Home"'s subnet 192.168.42.0/24` (Home's too when it is the LAN
/// subnet), `the Infrastructure network 192.168.99.0/24`, or `none of the appliance's subnets`.
pub fn subnet_words(state: &State, address: &str) -> String {
    let Ok(address) = address.parse::<Ipv4Addr>() else {
        return "none of the appliance's subnets".into();
    };
    let group = state
        .group_ids()
        .into_iter()
        .filter_map(|id| Some((group_subnet(state, &id)?, id)))
        .find(|(subnet, _)| subnet.contains(address));
    if let Some((subnet, id)) = group {
        return format!("{}'s subnet {subnet}", group_words(state, &id));
    }
    if let Some(lan) = state.lan.filter(|lan| lan.contains(address)) {
        return format!("the LAN subnet {lan}");
    }
    match state.infrastructure_network.filter(|n| n.subnet.contains(address)) {
        Some(network) => format!("the Infrastructure network {}", network.subnet),
        None => "none of the appliance's subnets".into(),
    }
}

/// Where a device is served from, as the log names it: `access group "Home"'s subnet
/// 192.168.42.0/24`, or `the LAN subnet 192.168.7.0/24`.
pub fn served_words(state: &State, served: &Served) -> String {
    match &served.group {
        Some(id) => format!("{}'s subnet {}", group_words(state, id), served.subnet),
        None => format!("the LAN subnet {}", served.subnet),
    }
}

/// An access group as the log names it: `access group "Home"`.
pub fn group_words(state: &State, id: &GroupId) -> String {
    let name = super::group(state, id, None).map_or_else(|| id.to_string(), |group| group.spec.name);
    format!("access group {name:?}")
}

/// The subnet `seen` is served from, when its address is from another of the appliance's subnets:
/// it holds an address it no longer has, until it asks again ([`moving`]).
pub fn holds_old(state: &State, seen: &SeenDevice) -> Option<LanSubnet> {
    old(state, seen).map(|(to, _, _)| to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{DeviceId, DeviceSpec, GroupSpec};

    const TABLET: &str = "02:00:00:00:00:01";
    const LEASED: &str = "2030-01-07T12:00:00Z";

    /// An activated appliance with its LAN on 192.168.7.0/24, Home on 192.168.42.0/24 and Visitors on
    /// 192.168.43.0/24, and the tablet in `group`.
    fn activated(group: GroupId) -> State {
        let mut state = State { activated: true, lan: Some(LanSubnet::slash_24(192, 168, 7)), ..State::default() };
        for (id, c) in [(GroupId::home(), 42), (GroupId::visitors(), 43)] {
            let spec = GroupSpec { subnet: Some(LanSubnet::slash_24(192, 168, c)), ..id.default_spec().unwrap() };
            state.groups.insert(id, spec);
        }
        state
            .devices
            .insert(DeviceId("1".into()), DeviceSpec { name: "tablet".into(), group, paused: false, icon: None });
        state
    }

    fn tablet(at: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId("1".into()),
            hardware_addresses: vec![TABLET.into()],
            ip_address: Some(at.into()),
            hostname: Some("tablet".into()),
            first_seen: LEASED.parse().unwrap(),
            first_leased: None,
            last_seen: LEASED.parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    fn online() -> Online {
        [TABLET.to_string()].into()
    }

    fn at(time: &str) -> Zoned {
        time.parse::<Timestamp>().unwrap().to_zoned(jiff::tz::TimeZone::UTC)
    }

    /// The tablet, handed over at `time`.
    fn handed_at(time: &str) -> HandedOver {
        [(DeviceId("1".into()), time.parse().unwrap())].into()
    }

    #[test]
    fn a_device_holding_a_lan_address_after_activate_is_moving_until_a_lan_lease_after_it_was_handed_over() {
        let state = activated(GroupId::home());
        let handed = handed_at("2030-01-07T12:00:00Z");

        let moving =
            moving(&state, &tablet("192.168.7.23"), &online(), &handed, Some(&at("2030-01-07T12:01:00Z"))).unwrap();

        assert_eq!(moving.from_group, None);
        assert_eq!((moving.subnet.as_str(), moving.router_address.as_str()), ("192.168.42.0/24", "192.168.42.1"));
        assert_eq!(moving.by.0.timestamp(), "2030-01-07T12:02:30Z".parse().unwrap(), "2 minutes and the grace");
        assert!(!moving.overdue);
        let late =
            super::moving(&state, &tablet("192.168.7.23"), &online(), &handed, Some(&at("2030-01-07T12:02:30Z")));
        assert!(late.unwrap().overdue, "a full lease after the hand-over it didn't follow");
    }

    #[test]
    fn a_device_whose_lease_began_long_before_it_was_handed_over_has_a_full_lease_from_the_hand_over() {
        let state = activated(GroupId::home());
        // Its lease, as the core heard of it, came at 12:00; it was handed over at 15:00.
        let handed = handed_at("2030-01-07T15:00:00Z");

        let moving =
            moving(&state, &tablet("192.168.7.23"), &online(), &handed, Some(&at("2030-01-07T15:00:00Z"))).unwrap();

        assert_eq!(moving.by.0.timestamp(), "2030-01-07T15:02:30Z".parse().unwrap());
        assert!(!moving.overdue, "it couldn't follow before it was handed over");
    }

    #[test]
    fn until_it_is_handed_over_a_device_has_a_full_lease_from_now_and_is_never_overdue() {
        let state = activated(GroupId::home());
        let now = at("2030-01-07T15:00:00Z");

        let moving = moving(&state, &tablet("192.168.7.23"), &online(), &HandedOver::new(), Some(&now)).unwrap();

        assert_eq!(moving.by.0.timestamp(), "2030-01-07T15:02:30Z".parse().unwrap());
        assert!(!moving.overdue);
        let without = super::moving(&state, &tablet("192.168.7.23"), &online(), &HandedOver::new(), None).unwrap();
        assert_eq!(without.by.0.timestamp(), "2030-01-07T12:02:30Z".parse().unwrap(), "from its latest lease");
        assert!(!without.overdue, "nobody can tell the time");
    }

    #[test]
    fn a_device_moved_from_one_group_to_another_has_its_group_lease_to_follow() {
        let state = activated(GroupId::visitors());

        let moving =
            moving(&state, &tablet("192.168.42.17"), &online(), &handed_at("2030-01-07T12:00:00Z"), None).unwrap();

        assert_eq!(moving.from_group, Some(GroupId::home()));
        assert_eq!(moving.subnet, "192.168.43.0/24");
        assert_eq!(moving.by.0.timestamp(), "2030-01-07T12:04:30Z".parse().unwrap(), "4 minutes and the grace");
    }

    #[test]
    fn a_device_in_its_subnet_offline_or_on_an_address_the_appliance_didnt_hand_out_isnt_moving() {
        let state = activated(GroupId::home());
        let handed = handed_at("2030-01-07T12:00:00Z");

        assert_eq!(moving(&state, &tablet("192.168.42.17"), &online(), &handed, None), None, "it followed");
        assert_eq!(moving(&state, &tablet("192.168.7.23"), &Online::new(), &handed, None), None, "offline");
        assert_eq!(moving(&state, &tablet("127.0.2.100"), &online(), &handed, None), None, "in none of its subnets");
        let before = State { activated: false, ..state };
        assert_eq!(
            moving(&before, &tablet("192.168.7.23"), &online(), &handed, None),
            None,
            "on the LAN before Activate"
        );
    }

    #[test]
    fn the_core_is_woken_when_the_next_address_is_due_to_have_followed() {
        let state = activated(GroupId::home());
        let seen = [tablet("192.168.7.23")];
        let handed = handed_at("2030-01-07T13:00:00Z");

        assert_eq!(
            next_due(&state, &seen, &handed, Some(&at("2030-01-07T13:01:00Z"))),
            Some("2030-01-07T13:02:30Z".parse().unwrap())
        );
        assert_eq!(next_due(&state, &seen, &handed, Some(&at("2030-01-07T13:03:00Z"))), None, "it is past");
        let followed = [tablet("192.168.42.17")];
        assert_eq!(next_due(&state, &followed, &handed, Some(&at("2030-01-07T13:01:00Z"))), None);
    }
}
