//! Group addressing: each access group's group subnet and group VLAN. Pure: the randomness is an
//! input (`draw`), as are the upstream leases and the state (the LAN subnet, whether the appliance
//! is activated, and what each group has already), so every rule is a plain unit test. It sits
//! beside the LAN subnet pick ([`crate::lan_pick`]), whose rules it follows.
//!
//! - **The group subnet** is a random `192.168.x.0/24` as the LAN subnet is: never one of the
//!   `/24`s common routers and the like ship with ([`lan_pick::SKIPPED`]), so never in
//!   `10.0.0.0/8`, which work VPNs use; never one an upstream lease is in; and never the LAN
//!   subnet or another group's. Once a group has one it keeps it, except that before Activate one
//!   an upstream lease landed in is picked again, as the LAN subnet is. From Activate on it stays.
//! - **The group VLAN** is 10, 20, 30 and on, in the order the groups come ([`State::group_ids`]):
//!   the lowest multiple of 10 no other group has, never 1, which is the LAN subnet's, untagged.
//!   Once a group has one it keeps it.
//!
//! A group that has neither yet (every group at first start, every group of a store from before
//! group subnets, and a group created later) gets them here.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    lan_pick,
    observations::PortLeases,
    state::{GroupId, LanSubnet, State},
};

/// One access group's group subnet and group VLAN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addressing {
    pub subnet: LanSubnet,
    pub vlan: u16,
}

/// The first group VLAN's ID, and the step between them: 10, 20, 30…
pub const VLAN_STEP: u16 = 10;

/// The highest VLAN ID there is (802.1Q).
const LAST_VLAN: u16 = 4094;

/// Each access group's subnet and VLAN, from `state` (each group's own, the LAN subnet, whether the
/// appliance is activated), the leases every port got from upstream, and `draw`, which draws a
/// random number below the one it is given ([`crate::random::below`]). Every group there is gets
/// both, unless no subnet is free, which a box with a handful of groups never meets.
pub fn pick(
    state: &State,
    leases: &PortLeases,
    mut draw: impl FnMut(usize) -> usize,
) -> BTreeMap<GroupId, Addressing> {
    let groups: Vec<(GroupId, Option<LanSubnet>, Option<u16>)> = state
        .group_ids()
        .into_iter()
        .map(|id| {
            let spec = state.groups.get(&id).cloned().or_else(|| id.default_spec());
            let (subnet, vlan) = spec.map(|s| (s.subnet, s.vlan)).unwrap_or_default();
            (id, subnet, vlan)
        })
        .collect();

    // Subnets, in order: the LAN subnet and the groups before this one are taken, and so is every
    // later group's own, so a group never takes one another keeps.
    let mut subnets: Vec<Option<LanSubnet>> = Vec::new();
    for (at, (_, own, _)) in groups.iter().enumerate() {
        let earlier = subnets.iter().flatten().copied();
        let taken: Vec<LanSubnet> = state.lan.into_iter().chain(earlier).collect();
        let keeps = |subnet: &LanSubnet| {
            state.activated || !(lan_pick::clashes(subnet, leases) || taken.iter().any(|t| t.overlaps(subnet)))
        };
        let subnet = match own {
            Some(subnet) if keeps(subnet) => Some(*subnet),
            _ => {
                let later = groups[at + 1..].iter().filter_map(|(_, subnet, _)| *subnet);
                let taken: Vec<LanSubnet> = taken.iter().copied().chain(later).collect();
                let free = lan_pick::free(leases, &taken);
                (!free.is_empty()).then(|| free[draw(free.len())])
            }
        };
        subnets.push(subnet);
    }

    // VLANs: each keeps its own, the first to have an ID keeping it; the rest get the lowest free.
    let mut kept: Vec<Option<u16>> = Vec::new();
    let mut used = BTreeSet::new();
    for (_, _, own) in &groups {
        let vlan = own.filter(|id| (2..=LAST_VLAN).contains(id) && used.insert(*id));
        kept.push(vlan);
    }
    let vlans: Vec<Option<u16>> = kept
        .into_iter()
        .map(|vlan| {
            vlan.or_else(|| {
                let free = (1..=LAST_VLAN / VLAN_STEP).map(|n| n * VLAN_STEP).find(|id| !used.contains(id))?;
                used.insert(free);
                Some(free)
            })
        })
        .collect();

    groups
        .into_iter()
        .zip(subnets.into_iter().zip(vlans))
        .filter_map(|((id, _, _), (subnet, vlan))| Some((id, Addressing { subnet: subnet?, vlan: vlan? })))
        .collect()
}

/// Gives each group in `picked` its subnet and VLAN in `state`, as its spec holds them. A built-in
/// group nobody changed gets an entry of its own then, with its default spec.
pub fn apply(state: &mut State, picked: &BTreeMap<GroupId, Addressing>) {
    for (id, addressing) in picked {
        let Some(mut spec) = state.groups.get(id).cloned().or_else(|| id.default_spec()) else { continue };
        spec.subnet = Some(addressing.subnet);
        spec.vlan = Some(addressing.vlan);
        state.groups.insert(id.clone(), spec);
    }
}

