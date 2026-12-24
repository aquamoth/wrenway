//! Adoption, as pure decisions: which switch is offered and why not, the password it gets, and
//! what a rollback keeps. Uses only synthetic test models — the core knows no real model.

use std::collections::BTreeMap;

use super::*;
use crate::resources::{InfrastructureStatus, ItemSpec as Spec};

const MODEL: &str = "ExampleSwitch-10";
const SIBLING: &str = "ExampleSwitch-24";
const FIRMWARE: &str = "V2.90(TEST.3) | 10/05/2026";
const FACTORY: Factory = Factory { name: "ExampleSwitch", location: "Location", contact: "Contact" };

fn catalog() -> Catalog {
    let mut confirmed = ModelSpec::confirmed(ModelPattern::exact(MODEL), DeviceKind::Switch, &["V2.90(TEST.3)"]);
    confirmed.mac_authentication = MacAuthSupport::Unsupported;
    let mut sibling = ModelSpec::untested_sibling(ModelPattern::prefix("ExampleSwitch"), DeviceKind::Switch);
    sibling.mac_authentication = MacAuthSupport::Unsupported;
    Catalog::from_manifests(vec![DriverManifest {
        admin_user: Some("admin".into()),
        ..DriverManifest::new("example-switch", vec![confirmed, sibling])
    }])
}

fn switch(model: &str) -> Infrastructure {
    Infrastructure {
        id: InfrastructureId("2".into()),
        spec: Spec {
            kind: InfrastructureKind::Switch,
            name: "Hall switch".into(),
            black_hole: Some(false),
            trusted: Some(true),
            poe_off: Vec::new(),
        },
        status: InfrastructureStatus {
            shown: true,
            waits_for: None,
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
            dhcp_server: false,
        },
    }
}

fn surveyed(fresh: Result<(), String>, firmware: Option<&str>) -> Adoptions {
    Adoptions {
        surveys: BTreeMap::from([(
            InfrastructureId("2".into()),
            Survey { firmware: firmware.map(Into::into), deferred: false, fresh },
        )]),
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
    annotate(&mut items, state, adoptions, &BTreeSet::new(), &wired(&["2"], &[]), &no_plan(), &catalog());
    let [item] = items;
    item
}

fn shown_tagged(item: Infrastructure, state: &State, adoptions: &Adoptions) -> Infrastructure {
    let mut items = [item];
    annotate(
        &mut items,
        state,
        adoptions,
        &BTreeSet::from(["02:00:00:00:00:21".to_string()]),
        &wired(&["2"], &[]),
        &no_plan(),
        &catalog(),
    );
    let [item] = items;
    item
}

/// A plan with no item in it.
fn no_plan() -> Plan {
    crate::plan::plan(crate::plan::Facts {
        wiring: &crate::wiring::Wiring::default(),
        reported: &[],
        vlans: &[],
        infrastructure: None,
        radius_server: None,
        radius_secret: None,
        snmp_community: None,
        accepted: &[],
        black_holed: &[],
        following: &[],
        wifi_refused: None,
    })
}

fn factory_signs() -> FactorySigns {
    FactorySigns {
        public_writes: Some(true),
        communities: vec!["public".into()],
        vlans: vec![1],
        pvids: [1].into(),
        name: Some("ExampleSwitch".into()),
        location: Some("Location".into()),
        contact: Some("Contact".into()),
    }
}

#[test]
fn a_switch_is_fresh_only_with_every_factory_sign() {
    assert_eq!(factory_signs().fresh(&FACTORY), Ok(()));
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
        let not = signs.fresh(&FACTORY).unwrap_err();
        assert!(not.starts_with("It isn't at its factory settings: ") && not.contains(why), "{not}");
    }
}

#[test]
fn a_trusted_cabled_fresh_confirmed_switch_on_tested_firmware_is_offered() {
    let item = shown(switch(MODEL), &State::default(), &surveyed(Ok(()), Some(FIRMWARE)));
    let adoption = item.status.adoption.unwrap();
    assert_eq!(adoption.state, AdoptionState::Offered);
    assert_eq!(adoption.firmware.as_deref(), Some(FIRMWARE));
    assert_eq!(adoption.user.as_deref(), Some("admin"));
    assert!(item.status.adoptable);
}

