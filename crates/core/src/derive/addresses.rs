//! Which subnet each device is served from, and whether its address has followed (#197).
//!
//! A device's group's rules apply at once, by its hardware address, whatever its address; the
//! address follows when the device next asks for one ([`crate::moves`]). Until then it holds an
//! address from another of the appliance's subnets: it is **moving**, which clients see on it
//! ([`moving`]), and past the end of the lease it holds it didn't follow, which the core logs as a
//! warning. Everything here is observed: the device's latest lease and when it came, and the subnet
//! the appliance serves it from now, as the DHCP area hands it. Nothing of it is stored.

use std::net::Ipv4Addr;

use jiff::{SignedDuration, Timestamp, Zoned};

use super::devices::placed_in;
use crate::{
    moves::{GROUP_LEASE_SECONDS, LAN_LEASE_SECONDS},
    observations::{Online, SeenDevice},
    resources::{Moment, Moving},
    state::{GroupId, LanSubnet, State},
};

/// How long after the end of its lease a device that is to move has to ask for an address and get
/// one: a DHCP exchange takes a few seconds (dnsmasq pings an address for three before it offers it).
pub const FOLLOW_GRACE: SignedDuration = SignedDuration::from_secs(30);

/// The subnet the appliance serves `seen` from now, as the DHCP area hands it ([`super::dhcp`]):
/// from Activate on, the subnet of the access group it is placed in, when that group has one; else
/// the LAN subnet. (The one device the recovery admits is served from the LAN subnet while it lasts,
/// which this leaves out: it lasts minutes, and only after a power cycle.) `None` while the appliance
/// has picked no subnet for it yet.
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

/// Every subnet the appliance hands out addresses from, each with the access group it is (`None` for
/// the LAN subnet and the Infrastructure network's).
pub fn subnets(state: &State) -> Vec<(Option<GroupId>, LanSubnet)> {
    let groups = state.group_ids().into_iter().filter_map(|id| Some((Some(id.clone()), group_subnet(state, &id)?)));
    state
        .lan
        .map(|lan| (None, lan))
        .into_iter()
        .chain(groups)
        .chain(state.infrastructure_network.map(|network| (None, network.subnet)))
        .collect()
}

/// Whether `seen` holds an address from one of the appliance's subnets other than the one it is
/// served from now, and if so, which it is served from and by when its address follows: the end of
/// the lease it holds (its latest lease, `last_seen`, plus that subnet's lease time), with
/// [`FOLLOW_GRACE`]. An address in none of the appliance's subnets wasn't handed out by it (one set
/// by hand, or the hardware simulator's on the loopback), so nothing can be said of it.
fn pending(state: &State, seen: &SeenDevice) -> Option<(LanSubnet, Timestamp)> {
    let address: Ipv4Addr = seen.ip_address.as_deref()?.parse().ok()?;
    let to = served_from(state, seen)?;
    if to.contains(address) {
        return None;
    }
    let (group, _) = subnets(state).into_iter().find(|(_, subnet)| subnet.contains(address))?;
    let lease = if group.is_some() { GROUP_LEASE_SECONDS } else { LAN_LEASE_SECONDS };
    let by =
        seen.last_seen.checked_add(SignedDuration::from_secs(lease.into())).ok()?.checked_add(FOLLOW_GRACE).ok()?;
    Some((to, by))
}

/// `seen` on its way to the subnet it is served from, while it is online (offline, there is nothing to
/// wait for: it asks when it is back), as clients see it at `now`: overdue once `by` has passed.
pub fn moving(state: &State, seen: &SeenDevice, online: &Online, now: Option<&Zoned>) -> Option<Moving> {
    if !seen.is_online(online) {
        return None;
    }
    let (to, by) = pending(state, seen)?;
    Some(Moving {
        subnet: to.to_string(),
        router_address: to.address().to_string(),
        by: Moment(by.to_zoned(state.time_zone())),
        overdue: now.is_some_and(|now| now.timestamp() >= by),
    })
}

/// The next moment a device's address is due to have followed, after `now`, so that the core is
/// woken then and tells whether it did: the alarm ([`super::alarm`]). Offline devices count too,
/// since one may come online meanwhile; being woken for nothing changes nothing.
pub fn next_due(state: &State, seen: &[SeenDevice], now: Option<&Zoned>) -> Option<Timestamp> {
    let now = now?.timestamp();
    super::known_devices(state, seen)
        .iter()
        .filter_map(|seen| pending(state, seen))
        .map(|(_, by)| by)
        .filter(|by| *by > now)
        .min()
}

/// Where a device is served from, by the access group whose subnet it is (`None` for the LAN subnet):
/// what the log compares from one hand-over to the next, to say why a device's address is to change
/// (#196).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub group: Option<GroupId>,
    pub subnet: LanSubnet,
}

