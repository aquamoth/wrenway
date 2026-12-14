//! Adoption, as pure decisions: which switch is offered and why not, the password it gets, the
//! ports' memberships, and what a rollback keeps.

use std::collections::BTreeMap;

use super::*;
use crate::resources::{InfrastructureStatus, ItemSpec as Spec};

const FIRMWARE: &str = "V2.90(AAZI.3) | 10/05/2026";

fn switch(model: &str) -> Infrastructure {
    Infrastructure {
        id: InfrastructureId("2".into()),
        spec: Spec {
            kind: InfrastructureKind::Switch,
            name: "Hall switch".into(),
            black_hole: Some(false),
            trusted: Some(true),
        },
        status: InfrastructureStatus {
            model: Some(model.into()),
            hardware_address: Some("02:00:00:00:00:21".into()),
            ip_address: Some("192.0.2.21".into()),
            online: true,
            over_wifi: false,
            adoptable: false,
            adoption: None,
            check: None,
            check_failure: None,
            first_seen: None,
            last_seen: None,
            ports: Vec::new(),
            hand_setup: None,
        },
    }
}

fn surveyed(fresh: Result<(), String>, firmware: Option<&str>) -> Adoptions {
    Adoptions {
        surveys: BTreeMap::from([(InfrastructureId("2".into()), Survey { firmware: firmware.map(Into::into), fresh })]),
        ..Adoptions::default()
    }
}

/// The wiring with each of `chain` linked behind the one before it, port 2 to port 4, the first on
/// the box's port 2; and `unplaced` on the box's port 2, placed nowhere.
fn wired(chain: &[&str], unplaced: &[&str]) -> crate::wiring::Wiring {
    use crate::{
        resources::{ItemPort, LinkSource},
        wiring::Link,
    };
    let at = |item: InfrastructureId, port: u32| ItemPort { item, port: Some(port) };
    let mut near = at(crate::wiring::appliance(), 2);
    let mut links = Vec::new();
    for id in chain {
        let id = InfrastructureId(id.to_string());
        let source = if links.is_empty() { LinkSource::BoxPort } else { LinkSource::ForwardingTable };
        links.push(Link {
            ends: [near, at(id.clone(), 4)],
            source,
            speed_mbps: None,
            both_can_mbps: None,
            signal_dbm: None,
        });
        near = at(id, 2);
    }
    let unplaced = unplaced.iter().map(|id| (InfrastructureId(id.to_string()), 2)).collect();
    crate::wiring::Wiring { links, unplaced, ..crate::wiring::Wiring::default() }
}

fn shown(item: Infrastructure, state: &State, adoptions: &Adoptions) -> Infrastructure {
    let mut items = [item];
    annotate(&mut items, state, adoptions, &BTreeSet::new(), &wired(&["2"], &[]));
    let [item] = items;
    item
}

/// As [`shown`], with the box dropping tagged frames from the switch's hardware address.
fn shown_tagged(item: Infrastructure, state: &State, adoptions: &Adoptions) -> Infrastructure {
    let mut items = [item];
    annotate(&mut items, state, adoptions, &BTreeSet::from(["02:00:00:00:00:21".to_string()]), &wired(&["2"], &[]));
    let [item] = items;
    item
}

fn factory_signs() -> FactorySigns {
    FactorySigns {
        public_writes: Some(true),
        communities: vec!["public".into()],
        vlans: vec![1],
        pvids: [1].into(),
        name: Some("GS1900".into()),
        location: Some("Location".into()),
        contact: Some("Contact".into()),
    }
}

#[test]
fn a_switch_is_fresh_only_with_every_factory_sign() {
    let factory = gs1900::FACTORY;
    assert_eq!(factory_signs().fresh(&factory), Ok(()));
    for (signs, why) in [
        (FactorySigns { public_writes: Some(false), ..factory_signs() }, "public can't change"),
        (FactorySigns { public_writes: None, ..factory_signs() }, "public can't change"),
        (
            FactorySigns { communities: vec!["public".into(), "other".into()], ..factory_signs() },
            "another SNMP community",
        ),
        (FactorySigns { vlans: vec![1, 10], ..factory_signs() }, "VLANs besides VLAN 1"),
        (FactorySigns { pvids: [1, 10].into(), ..factory_signs() }, "PVID other than 1"),
        (FactorySigns { location: Some("Hall".into()), ..factory_signs() }, "name, location or contact"),
    ] {
        let not = signs.fresh(&factory).unwrap_err();
        assert!(not.starts_with("It isn't at its factory settings: ") && not.contains(why), "{not}");
    }
}