/// `state` with every group that has no subnet or VLAN in it given the one it has in `current`: a
/// rollback, a revert or a restore to a state from before group subnets keeps the groups' subnets
/// as they are, rather than leaving them to be picked again at random.
pub fn kept_from(mut state: State, current: &State) -> State {
    for id in state.group_ids() {
        let Some(now) = current.groups.get(&id) else { continue };
        let Some(mut spec) = state.groups.get(&id).cloned().or_else(|| id.default_spec()) else { continue };
        if spec.subnet.is_some() && spec.vlan.is_some() {
            continue;
        }
        spec.subnet = spec.subnet.or(now.subnet);
        spec.vlan = spec.vlan.or(now.vlan);
        state.groups.insert(id, spec);
    }
    state
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use wrenway_hal::{Time, UpstreamLease};

    use super::*;
    use crate::state::GroupSpec;

    /// A draw that is always `random`, wrapped below the number it is given.
    fn drawn(random: usize) -> impl FnMut(usize) -> usize {
        move |n| random % n
    }

    /// A draw that counts up: each pick takes the next number, so the groups differ.
    fn counting() -> impl FnMut(usize) -> usize {
        let mut next = 0;
        move |n| {
            next += 7;
            next % n
        }
    }

    /// Port `port` got a lease at `address`, with a gateway in the same `/24`.
    fn lease_at(port: u32, address: &str) -> PortLeases {
        let gateway = address.rsplit_once('.').map(|(net, _)| format!("{net}.1"));
        let lease = UpstreamLease {
            address: address.into(),
            gateway,
            obtained: Time("2030-01-01T10:00:00Z".parse().unwrap()),
            internet: true,
            reached_internet: None,
        };
        PortLeases::from([(port, lease)])
    }

    fn lan(third: u8) -> State {
        State { lan: Some(LanSubnet::slash_24(192, 168, third)), ..State::default() }
    }

    /// `state` with each group given what `picked` says, as the engine saves it.
    fn with(mut state: State, picked: &BTreeMap<GroupId, Addressing>) -> State {
        apply(&mut state, picked);
        state
    }

    fn given(state: &mut State, id: GroupId, subnet: Option<LanSubnet>, vlan: Option<u16>) {
        let spec = GroupSpec { subnet, vlan, ..id.default_spec().unwrap() };
        state.groups.insert(id, spec);
    }

    #[test]
    fn at_first_start_every_group_gets_a_192_168_x_0_24_and_vlans_10_20_30_40_in_order() {
        let picked = pick(&lan(37), &PortLeases::new(), counting());

        let ids: Vec<&str> = picked.keys().map(|id| id.0.as_str()).collect();
        assert_eq!(ids, ["black_hole", "home", "untrusted", "visitors"], "every group, in the map's order");
        let vlans: Vec<u16> = GroupId::built_in().iter().map(|id| picked[id].vlan).collect();
        assert_eq!(vlans, [10, 20, 30, 40]);
        for addressing in picked.values() {
            let octets = addressing.subnet.network.octets();
            assert_eq!((octets[..2].to_vec(), octets[3], addressing.subnet.prefix), (vec![192, 168], 0, 24));
        }
    }

    #[test]
    fn a_group_subnet_never_clashes_with_the_lan_another_group_upstream_or_a_common_default() {
        let ten = LanSubnet { network: Ipv4Addr::new(10, 0, 0, 0), prefix: 8 };
        for random in 0..500 {
            let state = lan(37);
            let upstream = lease_at(2, "192.168.77.20");

            let picked = pick(&state, &upstream, drawn(random));

            let subnets: Vec<LanSubnet> = picked.values().map(|a| a.subnet).collect();
            for (n, subnet) in subnets.iter().enumerate() {
                assert!(!subnet.overlaps(&state.lan.unwrap()), "{subnet} is the LAN's");
                assert!(!lan_pick::clashes(subnet, &upstream), "{subnet} is upstream");
                assert!(!lan_pick::SKIPPED.contains(&subnet.network.octets()[2]), "{subnet} is a common default");
                assert!(!ten.overlaps(subnet), "{subnet} is in 10.0.0.0/8");
                assert!(!subnets[n + 1..].iter().any(|other| other.overlaps(subnet)), "{subnet} is another group's");
            }
            assert_eq!(subnets.len(), 4);
        }
    }

    #[test]
    fn the_random_number_decides_which() {
        assert_ne!(pick(&lan(37), &PortLeases::new(), drawn(1)), pick(&lan(37), &PortLeases::new(), drawn(2)));
        assert_eq!(pick(&lan(37), &PortLeases::new(), counting()), pick(&lan(37), &PortLeases::new(), counting()));
    }

    #[test]
    fn a_group_keeps_what_it_has_and_picking_again_changes_nothing() {
        let first = pick(&lan(37), &PortLeases::new(), counting());
        let state = with(lan(37), &first);

        assert_eq!(pick(&state, &PortLeases::new(), drawn(99)), first);
        assert_eq!(pick(&state, &lease_at(1, "198.51.100.102"), drawn(99)), first);
    }

    #[test]
    fn before_activate_an_upstream_lease_in_a_group_subnet_makes_that_group_pick_again() {
        let mut state = lan(37);
        given(&mut state, GroupId::home(), Some(LanSubnet::slash_24(192, 168, 42)), Some(10));
        given(&mut state, GroupId::visitors(), Some(LanSubnet::slash_24(192, 168, 43)), Some(20));

        let picked = pick(&state, &lease_at(2, "192.168.42.20"), drawn(5));

        assert_ne!(picked[&GroupId::home()].subnet, LanSubnet::slash_24(192, 168, 42));
        assert_eq!(picked[&GroupId::home()].vlan, 10, "its VLAN stays");
        assert_eq!(picked[&GroupId::visitors()].subnet, LanSubnet::slash_24(192, 168, 43));
    }

    #[test]
    fn from_activate_on_a_group_subnet_stays_even_when_an_upstream_lease_lands_in_it() {
        let mut state = State { activated: true, ..lan(37) };
        given(&mut state, GroupId::home(), Some(LanSubnet::slash_24(192, 168, 42)), Some(10));

        let picked = pick(&state, &lease_at(2, "192.168.42.20"), drawn(5));

        assert_eq!(picked[&GroupId::home()].subnet, LanSubnet::slash_24(192, 168, 42));
    }

    #[test]
    fn a_group_on_the_lan_subnet_or_on_an_earlier_groups_picks_again_before_activate() {
        let mut state = lan(37);
        given(&mut state, GroupId::home(), Some(LanSubnet::slash_24(192, 168, 37)), None);
        given(&mut state, GroupId::visitors(), Some(LanSubnet::slash_24(192, 168, 42)), None);
        given(&mut state, GroupId::untrusted(), Some(LanSubnet::slash_24(192, 168, 42)), None);

        let picked = pick(&state, &PortLeases::new(), drawn(0));

        assert_ne!(picked[&GroupId::home()].subnet, LanSubnet::slash_24(192, 168, 37));
        assert_eq!(picked[&GroupId::visitors()].subnet, LanSubnet::slash_24(192, 168, 42));
        assert_ne!(picked[&GroupId::untrusted()].subnet, LanSubnet::slash_24(192, 168, 42));
    }

    #[test]
    fn a_new_pick_never_takes_a_subnet_a_later_group_keeps() {
        let mut state = lan(37);
        // Every free /24 but one is a later group's: the first group must take that one.
        let free = lan_pick::free(&PortLeases::new(), &[LanSubnet::slash_24(192, 168, 37)]);
        given(&mut state, GroupId::visitors(), Some(free[0]), None);

        for random in 0..300 {
            assert_ne!(pick(&state, &PortLeases::new(), drawn(random))[&GroupId::home()].subnet, free[0]);
        }
    }

    #[test]
    fn vlan_ids_are_unique_and_never_1_and_a_group_without_one_gets_the_lowest_free() {
        let mut state = lan(37);
        given(&mut state, GroupId::home(), None, Some(20));
        given(&mut state, GroupId::visitors(), None, Some(1));
        given(&mut state, GroupId::untrusted(), None, Some(20));

        let picked = pick(&state, &PortLeases::new(), counting());

        let vlans: Vec<u16> = GroupId::built_in().iter().map(|id| picked[id].vlan).collect();
        assert_eq!(vlans, [20, 10, 30, 40], "home keeps 20; VLAN 1 and a second 20 are picked again");
        let unique: BTreeSet<u16> = vlans.iter().copied().collect();
        assert_eq!(unique.len(), vlans.len());
    }

    #[test]
    fn a_state_from_before_group_subnets_keeps_the_ones_the_groups_have_now() {
        let now = with(lan(37), &pick(&lan(37), &PortLeases::new(), counting()));
        let mut older = lan(37);
        given(&mut older, GroupId::visitors(), Some(LanSubnet::slash_24(192, 168, 99)), Some(70));

        let kept = kept_from(older, &now);

        for id in [GroupId::home(), GroupId::untrusted(), GroupId::black_hole()] {
            assert_eq!(kept.groups[&id], now.groups[&id], "{id}");
        }
        let visitors = &kept.groups[&GroupId::visitors()];
        assert_eq!((visitors.subnet, visitors.vlan), (Some(LanSubnet::slash_24(192, 168, 99)), Some(70)), "its own");
    }
}
