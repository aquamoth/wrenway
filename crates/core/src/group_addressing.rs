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
//! - **Home's subnet is the LAN subnet** (#203): the network the box serves from its first boot, so
//!   that every device found before Activate, all of them in Home, keeps its address through
//!   Activate. Before Activate it follows the LAN subnet wherever the LAN pick moves it, and a
//!   change of Home's subnet takes the LAN subnet with it ([`moves_the_lan`]). From Activate on it
//!   stays, as every group subnet does, and a change of it leaves the LAN subnet where it is. A Home
//!   that has none from Activate on (a store from before group subnets) gets the LAN subnet too. A
//!   store activated before #203 keeps the subnet Home has, apart from the LAN subnet.
//! - **The group VLAN** is 10, 20, 30 and on, in the order the groups come ([`State::group_ids`]):
//!   the lowest multiple of 10 no other group has, never 1, which is the LAN subnet's, untagged.
//!   Once a group has one it keeps it.
//!
//! A group that has neither yet (every group at first start, every group of a store from before
//! group subnets, and a group created later) gets them here.
//!
//! **The Infrastructure network** ([`infrastructure`]), the trusted switches' and access points',
//! gets its subnet the same way, after the groups and apart from each of theirs, and a VLAN that is
//! no group's and no multiple of 10, so a group created later never wants it: 99
//! ([`INFRASTRUCTURE_VLAN`]) unless a group has that. A group's new pick never takes the
//! Infrastructure network's subnet or VLAN either. Nobody changes them.
//!
//! **People may change either**, to fit a network or a switch already set up (`PATCH /groups/{id}`,
//! [`crate::state::GroupSpecPatch`]): any private subnet, and any VLAN ID from 2 to 4094, but not one
//! that clashes ([`clash`]): a subnet that overlaps the LAN subnet, another group's, the
//! Infrastructure network's or a network upstream, or another group's VLAN or the Infrastructure
//! network's.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    lan_pick,
    observations::PortLeases,
    refusal::Refusal,
    state::{GroupId, GroupSpec, InfrastructureNetwork, LanSubnet, State},
};