#[test]
fn a_trusted_cabled_fresh_gs1900_on_tested_firmware_is_offered() {
    let item = shown(switch("GS1900-10HP"), &State::default(), &surveyed(Ok(()), Some(FIRMWARE)));
    let adoption = item.status.adoption.unwrap();
    assert_eq!(adoption.state, AdoptionState::Offered);
    assert_eq!(adoption.firmware.as_deref(), Some(FIRMWARE));
    assert!(item.status.adoptable);
}

#[test]
fn nothing_else_is_offered() {
    let adoptions = surveyed(Ok(()), Some(FIRMWARE));
    let state = State::default();
    let mut untrusted = switch("GS1900-10HP");
    untrusted.spec.trusted = Some(false);
    let mut black_hole = switch("GS1900-10HP");
    black_hole.spec.black_hole = Some(true);
    let mut over_wifi = switch("GS1900-10HP");
    over_wifi.status.over_wifi = true;
    let mut access_point = switch("GS1900-10HP");
    access_point.spec.kind = InfrastructureKind::AccessPoint;
    for item in [untrusted, black_hole, over_wifi, access_point, switch("Example GS-8")] {
        let item = shown(item, &state, &adoptions);
        assert_eq!(item.status.adoption, None, "{item:?}");
        assert!(!item.status.adoptable);
    }
    // One not read yet has no adoption either.
    assert_eq!(shown(switch("GS1900-10HP"), &state, &Adoptions::default()).status.adoption, None);
}

#[test]
fn one_not_fresh_needs_a_factory_reset_and_one_on_untested_firmware_says_so() {
    let state = State::default();
    let not_fresh = shown(
        switch("GS1900-10HP"),
        &state,
        &surveyed(Err("It isn't at its factory settings.".into()), Some(FIRMWARE)),
    );
    let adoption = not_fresh.status.adoption.unwrap();
    assert_eq!(
        (adoption.state, adoption.why.as_deref()),
        (AdoptionState::NeedsFactoryReset, Some("It isn't at its factory settings."))
    );
    assert!(!not_fresh.status.adoptable);

    let untested = shown(switch("GS1900-10HP"), &state, &surveyed(Ok(()), Some("V2.80(AAZI.1) | 01/02/2024")));
    let adoption = untested.status.adoption.unwrap();
    assert_eq!(adoption.state, AdoptionState::UntestedFirmware);
    assert_eq!(
        adoption.why.as_deref(),
        Some("Its firmware V2.80(AAZI.1) isn't tested for adoption: set it up by hand.")
    );
    assert!(!untested.status.adoptable);

    let own = Adoptions { own: [InfrastructureId("2".into())].into(), ..Adoptions::default() };
    let set_up = shown(switch("GS1900-10HP"), &state, &own).status.adoption.unwrap();
    assert_eq!(set_up.state, AdoptionState::NeedsFactoryReset);

    // One that answered no community when last read, neither public nor the router's own.
    let silent = Adoptions { silent: [InfrastructureId("2".into())].into(), ..Adoptions::default() };
    let quiet = shown(switch("GS1900-10HP"), &state, &silent).status.adoption.unwrap();
    assert_eq!(
        (quiet.state, quiet.why.as_deref()),
        (
            AdoptionState::NeedsFactoryReset,
            Some("It doesn't answer the SNMP community public, as it does at its factory settings.")
        )
    );
    // Unless it is offline or has no address: then nothing was asked of it.
    let mut offline = switch("GS1900-10HP");
    offline.status.online = false;
    assert_eq!(shown(offline, &state, &silent).status.adoption, None);
}