#[test]
fn nothing_else_is_offered() {
    let adoptions = surveyed(Ok(()), Some(FIRMWARE));
    let state = State::default();
    let mut untrusted = switch(MODEL);
    untrusted.spec.trusted = Some(false);
    let mut black_hole = switch(MODEL);
    black_hole.spec.black_hole = Some(true);
    let mut over_wifi = switch(MODEL);
    over_wifi.status.over_wifi = true;
    let mut access_point = switch(MODEL);
    access_point.spec.kind = InfrastructureKind::AccessPoint;
    for item in [untrusted, black_hole, over_wifi, access_point, switch("Example GS-8")] {
        let item = shown(item, &state, &adoptions);
        assert_eq!(item.status.adoption, None, "{item:?}");
        assert!(!item.status.adoptable);
    }
    assert_eq!(shown(switch(MODEL), &state, &Adoptions::default()).status.adoption, None);
}

#[test]
fn one_not_fresh_needs_a_factory_reset_and_untested_firmware_or_sibling_is_offered_with_a_warning() {
    let state = State::default();
    let not_fresh =
        shown(switch(MODEL), &state, &surveyed(Err("It isn't at its factory settings.".into()), Some(FIRMWARE)));
    let adoption = not_fresh.status.adoption.unwrap();
    assert_eq!(
        (adoption.state, adoption.why.as_deref()),
        (AdoptionState::NeedsFactoryReset, Some("It isn't at its factory settings."))
    );
    assert!(!not_fresh.status.adoptable);

    let untested = shown(switch(MODEL), &state, &surveyed(Ok(()), Some("V2.80(TEST.1) | 01/02/2024")));
    let adoption = untested.status.adoption.unwrap();
    assert_eq!(adoption.state, AdoptionState::Offered);
    let warning = adoption.untested.expect("untested firmware warning");
    assert_eq!(warning.kind, UntestedKind::UntestedFirmware);
    assert_eq!(warning.warning, "Untested firmware (V2.80(TEST.1)): adopt anyway, or set it up by hand.");
    assert!(untested.status.adoptable);

    let sibling = shown(switch(SIBLING), &state, &surveyed(Ok(()), Some(FIRMWARE)));
    let sibling_adoption = sibling.status.adoption.as_ref().unwrap();
    assert_eq!(sibling_adoption.state, AdoptionState::Offered);
    assert_eq!(
        sibling_adoption.untested.as_ref().map(|u| (u.kind, u.warning.as_str())),
        Some((UntestedKind::UntestedModel, "Untested model: adopt anyway, or set it up by hand."))
    );
    assert!(sibling.status.adoptable);

    let own = Adoptions { own: [InfrastructureId("2".into())].into(), ..Adoptions::default() };
    let set_up = shown(switch(MODEL), &state, &own).status.adoption.unwrap();
    assert_eq!(set_up.state, AdoptionState::NeedsFactoryReset);
    assert_eq!(set_up.why.as_deref(), Some("It is set up already."));

    let silent = Adoptions { silent: [InfrastructureId("2".into())].into(), ..Adoptions::default() };
    let quiet = shown(switch(MODEL), &state, &silent).status.adoption.unwrap();
    assert_eq!(
        (quiet.state, quiet.why.as_deref()),
        (AdoptionState::NeedsFactoryReset, Some("It doesn't answer at its factory settings."))
    );
    let mut offline = switch(MODEL);
    offline.status.online = false;
    assert_eq!(shown(offline, &state, &silent).status.adoption, None);
}