/// Where the appliance serves `seen` from now ([`served_from`]), with the group that is.
pub fn served(state: &State, seen: &SeenDevice) -> Option<Served> {
    let group = placed_in(state, seen);
    match group_subnet(state, &group) {
        Some(subnet) if state.activated => Some(Served { group: Some(group), subnet }),
        _ => state.lan.map(|subnet| Served { group: None, subnet }),
    }
}

/// Which of the appliance's subnets `address` is in, as the log names it: `the LAN subnet
/// 192.168.7.0/24`, `access group "Home"'s subnet 192.168.42.0/24`, `the Infrastructure network
/// 192.168.99.0/24`, or `none of the appliance's subnets`.
pub fn subnet_words(state: &State, address: &str) -> String {
    let Ok(address) = address.parse::<Ipv4Addr>() else {
        return "none of the appliance's subnets".into();
    };
    if let Some(lan) = state.lan.filter(|lan| lan.contains(address)) {
        return format!("the LAN subnet {lan}");
    }
    let group = state
        .group_ids()
        .into_iter()
        .filter_map(|id| Some((group_subnet(state, &id)?, id)))
        .find(|(subnet, _)| subnet.contains(address));
    if let Some((subnet, id)) = group {
        return format!("{}'s subnet {subnet}", group_words(state, &id));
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
    pending(state, seen).map(|(to, _)| to)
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
        state.devices.insert(DeviceId("1".into()), DeviceSpec { name: "tablet".into(), group, paused: false });
        state
    }

    fn tablet(at: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId("1".into()),
            hardware_addresses: vec![TABLET.into()],
            ip_address: Some(at.into()),
            hostname: Some("tablet".into()),
            first_seen: LEASED.parse().unwrap(),
            last_seen: LEASED.parse().unwrap(),
            generation: 0,
        }
    }

    fn online() -> Online {
        [TABLET.to_string()].into()
    }

    fn at(time: &str) -> Zoned {
        time.parse::<Timestamp>().unwrap().to_zoned(jiff::tz::TimeZone::UTC)
    }

    #[test]
    fn a_device_holding_a_lan_address_after_activate_is_moving_until_its_lan_lease_ends() {
        let state = activated(GroupId::home());

        let moving = moving(&state, &tablet("192.168.7.23"), &online(), Some(&at("2030-01-07T12:01:00Z"))).unwrap();

        assert_eq!((moving.subnet.as_str(), moving.router_address.as_str()), ("192.168.42.0/24", "192.168.42.1"));
        assert_eq!(moving.by.0.timestamp(), "2030-01-07T12:02:30Z".parse().unwrap(), "2 minutes and the grace");
        assert!(!moving.overdue);
        let late = super::moving(&state, &tablet("192.168.7.23"), &online(), Some(&at("2030-01-07T12:02:30Z")));
        assert!(late.unwrap().overdue, "past its lease's end it didn't follow");
    }

    #[test]
    fn a_device_moved_from_one_group_to_another_has_its_group_lease_to_follow() {
        let state = activated(GroupId::visitors());

        let moving = moving(&state, &tablet("192.168.42.17"), &online(), None).unwrap();

        assert_eq!(moving.subnet, "192.168.43.0/24");
        assert_eq!(moving.by.0.timestamp(), "2030-01-07T12:04:30Z".parse().unwrap(), "4 minutes and the grace");
    }

    #[test]
    fn a_device_in_its_subnet_offline_or_on_an_address_the_appliance_didnt_hand_out_isnt_moving() {
        let state = activated(GroupId::home());

        assert_eq!(moving(&state, &tablet("192.168.42.17"), &online(), None), None, "it followed");
        assert_eq!(moving(&state, &tablet("192.168.7.23"), &Online::new(), None), None, "offline");
        assert_eq!(moving(&state, &tablet("127.0.2.100"), &online(), None), None, "in none of its subnets");
        let before = State { activated: false, ..state };
        assert_eq!(moving(&before, &tablet("192.168.7.23"), &online(), None), None, "on the LAN before Activate");
    }

    #[test]
    fn the_core_is_woken_when_the_next_address_is_due_to_have_followed() {
        let state = activated(GroupId::home());
        let seen = [tablet("192.168.7.23")];

        assert_eq!(
            next_due(&state, &seen, Some(&at("2030-01-07T12:01:00Z"))),
            Some("2030-01-07T12:02:30Z".parse().unwrap())
        );
        assert_eq!(next_due(&state, &seen, Some(&at("2030-01-07T12:03:00Z"))), None, "it is past");
        assert_eq!(next_due(&state, &[tablet("192.168.42.17")], Some(&at("2030-01-07T12:01:00Z"))), None);
    }
}