#[test]
fn a_switch_nothing_could_read_heard_tagged_at_no_address_or_silent_at_one_needs_a_factory_reset_whatever_its_model() {
    let state = State::default();
    // Heard on a box port by its LLDP or its tagged frames alone (#207).
    let heard = |model: Option<&str>| {
        let mut item = switch("unknown");
        item.status.model = model.map(Into::into);
        item.status.ip_address = None;
        item.status.online = true;
        item
    };

    let unread = shown_tagged(heard(None), &state, &Adoptions::default()).status.adoption.unwrap();
    let gs1900 = shown_tagged(heard(Some("GS1900-10HP")), &state, &Adoptions::default()).status.adoption.unwrap();
    let mut silent_at_one = heard(None);
    silent_at_one.status.ip_address = Some("192.0.2.21".into());
    let silent = Adoptions { silent: [InfrastructureId("2".into())].into(), ..Adoptions::default() };

    assert_eq!(
        (unread.state, unread.why.as_deref()),
        (
            AdoptionState::NeedsFactoryReset,
            Some("It has no address on the LAN, and sends on a VLAN its port doesn't carry.")
        )
    );
    assert!(!shown_tagged(heard(None), &state, &Adoptions::default()).status.adoptable);
    // Heard by its LLDP alone, at no address: it may be at its factory settings, with no lease yet.
    assert_eq!(shown(heard(None), &state, &Adoptions::default()).status.adoption, None, "LLDP alone");
    assert_eq!(gs1900.state, AdoptionState::NeedsFactoryReset, "its LLDP named a model the router adopts");
    assert_eq!(
        shown_tagged(heard(Some("Example GS-8")), &state, &Adoptions::default()).status.adoption,
        None,
        "one it can't"
    );
    assert_eq!(
        shown(silent_at_one.clone(), &state, &silent).status.adoption.map(|a| a.state),
        Some(AdoptionState::NeedsFactoryReset)
    );
    assert_eq!(shown(silent_at_one, &state, &Adoptions::default()).status.adoption, None, "not read yet");
}