#[test]
fn a_switch_nothing_could_read_heard_tagged_at_no_address_or_silent_at_one_needs_a_factory_reset_whatever_its_model() {
    let state = State::default();
    let heard = |model: Option<&str>| {
        let mut item = switch("unknown");
        item.status.model = model.map(Into::into);
        item.status.ip_address = None;
        item.status.online = true;
        item
    };

    let unread = shown_tagged(heard(None), &state, &Adoptions::default()).status.adoption.unwrap();
    let known = shown_tagged(heard(Some(MODEL)), &state, &Adoptions::default()).status.adoption.unwrap();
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
    assert_eq!(shown(heard(None), &state, &Adoptions::default()).status.adoption, None, "LLDP alone");
    assert_eq!(known.state, AdoptionState::NeedsFactoryReset, "its LLDP named a model the router adopts");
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

/// The adoption of item 2, under way.
fn running() -> Running {
    Running { item: InfrastructureId("2".into()), job: JobId("7".into()), what: Work::Adopts }
}

#[test]
fn one_under_way_is_adopting_one_failed_says_why_and_one_adopted_shows_its_password() {
    let mut adoptions = surveyed(Ok(()), Some(FIRMWARE));
    adoptions.running = Some(running());
    let adopting = shown(switch(MODEL), &State::default(), &adoptions).status.adoption.unwrap();
    assert_eq!((adopting.state, adopting.job), (AdoptionState::Adopting, Some(JobId("7".into()))));

    adoptions.running = None;
    adoptions.surveys.clear();
    adoptions.ended.insert(InfrastructureId("2".into()), (JobId("7".into()), Some("Setting its ports failed.".into())));
    let failed = shown(switch(MODEL), &State::default(), &adoptions).status.adoption.unwrap();
    assert_eq!((failed.state, failed.why.as_deref()), (AdoptionState::Failed, Some("Setting its ports failed.")));

    let mut state = State::default();
    adopt(&mut state, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    adoptions.ended.insert(InfrastructureId("2".into()), (JobId("7".into()), None));
    let adopted = shown(switch(MODEL), &state, &adoptions).status.adoption.unwrap();
    assert_eq!(adopted.state, AdoptionState::Adopted);
}

#[test]
fn while_one_is_adopted_every_other_waits_for_it_by_name() {
    let other = |id: &str, address: &str| {
        let mut item = switch(MODEL);
        item.id = InfrastructureId(id.into());
        item.spec.name = format!("Switch {id}");
        item.status.hardware_address = Some(address.into());
        item
    };
    let mut state = State::default();
    state.retries.insert("02:00:00:00:00:24".into(), retry("k7mq2xv9pt4hn3wa"));
    let mut adoptions = surveyed(Ok(()), Some(FIRMWARE));
    let fresh = Survey { firmware: Some(FIRMWARE.into()), deferred: false, fresh: Ok(()) };
    adoptions.surveys.insert(InfrastructureId("3".into()), fresh);
    adoptions.ended.insert(InfrastructureId("4".into()), (JobId("6".into()), Some("It failed.".into())));
    let annotated = |adoptions: &Adoptions| {
        let mut items = [
            switch(MODEL),
            other("3", "02:00:00:00:00:23"),
            other("4", "02:00:00:00:00:24"),
            other("5", "02:00:00:00:00:25"),
        ];
        let wiring = crate::wiring::Wiring {
            links: ["2", "3", "4", "5"].iter().flat_map(|id| wired(&[id], &[]).links).collect(),
            ..crate::wiring::Wiring::default()
        };
        annotate(&mut items, &state, adoptions, &BTreeSet::new(), &wiring, &no_plan(), &catalog());
        items.map(|item| item.status.adoption.map(|a| (a.state, a.retry, a.waits)))
    };

    // Each may be adopted, or tried again, alone.
    let [hall, offered, failed, unknown] = annotated(&adoptions);
    assert_eq!(hall, Some((AdoptionState::Offered, false, None)));
    assert_eq!(offered, Some((AdoptionState::Offered, false, None)));
    assert_eq!(failed, Some((AdoptionState::Failed, true, None)));
    assert_eq!(unknown, None);

    adoptions.running = Some(running());
    let [hall, offered, failed, _] = annotated(&adoptions);
    let wait = Some("Wait while the router adopts Hall switch.".to_string());
    assert_eq!(hall, Some((AdoptionState::Adopting, false, None)));
    assert_eq!(offered, Some((AdoptionState::Offered, false, wait.clone())));
    assert_eq!(failed, Some((AdoptionState::Failed, true, wait)));
}

#[test]
fn an_adopted_one_that_refused_the_kept_password_is_offered_again_as_if_never_adopted() {
    let id = InfrastructureId("2".into());
    let mut state = State::default();
    adopt(&mut state, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    // Refused, it is still adopted until the router stops signing in with that password (#296).
    let mut adoptions =
        Adoptions { refused: BTreeMap::from([(id.clone(), "It refuses.".into())]), ..Adoptions::default() };
    assert_eq!(shown(switch(MODEL), &state, &adoptions).status.adoption.unwrap().state, AdoptionState::Adopted);

    // Shut out: read without it, it tells what one never adopted tells.
    adoptions.shut_out.insert("02:00:00:00:00:21".into(), ShutOut::Refused);
    assert_eq!(kept(&state, &adoptions, &id, "02:00:00:00:00:21"), None);
    let refused = shown(switch(MODEL), &state, &adoptions).status.adoption.unwrap();
    assert_eq!((refused.state, refused.why.as_deref()), (AdoptionState::NeedsFactoryReset, Some("It refuses.")));
    adoptions.refused.clear();
    for deferred in [false, true] {
        adoptions.surveys.insert(id.clone(), Survey { firmware: Some(FIRMWARE.into()), deferred, fresh: Ok(()) });
        let offered = shown(switch(MODEL), &state, &adoptions);
        let adoption = offered.status.adoption.unwrap();
        assert_eq!((adoption.state, adoption.why.as_deref()), (AdoptionState::Offered, Some("Adopt it again.")));
        assert!(offered.status.adoptable && adoption.radio.is_none() && adoption.ports.is_none());
    }

    // Adopted again: as adopted, and signed in to.
    adoptions.shut_out.clear();
    adoptions.own.insert(id);
    assert_eq!(shown(switch(MODEL), &state, &adoptions).status.adoption.unwrap().state, AdoptionState::Adopted);
}

#[test]
fn an_admin_password_has_sixteen_characters_with_a_letter_and_a_digit() {
    let mut n = 0;
    let password = admin_password(|len| {
        n += 1;
        if n <= PASSWORD_LENGTH { len - 1 } else { n % len }
    });
    assert_eq!(password.len(), PASSWORD_LENGTH);
    assert!(password.chars().any(|c| c.is_ascii_digit()) && password.chars().any(|c| c.is_ascii_alphabetic()));
    assert_ne!(admin_password(crate::random::below), admin_password(crate::random::below));
    assert_eq!(admin_password_for(Some(15), crate::random::below).len(), 15);
}

#[test]
fn a_rollback_keeps_the_admin_password_of_every_switch_adopted_since() {
    let mut current = State::default();
    adopt(&mut current, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    let kept = kept_from(State::default(), &current);
    assert_eq!(kept.adopted, current.adopted);

    // Reset and adopted again since: the password it has now, not the one it had then.
    let mut older = State::default();
    adopt(&mut older, "02:00:00:00:00:21", "p3wn8tq5vx2mk9ra", None);
    assert_eq!(kept_from(older, &current).adopted, current.adopted);
}

#[test]
fn an_un_adopted_one_keeps_its_password_until_it_is_taken_up_again_or_reset() {
    let id = InfrastructureId("2".into());
    let mac = "02:00:00:00:00:21";
    let mut state = State::default();
    adopt(&mut state, mac, "k7mq2xv9pt4hn3wa", None);
    let unadopted = crate::state::InfrastructureIntent {
        name: "Hall switch".into(),
        black_hole: false,
        trusted: true,
        untrusted: false,
        poe_off: Default::default(),
        unadopted: true,
    };
    state.infrastructure.insert(id.clone(), unadopted);
    let own = Adoptions { own: BTreeSet::from([id.clone()]), ..Adoptions::default() };
    let state_of = |state: &State, adoptions: &Adoptions| {
        shown(switch(MODEL), state, adoptions).status.adoption.map(|a| (a.state, a.ports.is_some(), a.sets_poe))
    };

    // Set to nothing any more, whether it was read since or not, and its password stays.
    assert_eq!(state_of(&state, &own), Some((AdoptionState::Unadopted, false, false)));
    assert_eq!(state_of(&state, &Adoptions::default()), Some((AdoptionState::Unadopted, false, false)));
    assert_eq!(kept(&state, &own, &id, mac), None, "signed in to no more");
    assert!(state.adopted.contains_key(mac));

    // At its factory settings again, it is offered, and an adoption that fails says so.
    let fresh = Survey { firmware: Some(FIRMWARE.into()), deferred: false, fresh: Ok(()) };
    let mut reset = Adoptions { surveys: BTreeMap::from([(id.clone(), fresh)]), ..Adoptions::default() };
    assert_eq!(state_of(&state, &reset).unwrap().0, AdoptionState::Offered);
    reset.surveys.clear();
    reset.ended.insert(id.clone(), (JobId("7".into()), Some("Setting its ports failed.".into())));
    assert_eq!(state_of(&state, &reset).unwrap().0, AdoptionState::Failed);

    // Taken up again as it is.
    state.infrastructure.get_mut(&id).unwrap().unadopted = false;
    assert_eq!(state_of(&state, &own).unwrap().0, AdoptionState::Adopted);
    assert_eq!(kept(&state, &own, &id, mac).unwrap().admin_password, "k7mq2xv9pt4hn3wa");
}

#[test]
fn an_admin_password_never_shows_in_a_debug_print() {
    let mut state = State::default();
    adopt(&mut state, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    assert!(!format!("{state:?}").contains("k7mq2xv9pt4hn3wa"));
}

fn retry(password: &str) -> Retry {
    Retry {
        offered: true,
        failed_at: "reached".into(),
        why: "Wait for device on management network failed.".into(),
        places: vec![crate::state::RetryPlace { address: std::net::Ipv4Addr::new(192, 0, 2, 40), factory: None }],
        admin_password: password.into(),
        label_password: None,
        may_have_password: true,
        pin: None,
        last_seen: None,
    }
}

#[test]
fn a_rollback_or_a_restore_keeps_what_try_again_needs_as_the_devices_are_now() {
    let mut current = State::default();
    current.retries.insert("02:00:00:00:00:21".into(), retry("k7mq2xv9pt4hn3wa"));
    let mut older = State::default();
    // One since adopted, and one tried again since with another password: as they are now alone.
    older.retries.insert("02:00:00:00:00:22".into(), retry("older-one-22"));
    older.retries.insert("02:00:00:00:00:21".into(), retry("older-one-21"));
    assert_eq!(kept_from(older, &current).retries, current.retries);
}

#[test]
fn the_admin_password_try_again_keeps_never_shows_in_a_debug_print() {
    let mut state = State::default();
    state.retries.insert("02:00:00:00:00:21".into(), retry("k7mq2xv9pt4hn3wa"));
    assert!(!format!("{state:?}").contains("k7mq2xv9pt4hn3wa"));
}

#[test]
fn vlans_are_named_for_the_infrastructure_network_and_their_group() {
    assert_eq!(vlan_name(99, 99), "infrastructure");
    assert_eq!(vlan_name(20, 99), "wrenway-20");
}

fn named(id: &str, name: &str) -> Infrastructure {
    let mut item = switch(MODEL);
    item.id = InfrastructureId(id.into());
    item.spec.name = name.into();
    item.status.hardware_address = Some(format!("02:00:00:00:00:2{id}"));
    item
}

fn both_fresh() -> Adoptions {
    let fresh = || Survey { firmware: Some(FIRMWARE.into()), deferred: false, fresh: Ok(()) };
    Adoptions {
        surveys: BTreeMap::from([(InfrastructureId("1".into()), fresh()), (InfrastructureId("2".into()), fresh())]),
        ..Adoptions::default()
    }
}

fn in_a_chain(
    hall: Infrastructure,
    adoptions: &Adoptions,
    wiring: &crate::wiring::Wiring,
) -> [(AdoptionState, Option<String>, bool); 2] {
    let mut items = [hall, named("2", "Desk switch")];
    annotate(&mut items, &State::default(), adoptions, &BTreeSet::new(), wiring, &no_plan(), &catalog());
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

    let mut by_hand = named("1", "Hall switch");
    by_hand.status.model = Some("Example GS-8".into());
    let mut items = [by_hand, named("2", "Desk switch")];
    annotate(&mut items, &State::default(), &both_fresh(), &BTreeSet::new(), &chain, &no_plan(), &catalog());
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

#[test]
fn one_placed_nowhere_makes_none_wait_while_it_is_offline_or_once_it_passed_its_check() {
    let wiring = wired(&["1"], &["2"]);
    let mut gone = named("2", "Desk switch");
    gone.status.online = false;
    let mut items = [named("1", "Hall switch"), gone];
    annotate(&mut items, &State::default(), &both_fresh(), &BTreeSet::new(), &wiring, &no_plan(), &catalog());
    let hall = items[0].status.adoption.as_ref().unwrap();
    assert_eq!((hall.state, hall.why.as_deref()), (AdoptionState::Offered, None), "it is unplugged");

    let mut passed = named("2", "Desk switch");
    passed.status.check = Some(crate::resources::Check::Passed);
    let mut items = [named("1", "Hall switch"), passed];
    annotate(&mut items, &State::default(), &both_fresh(), &BTreeSet::new(), &wiring, &no_plan(), &catalog());
    let hall = items[0].status.adoption.as_ref().unwrap();
    assert_eq!((hall.state, hall.why.as_deref()), (AdoptionState::Offered, None), "it would make none wait");
}

#[test]
fn one_not_adopted_shows_no_adoption_while_it_is_offline_and_is_offered_once_it_is_back() {
    let annotated = |online: bool, wiring: &crate::wiring::Wiring| {
        let mut item = named("1", "Hall switch");
        item.status.online = online;
        let mut items = [item];
        annotate(&mut items, &State::default(), &both_fresh(), &BTreeSet::new(), wiring, &no_plan(), &catalog());
        let [item] = items;
        (item.status.adoption.map(|a| (a.state, a.why)), item.status.adoptable)
    };
    assert_eq!(annotated(false, &crate::wiring::Wiring::default()), (None, false), "offline, placed nowhere");
    assert_eq!(annotated(false, &wired(&["1"], &[])), (None, false), "offline, where it was");
    assert_eq!(annotated(true, &wired(&["1"], &[])), (Some((AdoptionState::Offered, None)), true), "back, and placed");
}

/// The hall switch, read and checked, on the box's port 2; the desk switch, which the router can't
/// read, on its port 6, linked there or (`linked` false) placed there too; and the attic switch, which
/// no link reaches, learned on the hall switch's port 6. Gives the attic switch's state and why.
fn behind_an_unread_switch(desk: Infrastructure, linked: bool) -> (AdoptionState, Option<String>) {
    use crate::resources::{ItemPort, LinkSource};
    let mut wiring = wired(&["1"], &[]);
    let six = ItemPort { item: InfrastructureId("1".into()), port: Some(6) };
    match linked {
        true => wiring.links.push(crate::wiring::Link {
            ends: [six.clone(), ItemPort { item: InfrastructureId("2".into()), port: None }],
            source: LinkSource::ForwardingTable,
            speed_mbps: None,
            both_can_mbps: None,
            signal_dbm: None,
        }),
        false => {
            wiring.learned_at.insert(InfrastructureId("2".into()), six.clone());
        }
    }
    wiring.learned_at.insert(InfrastructureId("3".into()), six);
    let mut hall = named("1", "Hall switch");
    hall.status.check = Some(crate::resources::Check::Passed);
    let mut adoptions = both_fresh();
    adoptions.surveys.insert(
        InfrastructureId("3".into()),
        Survey { firmware: Some(FIRMWARE.into()), deferred: false, fresh: Ok(()) },
    );
    let mut items = [hall, desk, named("3", "Attic switch")];
    annotate(&mut items, &State::default(), &adoptions, &BTreeSet::new(), &wiring, &no_plan(), &catalog());
    let attic = items[2].status.adoption.as_ref().unwrap();
    (attic.state, attic.why.clone())
}

#[test]
fn one_placed_no_further_than_a_port_where_a_switch_the_router_cant_read_is_comes_after_that_switch() {
    let set_up = AdoptionState::AfterAnother;
    for linked in [true, false] {
        // Set up already: its factory settings back first.
        let mut desk = named("2", "Desk switch");
        desk.status.model = Some("Example GS-8".into());
        assert_eq!(
            behind_an_unread_switch(desk, linked),
            (set_up, Some("Set up Desk switch first.".into())),
            "linked: {linked}"
        );
        // One the router adopts.
        assert_eq!(
            behind_an_unread_switch(named("2", "Desk switch"), linked),
            (set_up, Some("Adopt Desk switch first.".into())),
            "linked: {linked}"
        );
    }
    // Nothing there the router can't read: it waits while the router places it.
    let mut read = named("2", "Desk switch");
    read.spec.kind = InfrastructureKind::AccessPoint;
    assert_eq!(
        behind_an_unread_switch(read, true),
        (AdoptionState::Placing, Some("Wait while the router finds where it is cabled.".into()))
    );
}

/// The attic switch, offered, behind the hall switch's port 2, the hall switch adopted on the box's
/// port 2 by its port 4, its check failed with `failure`. Gives the attic switch's state and why, and
/// whether the hall switch still shows its failure.
fn behind_a_switch_that_failed(failure: crate::resources::CheckFailure) -> (AdoptionState, Option<String>, bool) {
    let mut state = State::default();
    adopt(&mut state, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    let mut adoptions = surveyed(Ok(()), Some(FIRMWARE));
    adoptions.surveys = BTreeMap::from([(
        InfrastructureId("3".into()),
        Survey { firmware: Some(FIRMWARE.into()), deferred: false, fresh: Ok(()) },
    )]);
    adoptions.own.insert(InfrastructureId("1".into()));
    let mut hall = named("1", "Hall switch");
    hall.status.hardware_address = Some("02:00:00:00:00:21".into());
    hall.status.check = Some(crate::resources::Check::Failed);
    hall.status.check_failure = Some(failure);
    let mut items = [hall, named("3", "Attic switch")];
    annotate(&mut items, &state, &adoptions, &BTreeSet::new(), &wired(&["1", "3"], &[]), &no_plan(), &catalog());
    let attic = items[1].status.adoption.as_ref().unwrap();
    (attic.state, attic.why.clone(), items[0].status.check_failure.is_some())
}

#[test]
fn a_switch_whose_check_failed_holds_back_only_what_is_behind_a_port_on_the_way_that_failed() {
    use crate::resources::{CheckFailure, CheckReason};
    let on = |ports: &[u32]| CheckFailure {
        reason: CheckReason::Ports,
        why: "Port isn't set up as the steps say.".into(),
        ports: ports.to_vec(),
        vlan: None,
    };
    let held = (AdoptionState::AfterAnother, Some("Check Hall switch first.".into()), true);
    // Where an unplugged access point was: off the attic switch's way.
    assert_eq!(behind_a_switch_that_failed(on(&[5])), (AdoptionState::Offered, None, true));
    // Its port to the attic switch, or its uplink.
    assert_eq!(behind_a_switch_that_failed(on(&[2, 5])), held);
    assert_eq!(behind_a_switch_that_failed(on(&[4])), held);
    // Another reason.
    assert_eq!(behind_a_switch_that_failed(CheckFailure::new(CheckReason::Public, "Turn public off.".into())), held);
}

// ---- an adopted switch follows the plan (#259) ----

/// The catalog, its confirmed model's driver setting its ports to the plan.
fn following_catalog() -> Catalog {
    let mut confirmed = ModelSpec::confirmed(ModelPattern::exact(MODEL), DeviceKind::Switch, &["V2.90(TEST.3)"]);
    confirmed.ports = PortsSupport::Follows;
    Catalog::from_manifests(vec![DriverManifest::new("example-switch", vec![confirmed])])
}

/// The hall switch adopted, its ports set by the router, the plan with its port 2 (to the attic
/// switch) a trunk and its port 4 (its uplink) one, `out_of_step` as read back; the attic switch
/// offered behind it. `set`: what the router last set the hall switch to, by `outcome`, if it did.
/// Gives the hall switch's ports and the attic switch's state and why.
fn behind_a_following_switch(
    out_of_step: &[u32],
    set: Option<Result<(), String>>,
) -> (PortsStatus, AdoptionState, Option<String>) {
    use crate::{
        plan::ItemPlan,
        state::{InfrastructureNetwork, LanSubnet},
    };
    let mut state = State {
        infrastructure_network: Some(InfrastructureNetwork { subnet: LanSubnet::slash_24(192, 0, 2), vlan: 99 }),
        ..State::default()
    };
    adopt(&mut state, "02:00:00:00:00:21", "k7mq2xv9pt4hn3wa", None);
    let hall = InfrastructureId("1".into());
    let mut plan = no_plan();
    let roles = BTreeMap::from([(2, PortRole::Trunk), (3, PortRole::Mab), (4, PortRole::Trunk)]);
    let hand_setup = crate::resources::HandSetup { vlans: vec![10, 99], ..plan.unwired.clone() };
    let out_of_step = out_of_step.iter().copied().collect();
    plan.items.insert(hall.clone(), ItemPlan { roles, hand_setup, out_of_step });
    let wiring = wired(&["1", "3"], &[]);
    let mut adoptions = surveyed(Ok(()), Some(FIRMWARE));
    adoptions.surveys = BTreeMap::from([(
        InfrastructureId("3".into()),
        Survey { firmware: Some(FIRMWARE.into()), deferred: false, fresh: Ok(()) },
    )]);
    adoptions.own.insert(hall.clone());
    if let Some(outcome) = set {
        let target = ports_plan(&state, &plan, &wiring, &hall).expect("a plan for its ports");
        adoptions.switches.insert(hall.clone(), (target, outcome));
    }
    let mut switch = named("1", "Hall switch");
    switch.status.hardware_address = Some("02:00:00:00:00:21".into());
    // Never checked, as after a restart: no check holds what is behind it.
    switch.status.check = Some(crate::resources::Check::Unchecked);
    let mut items = [switch, named("3", "Attic switch")];
    annotate(&mut items, &state, &adoptions, &BTreeSet::new(), &wiring, &plan, &following_catalog());
    let ports = items[0].status.adoption.as_ref().and_then(|a| a.ports.clone()).expect("its ports follow");
    let attic = items[1].status.adoption.as_ref().unwrap();
    (ports, attic.state, attic.why.clone())
}

#[test]
fn an_adopted_switch_whose_ports_the_router_sets_holds_back_only_while_a_port_on_the_way_isnt_set() {
    let wait = Some("Wait while the router sets Hall switch's ports.".into());
    // Never set yet, as when the core just started: under way.
    let (ports, state, why) = behind_a_following_switch(&[], None);
    assert_eq!((ports.updating, ports.failure, state, why), (true, None, AdoptionState::AfterAnother, wait.clone()));
    // Set, and read back as set: offered, though it was never checked.
    let (ports, state, why) = behind_a_following_switch(&[], Some(Ok(())));
    assert_eq!((ports.updating, state, why), (false, AdoptionState::Offered, None));
    // Its port to the attic switch reads back otherwise, as when it was just plugged in there.
    let (ports, state, why) = behind_a_following_switch(&[2], Some(Ok(())));
    assert_eq!((ports.updating, ports.ports, state, why), (true, vec![2], AdoptionState::AfterAnother, wait));
    // A port off the way: being set, but nothing waits on it.
    let (ports, state, _) = behind_a_following_switch(&[3], Some(Ok(())));
    assert_eq!((ports.updating, state), (true, AdoptionState::Offered));
}

#[test]
fn once_the_router_failed_to_set_its_ports_one_on_the_way_waits_for_the_owner_and_one_off_it_doesnt() {
    let failed = || Some(Err("Its model can't turn port 3 off.".to_string()));
    let (ports, state, why) = behind_a_following_switch(&[2], failed());
    assert_eq!(ports.failure.as_deref(), Some("Its model can't turn port 3 off."));
    assert!(!ports.updating, "no longer under way");
    assert_eq!(
        (state, why.as_deref()),
        (AdoptionState::AfterAnother, Some("Set Hall switch's ports as its steps say first."))
    );
    let (_, state, _) = behind_a_following_switch(&[3], failed());
    assert_eq!(state, AdoptionState::Offered, "only a port off the way differs");
}