/// The Infrastructure network's VLAN, unless a group has it: a common choice for switches'
/// management, and no multiple of [`VLAN_STEP`].
pub const INFRASTRUCTURE_VLAN: u16 = 99;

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
pub fn pick(state: &State, leases: &PortLeases, mut draw: impl FnMut(usize) -> usize) -> BTreeMap<GroupId, Addressing> {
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
    // later group's own and the Infrastructure network's, so a group never takes one another keeps.
    let infrastructure = state.infrastructure_network;
    let mut subnets: Vec<Option<LanSubnet>> = Vec::new();
    for (at, (id, own, _)) in groups.iter().enumerate() {
        let earlier = subnets.iter().flatten().copied();
        let taken: Vec<LanSubnet> = state.lan.into_iter().chain(earlier).collect();
        let keeps = |subnet: &LanSubnet| {
            state.activated || !(lan_pick::clashes(subnet, leases) || taken.iter().any(|t| t.overlaps(subnet)))
        };
        let lan = state.lan.filter(|_| *id == GroupId::home() && (!state.activated || own.is_none()));
        let subnet = match own {
            _ if lan.is_some() => lan,
            Some(subnet) if keeps(subnet) => Some(*subnet),
            _ => {
                let later = groups[at + 1..].iter().filter_map(|(_, subnet, _)| *subnet);
                let infrastructure = infrastructure.map(|i| i.subnet);
                let taken: Vec<LanSubnet> = taken.iter().copied().chain(later).chain(infrastructure).collect();
                let free = lan_pick::free(leases, &taken);
                (!free.is_empty()).then(|| free[draw(free.len())])
            }
        };
        subnets.push(subnet);
    }

    // VLANs: each keeps its own, the first to have an ID keeping it; the rest get the lowest free,
    // never the Infrastructure network's.
    let mut kept: Vec<Option<u16>> = Vec::new();
    let mut used = BTreeSet::new();
    for (_, _, own) in &groups {
        let vlan = own.filter(|id| (2..=LAST_VLAN).contains(id) && used.insert(*id));
        kept.push(vlan);
    }
    used.extend(infrastructure.map(|i| i.vlan));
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

/// The Infrastructure network's subnet and VLAN, from `state` (its own, the LAN subnet, each group's
/// as [`apply`] left them, whether the appliance is activated), the upstream leases and `draw`, as
/// [`pick`] picks a group's: it keeps its own subnet, except that before Activate one an upstream
/// lease, the LAN subnet or a group's subnet clashes with is picked again; and its own VLAN while no
/// group has it, or else [`INFRASTRUCTURE_VLAN`], or the lowest that is neither a group's nor a
/// multiple of 10. `None` only when no subnet is free.
pub fn infrastructure(
    state: &State,
    leases: &PortLeases,
    draw: impl FnOnce(usize) -> usize,
) -> Option<InfrastructureNetwork> {
    let groups: Vec<GroupSpec> =
        state.group_ids().iter().filter_map(|id| state.groups.get(id).cloned().or_else(|| id.default_spec())).collect();
    let taken: Vec<LanSubnet> = state.lan.into_iter().chain(groups.iter().filter_map(|g| g.subnet)).collect();
    let own = state.infrastructure_network;
    let keeps = |subnet: &LanSubnet| {
        state.activated || !(lan_pick::clashes(subnet, leases) || taken.iter().any(|t| t.overlaps(subnet)))
    };
    let subnet = match own.map(|o| o.subnet) {
        Some(subnet) if keeps(&subnet) => subnet,
        _ => {
            let free = lan_pick::free(leases, &taken);
            *free.get(draw(free.len().max(1)))?
        }
    };
    let used: BTreeSet<u16> = groups.iter().filter_map(|g| g.vlan).collect();
    let vlan = own.map(|o| o.vlan).filter(|id| (2..=LAST_VLAN).contains(id) && !used.contains(id)).or_else(|| {
        std::iter::once(INFRASTRUCTURE_VLAN).chain(2..=LAST_VLAN).find(|id| id % VLAN_STEP != 0 && !used.contains(id))
    })?;
    Some(InfrastructureNetwork { subnet, vlan })
}

/// Why group `id` can't have the subnet and VLAN in `spec`, which people set (`None` when it can):
/// its subnet overlaps the LAN subnet, another group's, the Infrastructure network's, or a network
/// upstream (one an upstream lease in `leases` is in), or its VLAN is another group's or the
/// Infrastructure network's. Each is checked only when it differs
/// from what the group has in `state`, so a change to anything else never fails on them. A group
/// whose subnet takes the LAN subnet with it ([`moves_the_lan`]) may overlap the LAN subnet it
/// leaves. Another group's subnet that is the LAN subnet (Home's, #203) is named as that group's.
/// The rest of what makes a subnet or a VLAN ID (written right, private, from 2 to 4094) is
/// [`crate::state::GroupSpecPatch::apply_to`]'s.
pub fn clash(state: &State, id: &GroupId, spec: &GroupSpec, leases: &PortLeases) -> Option<Refusal> {
    let moves_the_lan = moves_the_lan(state, id);
    let current = state.groups.get(id).cloned().or_else(|| id.default_spec());
    let (was_subnet, was_vlan) = current.map(|c| (c.subnet, c.vlan)).unwrap_or_default();
    let others: Vec<(GroupId, GroupSpec)> = state
        .group_ids()
        .into_iter()
        .filter(|other| other != id)
        .filter_map(|other| {
            let spec = state.groups.get(&other).cloned().or_else(|| other.default_spec())?;
            Some((other, spec))
        })
        .collect();
    let taken = |code, message: String| Some(Refusal::invalid(code, message));
    if let Some(subnet) = spec.subnet.filter(|subnet| was_subnet != Some(*subnet)) {
        if let Some((_, other)) = others.iter().find(|(_, o)| o.subnet.is_some_and(|s| s.overlaps(&subnet))) {
            return taken("subnet_taken", format!("{subnet} overlaps the subnet of access group \"{}\".", other.name));
        }
        if !moves_the_lan && state.lan.is_some_and(|lan| lan.overlaps(&subnet)) {
            return taken("subnet_taken", format!("{subnet} overlaps the LAN subnet."));
        }
        if state.infrastructure_network.is_some_and(|i| i.subnet.overlaps(&subnet)) {
            return taken("subnet_taken", format!("{subnet} overlaps the Infrastructure network's subnet."));
        }
        if lan_pick::clashes(&subnet, leases) {
            return taken("subnet_taken", format!("{subnet} overlaps the network upstream."));
        }
    }
    if let Some(vlan) = spec.vlan.filter(|vlan| was_vlan != Some(*vlan)) {
        if let Some((_, other)) = others.iter().find(|(_, o)| o.vlan == Some(vlan)) {
            return taken("vlan_taken", format!("VLAN {vlan} is in use by access group \"{}\".", other.name));
        }
        if state.infrastructure_network.is_some_and(|i| i.vlan == vlan) {
            return taken("vlan_taken", format!("VLAN {vlan} is in use by the Infrastructure network."));
        }
    }
    None
}

/// Whether a new subnet for group `id` takes the LAN subnet with it: before Activate, when the
/// group's subnet is the LAN subnet (Home's, #203). The LAN subnet is the box's first network, which
/// every device found before Activate is served from, so it stays Home's: the box moves its LAN
/// there, and every device asks for an address again, as when the LAN pick moves it. From Activate
/// on, Home leaves the LAN subnet where it is.
pub fn moves_the_lan(state: &State, id: &GroupId) -> bool {
    let current = state.groups.get(id).cloned().or_else(|| id.default_spec()).and_then(|spec| spec.subnet);
    !state.activated && state.lan.is_some() && current == state.lan
}

/// `state` with every group that has no subnet or VLAN in it given the one it has in `current`, and
/// the Infrastructure network too: a rollback, a revert or a restore to a state from before group
/// subnets, or from before the Infrastructure network, keeps them as they are, rather than leaving
/// them to be picked again at random.
pub fn kept_from(mut state: State, current: &State) -> State {
    state.infrastructure_network = state.infrastructure_network.or(current.infrastructure_network);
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
            server_hardware_address: None,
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
                let home = picked[&GroupId::home()].subnet == *subnet;
                assert!(home || !subnet.overlaps(&state.lan.unwrap()), "{subnet} is the LAN's");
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
        given(&mut state, GroupId::untrusted(), Some(LanSubnet::slash_24(192, 168, 42)), Some(30));
        given(&mut state, GroupId::visitors(), Some(LanSubnet::slash_24(192, 168, 43)), Some(20));

        let picked = pick(&state, &lease_at(2, "192.168.42.20"), drawn(5));

        assert_ne!(picked[&GroupId::untrusted()].subnet, LanSubnet::slash_24(192, 168, 42));
        assert_eq!(picked[&GroupId::untrusted()].vlan, 30, "its VLAN stays");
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
        given(&mut state, GroupId::black_hole(), Some(LanSubnet::slash_24(192, 168, 37)), None);
        given(&mut state, GroupId::visitors(), Some(LanSubnet::slash_24(192, 168, 42)), None);
        given(&mut state, GroupId::untrusted(), Some(LanSubnet::slash_24(192, 168, 42)), None);

        let picked = pick(&state, &PortLeases::new(), drawn(0));

        assert_ne!(picked[&GroupId::black_hole()].subnet, LanSubnet::slash_24(192, 168, 37));
        assert_eq!(picked[&GroupId::visitors()].subnet, LanSubnet::slash_24(192, 168, 42));
        assert_ne!(picked[&GroupId::untrusted()].subnet, LanSubnet::slash_24(192, 168, 42));
    }

    #[test]
    fn home_has_the_lan_subnet_from_first_start_and_follows_it_before_activate() {
        let picked = pick(&lan(37), &PortLeases::new(), counting());
        assert_eq!(picked[&GroupId::home()].subnet, LanSubnet::slash_24(192, 168, 37), "the box's first network");

        let mut moved = with(lan(37), &picked);
        moved.lan = Some(LanSubnet::slash_24(192, 168, 38));
        let again = pick(&moved, &PortLeases::new(), drawn(99));

        assert_eq!(again[&GroupId::home()].subnet, LanSubnet::slash_24(192, 168, 38), "the LAN pick moved it");
        assert_eq!(again[&GroupId::home()].vlan, picked[&GroupId::home()].vlan, "its VLAN stays");
        for id in [GroupId::black_hole(), GroupId::untrusted(), GroupId::visitors()] {
            assert_eq!(again[&id], picked[&id], "{id} keeps its own");
        }
    }

    #[test]
    fn from_activate_on_home_keeps_its_subnet_and_one_with_none_gets_the_lan_subnet() {
        let mut older = State { activated: true, ..lan(37) };
        given(&mut older, GroupId::home(), Some(LanSubnet::slash_24(192, 168, 42)), Some(10));
        assert_eq!(
            pick(&older, &PortLeases::new(), drawn(5))[&GroupId::home()].subnet,
            LanSubnet::slash_24(192, 168, 42),
            "a box activated before #203 keeps Home apart from the LAN"
        );

        let none = State { activated: true, ..lan(37) };
        assert_eq!(
            pick(&none, &PortLeases::new(), drawn(5))[&GroupId::home()].subnet,
            LanSubnet::slash_24(192, 168, 37)
        );
    }

    #[test]
    fn before_activate_a_new_subnet_for_home_takes_the_lan_with_it_from_activate_on_it_doesnt() {
        let state = with(lan(37), &pick(&lan(37), &PortLeases::new(), counting()));
        assert!(moves_the_lan(&state, &GroupId::home()));
        assert!(!moves_the_lan(&state, &GroupId::visitors()));
        let activated = State { activated: true, ..state.clone() };
        assert!(!moves_the_lan(&activated, &GroupId::home()));

        let vlan = state.groups[&GroupId::home()].vlan.unwrap();
        let narrower = LanSubnet { network: Ipv4Addr::new(192, 168, 37, 0), prefix: 25 };
        assert_eq!(home_clash(&state, narrower, vlan, &PortLeases::new()), None, "the LAN goes with it");
        assert_eq!(
            home_clash(&activated, narrower, vlan, &PortLeases::new()),
            Some(("subnet_taken", "192.168.37.0/25 overlaps the LAN subnet.".to_string())),
            "the LAN stays"
        );
    }

    #[test]
    fn a_subnet_that_overlaps_homes_on_the_lan_is_named_as_homes() {
        let state = with(lan(37), &pick(&lan(37), &PortLeases::new(), counting()));
        let spec =
            GroupSpec { subnet: Some(LanSubnet::slash_24(192, 168, 37)), ..state.groups[&GroupId::visitors()].clone() };

        let refused = clash(&state, &GroupId::visitors(), &spec, &PortLeases::new()).unwrap();

        assert_eq!(refused.message(), "192.168.37.0/24 overlaps the subnet of access group \"Home\".");
    }

    #[test]
    fn a_new_pick_never_takes_a_subnet_a_later_group_keeps() {
        let mut state = lan(37);
        // Every free /24 but one is a later group's: the first group must take that one.
        let free = lan_pick::free(&PortLeases::new(), &[LanSubnet::slash_24(192, 168, 37)]);
        given(&mut state, GroupId::visitors(), Some(free[0]), None);

        for random in 0..300 {
            assert_ne!(pick(&state, &PortLeases::new(), drawn(random))[&GroupId::black_hole()].subnet, free[0]);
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

    /// `state` with the groups' addressing picked and applied, as the engine does first.
    fn grouped(state: State) -> State {
        let picked = pick(&state, &PortLeases::new(), counting());
        with(state, &picked)
    }

    #[test]
    fn the_infrastructure_network_gets_a_192_168_x_0_24_apart_from_every_other_and_vlan_99() {
        for random in 0..300 {
            let state = grouped(lan(37));
            let upstream = lease_at(2, "192.168.77.20");

            let network = infrastructure(&state, &upstream, drawn(random)).unwrap();

            let subnet = network.subnet;
            assert_eq!((subnet.network.octets()[..2].to_vec(), subnet.prefix), (vec![192, 168], 24));
            assert!(!subnet.overlaps(&state.lan.unwrap()), "{subnet} is the LAN's");
            assert!(!lan_pick::clashes(&subnet, &upstream), "{subnet} is upstream");
            assert!(!lan_pick::SKIPPED.contains(&subnet.network.octets()[2]), "{subnet} is a common default");
            assert!(state.groups.values().all(|g| !g.subnet.unwrap().overlaps(&subnet)), "{subnet} is a group's");
            assert_eq!(network.vlan, 99);
        }
    }

    #[test]
    fn the_infrastructure_network_keeps_what_it_has_and_from_activate_on_whatever_lands_in_it() {
        let state = grouped(lan(37));
        let first = infrastructure(&state, &PortLeases::new(), drawn(3)).unwrap();
        let kept = State { infrastructure_network: Some(first), ..state.clone() };

        assert_eq!(infrastructure(&kept, &lease_at(1, "198.51.100.102"), drawn(99)), Some(first));
        let [a, b, c, _] = first.subnet.network.octets();
        let inside = lease_at(2, &format!("{a}.{b}.{c}.20"));
        let moved = infrastructure(&kept, &inside, drawn(99)).unwrap();
        assert_ne!(moved.subnet, first.subnet, "before Activate an upstream lease in it makes it pick again");
        assert_eq!(moved.vlan, first.vlan, "its VLAN stays");
        let activated = State { activated: true, ..kept };
        assert_eq!(infrastructure(&activated, &inside, drawn(99)), Some(first), "from Activate on it stays");
    }

    #[test]
    fn the_infrastructure_vlan_is_no_groups_nor_a_multiple_of_10() {
        let mut state = grouped(lan(37));
        state.groups.get_mut(&GroupId::visitors()).unwrap().vlan = Some(99);

        assert_eq!(infrastructure(&state, &PortLeases::new(), drawn(0)).unwrap().vlan, 2);

        let own = InfrastructureNetwork { subnet: LanSubnet::slash_24(192, 168, 61), vlan: 20 };
        let clashing = State { infrastructure_network: Some(own), ..grouped(lan(37)) };
        assert_eq!(infrastructure(&clashing, &PortLeases::new(), drawn(0)).unwrap().vlan, 99, "20 is a group's");
    }

    #[test]
    fn a_groups_new_pick_never_takes_the_infrastructure_networks_subnet_or_vlan() {
        let free = lan_pick::free(&PortLeases::new(), &[LanSubnet::slash_24(192, 168, 37)]);
        let own = InfrastructureNetwork { subnet: free[0], vlan: 10 };
        let state = State { infrastructure_network: Some(own), ..lan(37) };

        for random in 0..300 {
            let picked = pick(&state, &PortLeases::new(), drawn(random));
            assert!(picked.values().all(|a| a.subnet != free[0]));
            assert!(picked.values().all(|a| a.vlan != 10));
        }
    }

    #[test]
    fn a_state_from_before_the_infrastructure_network_keeps_the_one_there_is_now() {
        let own = InfrastructureNetwork { subnet: LanSubnet::slash_24(192, 168, 61), vlan: 99 };
        let now = State { infrastructure_network: Some(own), ..lan(37) };

        assert_eq!(kept_from(lan(37), &now).infrastructure_network, Some(own));
        let other = InfrastructureNetwork { subnet: LanSubnet::slash_24(192, 168, 62), vlan: 98 };
        let older = State { infrastructure_network: Some(other), ..lan(37) };
        assert_eq!(kept_from(older, &now).infrastructure_network, Some(other), "its own");
    }

    /// The LAN on `192.168.37.0/24`, Home on `.42` with VLAN 10 and Visitors on `.43` with VLAN 20.
    fn addressed() -> State {
        let mut state = lan(37);
        given(&mut state, GroupId::home(), Some(LanSubnet::slash_24(192, 168, 42)), Some(10));
        given(&mut state, GroupId::visitors(), Some(LanSubnet::slash_24(192, 168, 43)), Some(20));
        state
    }

    /// Why Home can't have this subnet and VLAN in `state`, with `leases` upstream.
    fn home_clash(state: &State, subnet: LanSubnet, vlan: u16, leases: &PortLeases) -> Option<(&'static str, String)> {
        let spec = GroupSpec { subnet: Some(subnet), vlan: Some(vlan), ..state.groups[&GroupId::home()].clone() };
        clash(state, &GroupId::home(), &spec, leases).map(|refusal| (refusal.code(), refusal.message().to_string()))
    }

    #[test]
    fn a_subnet_that_overlaps_the_lan_another_group_or_upstream_is_refused() {
        let state = addressed();
        let sixteen = LanSubnet { network: Ipv4Addr::new(192, 168, 0, 0), prefix: 16 };

        let lan = home_clash(&state, LanSubnet::slash_24(192, 168, 37), 10, &PortLeases::new());
        let wide = home_clash(&state, sixteen, 10, &PortLeases::new());
        let visitors = home_clash(&state, LanSubnet::slash_24(192, 168, 43), 10, &PortLeases::new());
        let upstream = home_clash(&state, LanSubnet::slash_24(192, 168, 1), 10, &lease_at(1, "192.168.1.20"));

        let taken = |message: &str| Some(("subnet_taken", message.to_string()));
        assert_eq!(lan, taken("192.168.37.0/24 overlaps the LAN subnet."));
        assert_eq!(wide, taken("192.168.0.0/16 overlaps the subnet of access group \"Visitors\"."));
        assert_eq!(visitors, taken("192.168.43.0/24 overlaps the subnet of access group \"Visitors\"."));
        assert_eq!(upstream, taken("192.168.1.0/24 overlaps the network upstream."));
        assert_eq!(home_clash(&state, LanSubnet::slash_24(192, 168, 50), 10, &lease_at(1, "192.168.1.20")), None);
    }

    #[test]
    fn a_vlan_another_group_has_is_refused() {
        let state = addressed();

        let refused = home_clash(&state, LanSubnet::slash_24(192, 168, 42), 20, &PortLeases::new());

        assert_eq!(refused, Some(("vlan_taken", "VLAN 20 is in use by access group \"Visitors\".".to_string())));
        assert_eq!(home_clash(&state, LanSubnet::slash_24(192, 168, 42), 70, &PortLeases::new()), None);
    }

    #[test]
    fn the_infrastructure_networks_subnet_or_vlan_is_refused_to_a_group() {
        let own = InfrastructureNetwork { subnet: LanSubnet::slash_24(192, 168, 61), vlan: 99 };
        let state = State { infrastructure_network: Some(own), ..addressed() };

        let subnet = home_clash(&state, LanSubnet::slash_24(192, 168, 61), 10, &PortLeases::new());
        let vlan = home_clash(&state, LanSubnet::slash_24(192, 168, 42), 99, &PortLeases::new());

        assert_eq!(
            subnet,
            Some(("subnet_taken", "192.168.61.0/24 overlaps the Infrastructure network's subnet.".into()))
        );
        assert_eq!(vlan, Some(("vlan_taken", "VLAN 99 is in use by the Infrastructure network.".into())));
    }

    #[test]
    fn what_a_group_has_already_is_never_refused_so_another_change_goes_through() {
        // An upstream lease landed in Home's subnet after Activate, where it stays.
        let state = State { activated: true, ..addressed() };

        let kept = home_clash(&state, LanSubnet::slash_24(192, 168, 42), 10, &lease_at(1, "192.168.42.20"));

        assert_eq!(kept, None);
    }
}