#[test]
fn one_under_way_is_adopting_one_failed_says_why_and_one_adopted_shows_its_password() {
    let mut adoptions = surveyed(Ok(()), Some(FIRMWARE));
    adoptions.running = Some((InfrastructureId("2".into()), JobId("7".into())));
    let adopting = shown(switch("GS1900-10HP"), &State::default(), &adoptions).status.adoption.unwrap();
    assert_eq!((adopting.state, adopting.job), (AdoptionState::Adopting, Some(JobId("7".into()))));

    adoptions.running = None;
    adoptions.surveys.clear();
    adoptions.ended.insert(InfrastructureId("2".into()), (JobId("7".into()), Some("Setting its ports failed.".into())));
    let failed = shown(switch("GS1900-10HP"), &State::default(), &adoptions).status.adoption.unwrap();
    assert_eq!((failed.state, failed.why.as_deref()), (AdoptionState::Failed, Some("Setting its ports failed.")));

    let mut state = State::default();
    adopt(&mut state, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    adoptions.ended.insert(InfrastructureId("2".into()), (JobId("7".into()), None));
    let adopted = shown(switch("GS1900-10HP"), &state, &adoptions).status.adoption.unwrap();
    assert_eq!(adopted.state, AdoptionState::Adopted);
}

#[test]
fn an_admin_password_has_sixteen_characters_with_a_letter_and_a_digit() {
    let mut n = 0;
    // Digits alone at first: drawn again until it has a letter too.
    let password = admin_password(|len| {
        n += 1;
        if n <= PASSWORD_LENGTH { len - 1 } else { n % len }
    });
    assert_eq!(password.len(), PASSWORD_LENGTH);
    assert!(password.chars().any(|c| c.is_ascii_digit()) && password.chars().any(|c| c.is_ascii_alphabetic()));
    assert_ne!(admin_password(crate::random::below), admin_password(crate::random::below));
}

#[test]
fn a_rollback_keeps_the_admin_password_of_every_switch_adopted_since() {
    let mut current = State::default();
    adopt(&mut current, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    let kept = kept_from(State::default(), &current);
    assert_eq!(kept.adopted, current.adopted);
}

#[test]
fn an_admin_password_never_shows_in_a_debug_print() {
    let mut state = State::default();
    adopt(&mut state, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    assert!(!format!("{state:?}").contains("k7mq2xv9pt4hn3wa"));
}

#[test]
fn vlans_are_named_for_the_infrastructure_network_and_their_group() {
    assert_eq!(vlan_name(99, 99), "infrastructure");
    assert_eq!(vlan_name(20, 99), "wrenway-20");
}

#[test]
fn a_port_s_memberships_follow_its_role_and_leave_the_rest_alone() {
    use gs1900::memberships;
    let roles = BTreeMap::from([(1, PortRole::Trunk), (2, PortRole::Untagged), (3, PortRole::Disabled)]);
    let mut all = vec![0u8; 128];
    all[0] = 0xff;
    all[124] = 0x01;
    // The LAN: the trunk and the untagged port untagged; the disabled port and the LAGs as they were.
    let (egress, untagged) = memberships(&all, &all, &roles, 1);
    assert_eq!((egress[0], untagged[0], egress[124]), (0xff, 0xff, 0x01));
    // Another VLAN: the trunk tagged, the untagged port out of it, the disabled one as it was.
    let (egress, untagged) = memberships(&all, &all, &roles, 10);
    assert_eq!((egress[0], untagged[0]), (0b1011_1111, 0b0011_1111));
}

/// Switch `id` named `name`, a fresh GS1900, at its own hardware address.
fn named(id: &str, name: &str) -> Infrastructure {
    let mut item = switch("GS1900-10HP");
    item.id = InfrastructureId(id.into());
    item.spec.name = name.into();
    item.status.hardware_address = Some(format!("02:00:00:00:00:2{id}"));
    item
}

/// Both surveyed fresh, on tested firmware.
fn both_fresh() -> Adoptions {
    let fresh = || Survey { firmware: Some(FIRMWARE.into()), fresh: Ok(()) };
    Adoptions {
        surveys: BTreeMap::from([(InfrastructureId("1".into()), fresh()), (InfrastructureId("2".into()), fresh())]),
        ..Adoptions::default()
    }
}

/// The hall switch and the desk switch, annotated in `wiring`: their adoption states and whys.
fn in_a_chain(
    hall: Infrastructure,
    adoptions: &Adoptions,
    wiring: &crate::wiring::Wiring,
) -> [(AdoptionState, Option<String>, bool); 2] {
    let mut items = [hall, named("2", "Desk switch")];
    annotate(&mut items, &State::default(), adoptions, &BTreeSet::new(), wiring);
    items.map(|i| {
        let adoption = i.status.adoption.unwrap();
        (adoption.state, adoption.why, i.status.adoptable)
    })
}

#[test]
fn in_a_chain_the_switch_nearest_the_router_is_offered_first_and_the_next_once_it_passed_its_check() {
    let chain = wired(&["1", "2"], &[]);
    let [hall, desk] = in_a_chain(named("1", "Hall switch"), &both_fresh(), &chain);
    assert_eq!(hall, (AdoptionState::Offered, None, true));
    assert_eq!(desk, (AdoptionState::AfterAnother, Some("Adopt Hall switch first.".into()), false));

    let mut adopted = named("1", "Hall switch");
    adopted.status.check = Some(crate::resources::Check::Passed);
    let [_, desk] = in_a_chain(adopted, &both_fresh(), &chain);
    assert_eq!(desk, (AdoptionState::Offered, None, true), "the hall switch passed its check");

    // One set up by hand that hasn't passed its check yet, which the router doesn't adopt.
    let mut by_hand = named("1", "Hall switch");
    by_hand.status.model = Some("Example GS-8".into());
    let mut items = [by_hand, named("2", "Desk switch")];
    annotate(&mut items, &State::default(), &both_fresh(), &BTreeSet::new(), &chain);
    let desk = items[1].status.adoption.as_ref().unwrap();
    assert_eq!((desk.state, desk.why.as_deref()), (AdoptionState::AfterAnother, Some("Set up Hall switch first.")));
}

#[test]
fn while_a_switch_on_the_same_box_port_is_placed_nowhere_none_there_is_offered() {
    let [hall, desk] = in_a_chain(named("1", "Hall switch"), &both_fresh(), &wired(&["1"], &["2"]));
    let wait = |what: &str| {
        (AdoptionState::Placing, Some(format!("Wait while the router finds where {what} is cabled.")), false)
    };
    assert_eq!(hall, wait("Desk switch"));
    assert_eq!(desk, wait("it"));
}
