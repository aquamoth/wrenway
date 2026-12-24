//! The engine's tests: switches and access points: hand setup, the check, trust and the Black hole.

use super::*;

/// An engine that heard the switch `hall-switch` at `192.0.2.21` (`02:00:00:00:00:15`), which was
/// then set up by hand as its steps say, so it answers its check (the router's SNMP community alone,
/// read-only), before it left the network again, and the switch itself as clients see it.
pub(super) async fn with_a_switch() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
    with_a_switch_in(SqliteStore::open_in_memory().unwrap()).await
}

/// As [`with_a_switch`], on `store`.
pub(super) async fn with_a_switch_in(store: SqliteStore) -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
    let (engine, mock, answers) = hearing_in(store, vec![answering(21, 2, false, "hall-switch")]).await;
    hear(&engine, 21).await;
    super::heard::set_up_by_hand(&engine, &answers, 21);
    engine.observed(presence("02:00:00:00:00:15", false)).await.unwrap();
    let switch = found_items(&engine).pop().unwrap();
    (engine, mock, switch)
}

pub(super) fn infrastructure_patch(
    name: Option<&str>,
    black_hole: Option<bool>,
    trusted: Option<bool>,
) -> InfrastructureSpecPatch {
    InfrastructureSpecPatch { name: name.map(Into::into), black_hole, trusted, ..InfrastructureSpecPatch::default() }
}

/// The reachability area before Activate with these addresses in the Infrastructure network, and
/// nobody in the setup group.
pub(super) fn in_infrastructure_before_activate(items: &[&str]) -> Reachability {
    let mut area = in_setup(&[]);
    area.groups[3].devices = items.iter().map(|d| d.to_string()).collect();
    area
}

/// The built-in groups that route (see [`routed`]), with these addresses in the Infrastructure
/// network.
pub(super) fn routed_with_infrastructure(items: &[&str]) -> Vec<AccessGroup> {
    let mut groups = routed(&[], &[], &[]);
    groups[3].devices = items.iter().map(|d| d.to_string()).collect();
    groups
}

#[tokio::test]
pub(super) async fn a_switch_heard_is_trusted_by_cable_with_its_steps_and_in_the_infrastructure_network_before_activate_and_after()
 {
    let (engine, mock, switch) = with_a_switch().await;

    assert_eq!((switch.spec.black_hole, switch.spec.trusted), (Some(false), Some(true)), "trusted at once (#203)");
    assert!(!switch.status.over_wifi);
    assert!(switch.status.hand_setup.is_some(), "its steps at once");
    assert_eq!(mock.reachability(), Some(in_infrastructure_before_activate(&["02:00:00:00:00:15"])));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])), "never throttled");
    let checked = engine.check(&switch.id).await.unwrap();
    assert_eq!(checked.status.check, Some(crate::resources::Check::Passed), "checked with no Trust first");
    let served = mock.dhcp().unwrap();
    let served =
        served.groups.iter().find(|g| g.id == GroupId::infrastructure().0).expect("the Infrastructure network");
    assert_eq!(
        served.devices,
        ["02:00:00:00:00:15"],
        "served from its subnet from the moment it is found, so it changes no address at Trust (#201)"
    );

    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();

    let area = activated_area(routed_with_infrastructure(&["02:00:00:00:00:15"]), &[]);
    assert_eq!(mock.reachability(), Some(area));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));
}

#[tokio::test]
pub(super) async fn a_stored_trusted_false_counts_for_nothing_by_cable() {
    let (engine, mock, switch) = with_a_switch().await;
    // An intent stored before #203, when the owner renamed it and nobody trusted it.
    let mut state = engine.store().state().unwrap();
    let intent = state::InfrastructureIntent {
        name: "Hall switch".into(),
        black_hole: false,
        trusted: false,
        untrusted: false,
        poe_off: Default::default(),
        unadopted: false,
    };
    state.infrastructure.insert(switch.id.clone(), intent);
    engine.store().save_state(&state).unwrap();

    let item = engine.infrastructure_item(&switch.id).unwrap();
    assert_eq!((item.spec.name.as_str(), item.spec.trusted), ("Hall switch", Some(true)));
    mock.clear_calls();

    let trust = infrastructure_patch(None, None, Some(true));
    assert_eq!(engine.update_infrastructure(&switch.id, &trust, None).await.unwrap(), item, "trusted already");
    assert_eq!(mock.calls(), vec![], "nothing changed");
}

#[tokio::test]
pub(super) async fn a_switch_reached_by_cable_is_untrusted_on_request_as_a_risky_change_its_port_loses_the_trunk_and_trust_brings_it_back()
 {
    use super::wiring::heard;
    let (engine, mock, switch) = with_a_switch().await;
    let trunks = |mock: &MockHal| mock.networks().expect("the networks area").trunks;
    engine.observed(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)])).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    assert_eq!(trunks(&mock), [3]);

    let untrust = infrastructure_patch(None, None, Some(false));
    let item = engine.update_infrastructure(&switch.id, &untrust, root()).await.unwrap();

    assert_eq!(item.spec.trusted, Some(false));
    assert_eq!(item.status.hand_setup, None, "no steps while it is untrusted (#191)");
    assert_eq!(trunks(&mock), Vec::<u32>::new(), "its port loses the trunk");
    assert_eq!(mock.rate_limits(), Some(throttled(&["02:00:00:00:00:15"])), "Untrusted's rules for its own traffic");
    assert_eq!(summaries(&engine).last().unwrap(), "Untrusted switch \"hall-switch\"");
    let window = engine.confirm_window().unwrap().expect("a risky change: it may cut off what is behind it");
    engine.confirm(window.id, window.id, root()).await.unwrap();

    // Heard again, by its presence, its ports and over SNMP, it stays untrusted.
    hear(&engine, 21).await;
    engine.observed(heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:01", 3)])).await.unwrap();
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap().spec.trusted, Some(false));
    assert_eq!(trunks(&mock), Vec::<u32>::new());

    let trust = infrastructure_patch(None, None, Some(true));
    let item = engine.update_infrastructure(&switch.id, &trust, root()).await.unwrap();
    assert_eq!(item.spec.trusted, Some(true));
    assert!(item.status.hand_setup.is_some());
    assert_eq!(trunks(&mock), [3]);
    assert_eq!(engine.confirm_window().unwrap(), None, "trusting it again cuts nobody off");
    assert!(!engine.store().state().unwrap().infrastructure[&switch.id].untrusted);
}

#[tokio::test]
pub(super) async fn a_switch_reached_by_cable_the_owner_untrusted_stays_untrusted_after_a_restart() {
    use super::wiring::heard;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let id = {
        let (engine, _, switch) = with_a_switch_in(SqliteStore::open(&path).unwrap()).await;
        let untrust = infrastructure_patch(None, None, Some(false));
        assert_eq!(engine.update_infrastructure(&switch.id, &untrust, None).await.unwrap().spec.trusted, Some(false));
        switch.id
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    mock.report(heard(&[("02:00:00:00:00:15", 3)]));
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    hear(&engine, 21).await;

    assert_eq!(engine.infrastructure_item(&id).unwrap().spec.trusted, Some(false));
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:15"])), "in the setup group until Activate");
    assert_eq!(mock.networks().unwrap().trunks, Vec::<u32>::new());
}

#[tokio::test]
pub(super) async fn one_reached_over_wifi_is_not_trusted_yet_and_in_the_setup_group_at_the_hal_until_activate_then_untrusted()
 {
    let (engine, mock, switch) = with_a_switch().await;
    engine.reached_over_wifi(&switch.id).await;
    let switch = engine.infrastructure_item(&switch.id).unwrap();

    assert_eq!(switch.spec.black_hole, Some(false));
    assert_eq!(switch.spec.trusted, Some(false));
    assert!(switch.status.over_wifi);
    assert_eq!(switch.status.hand_setup, None, "no steps before it is trusted (#191)");
    assert_eq!(switch.status.check, Some(crate::resources::Check::Unchecked));
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:15"])));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));

    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();

    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &["02:00:00:00:00:15"]), &[])));
    assert_eq!(mock.rate_limits(), Some(throttled(&["02:00:00:00:00:15"])));
}

#[tokio::test]
pub(super) async fn a_switch_is_reachable_while_the_hal_sees_its_hardware_address_and_each_change_is_announced() {
    let (engine, mock, switch) = with_a_switch().await;
    assert!(!switch.status.online, "it left");
    mock.clear_calls();
    let mut live = engine.subscribe();

    engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();
    let first = live.try_recv();
    let Ok(Changed::Infrastructure(item)) = first else { panic!("the switch was announced: {first:?}") };
    assert!(item.status.online);
    assert_eq!(found_items(&engine), [item]);
    // Trusted by cable, it answers on the LAN untagged until its last step moves it (#199, #203).
    let Ok(Changed::Anomalies(anomalies)) = live.try_recv() else { panic!("its management is untagged") };
    assert_eq!(anomalies.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["management_vlan:1"]);

    engine.observed(presence("02:00:00:00:00:15", false)).await.unwrap();
    let first = live.try_recv();
    let Ok(Changed::Infrastructure(item)) = first else { panic!("the switch was announced: {first:?}") };
    assert!(!item.status.online);
    let Ok(Changed::Anomalies(anomalies)) = live.try_recv() else { panic!("offline, it answers nowhere") };
    assert_eq!(anomalies, vec![]);
    assert!(live.try_recv().is_err(), "and nothing else");
    assert_eq!(mock.calls(), vec![], "nothing the HAL is handed depends on it");
}

#[tokio::test]
pub(super) async fn when_the_hal_goes_away_a_switch_is_unreachable_until_a_hal_sees_it_again() {
    let (engine, _mock, switch) = with_a_switch().await;
    engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();
    let mut live = engine.subscribe();

    engine.disconnected().await;
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let items: Vec<_> =
        announced.iter().filter_map(|c| if let Changed::Infrastructure(i) = c { Some(i) } else { None }).collect();
    let items: Vec<_> = items.into_iter().filter(|i| i.id == switch.id).collect();
    assert_eq!(items.len(), 1, "the switch was announced: {announced:?}");
    assert!(!items[0].status.online, "nobody sees it now");

    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    assert!(!found_items(&engine)[0].status.online, "what the last HAL saw is forgotten");
}

#[tokio::test]
pub(super) async fn trust_needs_no_check_and_makes_it_reported_and_only_then_is_it_checked() {
    let (engine, _mock, switch) = with_a_switch().await;
    // Reached over Wi-Fi, so it waits for the owner's trust (#203).
    engine.reached_over_wifi(&switch.id).await;

    let Err(Error::Refused(refusal)) = engine.check(&switch.id).await else { panic!("refused") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "not_trusted"));
    assert_eq!(refusal.message(), "\"hall-switch\" isn't trusted yet: trust it first, then check its settings.");
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap().status.check, Some(crate::resources::Check::Unchecked));

    let mut live = engine.subscribe();
    let trust = infrastructure_patch(None, None, Some(true));
    let trusted = engine.update_infrastructure(&switch.id, &trust, None).await.unwrap();
    assert_eq!(trusted.spec.trusted, Some(true));
    assert_eq!(trusted.status.check, Some(crate::resources::Check::Unchecked), "not checked yet");
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap(), trusted);
    assert_eq!(live.try_recv().unwrap(), Changed::Infrastructure(trusted));
    let Ok(Changed::SpeedTests(tests)) = live.try_recv() else { panic!("one trusted has a speed test") };
    assert!(tests.iter().any(|test| test.id == switch.id.0), "{tests:?}");

    let checked = engine.check(&switch.id).await.unwrap();
    assert_eq!(checked.status.check, Some(crate::resources::Check::Passed));
    assert_eq!(live.try_recv().unwrap(), Changed::Infrastructure(checked.clone()), "clients hear it");
}

#[tokio::test]
pub(super) async fn a_check_fails_when_nothing_answers_at_its_address_or_something_else_does() {
    let (engine, _mock, switch) = with_a_switch().await;
    let at = "2030-01-01T00:00:00Z".parse().unwrap();
    let elsewhere = |mac: &str, ip: [u8; 4]| crate::snmp::Found {
        ip_address: ip.into(),
        hardware_address: mac.into(),
        kind: Some(state::InfrastructureKind::AccessPoint),
        name: None,
        model: None,
    };
    // An access point that no longer answers at 192.0.2.30, and one whose address the switch took.
    let gone = engine
        .store()
        .record_infrastructure(
            &elsewhere("02:00:00:00:00:30", [192, 0, 2, 30]),
            state::InfrastructureKind::AccessPoint,
            at,
        )
        .unwrap();
    let moved = engine
        .store()
        .record_infrastructure(
            &elsewhere("02:00:00:00:00:31", [192, 0, 2, 21]),
            state::InfrastructureKind::AccessPoint,
            at,
        )
        .unwrap();

    let trust = infrastructure_patch(None, None, Some(true));
    for id in [&gone.id, &moved.id, &switch.id] {
        engine.update_infrastructure(id, &trust, None).await.unwrap();
    }
    for item in [gone, moved] {
        let checked = engine.check(&item.id).await.unwrap();
        assert_eq!(checked.status.check, Some(crate::resources::Check::Failed), "{}", item.hardware_address);
        assert_eq!(checked.spec.trusted, Some(true), "it stays trusted");
    }
    assert_eq!(engine.check(&switch.id).await.unwrap().status.check, Some(crate::resources::Check::Passed));
    let Err(Error::Refused(refusal)) = engine.check(&InfrastructureId("9".into())).await else { panic!() };
    assert_eq!(refusal.code(), "no_such_infrastructure");
}

#[tokio::test]
pub(super) async fn a_switch_is_named_in_place_and_sent_to_the_black_hole_which_black_holes_it_at_the_hal_from_activate()
 {
    let (engine, mock, switch) = with_a_switch().await;

    let named = infrastructure_patch(Some("Hall switch"), None, None);
    assert_eq!(engine.update_infrastructure(&switch.id, &named, None).await.unwrap().spec.name, "Hall switch");
    let holed = infrastructure_patch(None, Some(true), None);
    let holed = engine.update_infrastructure(&switch.id, &holed, None).await.unwrap();

    assert_eq!(holed.spec.black_hole, Some(true));
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:15"])), "nobody is black-holed before Activate");
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &["02:00:00:00:00:15"])));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));

    let out = infrastructure_patch(None, Some(false), None);
    engine.update_infrastructure(&switch.id, &out, root()).await.unwrap();
    assert_eq!(
        mock.reachability().unwrap().groups,
        routed_with_infrastructure(&["02:00:00:00:00:15"]),
        "trusted by cable"
    );
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap().spec.name, "Hall switch");
}

#[tokio::test]
pub(super) async fn after_activate_a_change_to_a_switch_is_a_revision_and_a_rollback_brings_back_what_it_was() {
    let (engine, _mock, switch) = with_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();

    // Reached over Wi-Fi, so it waits for the owner's trust (#203).
    engine.reached_over_wifi(&switch.id).await;
    let both = infrastructure_patch(Some("Hall switch"), None, Some(true));
    engine.update_infrastructure(&switch.id, &both, root()).await.unwrap();

    assert_eq!(summaries(&engine).last().unwrap(), "Renamed switch \"hall-switch\" to \"Hall switch\" and trusted it");
    let mut live = engine.subscribe();
    engine.roll_back(RevisionId(1), root(), None).await.unwrap();
    let item = engine.infrastructure_item(&switch.id).unwrap();
    assert_eq!((item.spec.name.as_str(), item.spec.trusted), ("hall-switch", Some(false)));
    let mut heard = Vec::new();
    while let Ok(changed) = live.try_recv() {
        heard.push(changed);
    }
    assert!(heard.contains(&Changed::Infrastructure(item)), "clients hear it as it is again");
}

#[tokio::test]
pub(super) async fn an_access_point_that_asked_for_an_address_is_no_device_once_it_answers_as_one() {
    let (engine, mock, _) = hearing(vec![answering(22, 78, true, "attic-ap")]).await;
    engine.observed(lease("02:00:00:00:00:16", "attic-ap")).await.unwrap();
    assert_eq!(engine.devices().unwrap().len(), 1);
    let mut live = engine.subscribe();

    hear(&engine, 22).await;

    assert_eq!(engine.devices().unwrap(), vec![]);
    assert_eq!(found_items(&engine).len(), 1);
    let mut heard = Vec::new();
    while let Ok(changed) = live.try_recv() {
        heard.push(changed);
    }
    assert!(heard.contains(&Changed::Devices(vec![])), "clients drop it from the devices");
    // At the HAL it is placed once, as infrastructure: trusted by cable, in the Infrastructure network (#203).
    assert_eq!(mock.reachability(), Some(in_infrastructure_before_activate(&["02:00:00:00:00:16"])));
    // Its next lease is no device's either: it is where the access point is now.
    let mut live = engine.subscribe();
    engine.observed(lease("02:00:00:00:00:16", "attic-ap")).await.unwrap();
    let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("clients hear the access point") };
    assert_eq!(item.status.ip_address, Some("192.0.2.10".into()));
    assert_eq!(engine.devices().unwrap(), vec![]);
}

// ---- trust goes outward, one hop at a time (#175) ----

/// An engine that heard the hall switch (`02:00:00:00:00:15`) and the attic access point
/// (`02:00:00:00:00:16`) on the box's port 3, nobody trusting either (both once reached over Wi-Fi,
/// so trust is the owner's, #203), the access point on the switch's port 2 as the switch's reading
/// tells, and both as clients first saw them.
async fn an_access_point_behind_a_switch() -> (Arc<Engine>, Arc<MockHal>, Infrastructure, Infrastructure) {
    use crate::readings::{ItemReading, Learned, ReadPort};
    let (engine, mock, _) =
        hearing(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
    hear(&engine, 21).await;
    hear(&engine, 22).await;
    let items = found_items(&engine);
    let switch = items.iter().find(|i| i.spec.name == "hall-switch").unwrap().clone();
    let access_point = items.iter().find(|i| i.spec.name == "attic-ap").unwrap().clone();
    let learned = |entries: &[(&str, u32)]| {
        entries.iter().map(|(a, port)| Learned { hardware_address: a.to_string(), port: *port }).collect()
    };
    let reading = ItemReading {
        ports: (1..=4)
            .map(|port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false })
            .collect(),
        learned: learned(&[("02:00:00:00:00:16", 2), ("02:00:00:00:ff:fe", 4)]),
        ..ItemReading::default()
    };
    engine.readings().items.insert(switch.id.clone(), reading);
    engine.observed(super::wiring::heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:16", 3)])).await.unwrap();
    // Both once reached over Wi-Fi, so trust is the owner's (#203).
    engine.reached_over_wifi(&switch.id).await;
    engine.reached_over_wifi(&access_point.id).await;
    (engine, mock, switch, access_point)
}

#[tokio::test]
pub(super) async fn an_access_point_behind_a_switch_nobody_trusted_is_placed_behind_it_by_the_switchs_reading() {
    let (engine, mock, switch, access_point) = an_access_point_behind_a_switch().await;

    let links: Vec<_> = engine.links().unwrap().into_iter().map(|l| l.status.ends).collect();
    let at = |item: &InfrastructureId, port| crate::resources::ItemPort { item: item.clone(), port };
    assert_eq!(
        links,
        [
            [at(&InfrastructureId("appliance".into()), Some(3)), at(&switch.id, Some(4))],
            [at(&switch.id, Some(2)), at(&access_point.id, None)],
        ],
        "behind the switch, not off the box"
    );
    // Placed, and relied on for nothing: its port carries no group VLAN, even from Activate on.
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    assert_eq!(mock.networks().expect("the networks area").trunks, Vec::<u32>::new());
    let item = engine.infrastructure_item(&switch.id).unwrap();
    assert_eq!(item.status.ports.len(), 4, "its ports, as it tells");
    assert!(item.status.ports.iter().all(|p| p.role.is_none()), "no steps by port until it is trusted");
}

#[tokio::test]
pub(super) async fn an_item_behind_a_switch_nobody_trusted_cant_be_trusted_until_the_switch_is() {
    let (engine, mock, switch, access_point) = an_access_point_behind_a_switch().await;
    assert_eq!(engine.infrastructure_item(&access_point.id).unwrap().status.waits_for, Some(switch.id.clone()));
    let trust = infrastructure_patch(None, None, Some(true));
    mock.clear_calls();

    let Err(Error::Refused(refusal)) = engine.update_infrastructure(&access_point.id, &trust, None).await else {
        panic!("refused")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "behind_untrusted"));
    assert_eq!(
        refusal.message(),
        "\"attic-ap\" is behind \"hall-switch\", which isn't trusted yet: trust \"hall-switch\" first."
    );
    assert_eq!(engine.infrastructure_item(&access_point.id).unwrap().spec.trusted, Some(false));
    assert_eq!(mock.calls(), vec![], "nothing changed");

    engine.update_infrastructure(&switch.id, &trust, None).await.unwrap();
    assert_eq!(engine.infrastructure_item(&access_point.id).unwrap().status.waits_for, None);
    let trusted = engine.update_infrastructure(&access_point.id, &trust, None).await.unwrap();
    assert_eq!(trusted.spec.trusted, Some(true));
}

#[tokio::test]
pub(super) async fn an_extender_found_on_an_access_points_wifi_waits_for_the_owners_trust_and_its_access_point_doesnt()
{
    use crate::readings::{ItemReading, Learned, ReadPort, Station};
    let (engine, _mock, _) = hearing(vec![
        answering(22, 78, true, "attic-ap"),
        answering(23, 78, true, "landing-extender"),
        answering(24, 2, false, "landing-switch"),
    ])
    .await;
    hear(&engine, 22).await;
    hear(&engine, 23).await;
    hear(&engine, 24).await;
    let items = found_items(&engine);
    let attic = items.iter().find(|i| i.spec.name == "attic-ap").unwrap().clone();
    let extender = items.iter().find(|i| i.spec.name == "landing-extender").unwrap().clone();
    let landing = items.iter().find(|i| i.spec.name == "landing-switch").unwrap().clone();
    assert!(items.iter().all(|i| i.spec.trusted == Some(true)), "each counts as reached by cable as it is found");
    let ports = || {
        vec![
            ReadPort { port: 1, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
            ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true },
        ]
    };
    let learned = |entries: &[(&str, u32)]| {
        entries.iter().map(|(a, port)| Learned { hardware_address: a.to_string(), port: *port }).collect()
    };
    // The attic lists the extender among its Wi-Fi clients; the extender learned the landing switch on
    // its cable, and the box over its radio.
    let attic_reading = ItemReading {
        ports: ports(),
        learned: learned(&[("02:00:00:00:ff:fe", 1), ("02:00:00:00:00:17", 2), ("02:00:00:00:00:18", 2)]),
        stations: vec![Station { hardware_address: "02:00:00:00:00:17".into(), signal_dbm: -67 }],
        ..ItemReading::default()
    };
    let extender_reading = ItemReading {
        ports: ports(),
        learned: learned(&[("02:00:00:00:ff:fe", 2), ("02:00:00:00:00:16", 2), ("02:00:00:00:00:18", 1)]),
        ..ItemReading::default()
    };
    engine.readings().items.insert(attic.id.clone(), attic_reading);
    engine.readings().items.insert(extender.id.clone(), extender_reading);
    let heard = [("02:00:00:00:00:16", 3), ("02:00:00:00:00:17", 3), ("02:00:00:00:00:18", 3)];
    engine.observed(super::wiring::heard(&heard)).await.unwrap();

    // Placed on the attic's Wi-Fi, and the landing switch behind it.
    let links = engine.links().unwrap();
    let up = |id: &InfrastructureId| links.iter().find(|l| l.status.ends[1].item == *id).expect("its link").clone();
    assert_eq!(up(&extender.id).status.ends[0].item, attic.id);
    assert_eq!(up(&extender.id).status.source, crate::resources::LinkSource::WifiClient);
    assert_eq!(up(&landing.id).status.ends[0].item, extender.id);

    // Reached over Wi-Fi, each now waits for the owner's trust, and keeps waiting (#203); the attic,
    // reached by cable, doesn't.
    let item = |id: &InfrastructureId| engine.infrastructure_item(id).unwrap();
    assert_eq!((item(&attic.id).spec.trusted, item(&attic.id).status.over_wifi), (Some(true), false));
    for id in [&extender.id, &landing.id] {
        assert_eq!((item(id).spec.trusted, item(id).status.over_wifi), (Some(false), true), "{id}");
        assert_eq!(item(id).status.hand_setup, None, "no steps before it is trusted (#191)");
    }
    let trust = infrastructure_patch(None, None, Some(true));
    let Err(Error::Refused(refusal)) = engine.update_infrastructure(&landing.id, &trust, None).await else {
        panic!("refused")
    };
    assert_eq!(
        (refusal.code(), refusal.message()),
        (
            "behind_untrusted",
            "\"landing-switch\" is behind \"landing-extender\", which isn't trusted yet: trust \"landing-extender\" first."
        )
    );
    assert_eq!(engine.update_infrastructure(&extender.id, &trust, None).await.unwrap().spec.trusted, Some(true));
    assert_eq!(engine.update_infrastructure(&landing.id, &trust, None).await.unwrap().spec.trusted, Some(true));
}

#[tokio::test]
pub(super) async fn a_changeset_may_trust_a_switch_and_then_what_is_behind_it() {
    let (engine, _mock, switch, access_point) = an_access_point_behind_a_switch().await;
    let trusting = |first: &InfrastructureId, then: &InfrastructureId| {
        super::changesets::changeset(serde_json::json!([
            { "op": "update_infrastructure", "id": first.0, "spec": { "trusted": true } },
            { "op": "update_infrastructure", "id": then.0, "spec": { "trusted": true } },
        ]))
    };

    let Err(Error::Refused(refusal)) = engine.apply(&trusting(&access_point.id, &switch.id), None, None).await else {
        panic!("refused: the access point comes first")
    };
    assert_eq!(refusal.code(), "behind_untrusted");

    engine.apply(&trusting(&switch.id, &access_point.id), None, None).await.unwrap();
    assert!(found_items(&engine).iter().all(|i| i.spec.trusted == Some(true)));
}

#[tokio::test]
pub(super) async fn an_adopted_access_point_unplugged_keeps_its_link_and_its_port_its_role_until_it_is_forgotten() {
    use crate::resources::PortRole;
    let (engine, _mock, switch, access_point) = an_access_point_behind_a_switch().await;
    let trust = infrastructure_patch(None, None, Some(true));
    engine.update_infrastructure(&switch.id, &trust, None).await.unwrap();
    engine.update_infrastructure(&access_point.id, &trust, None).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    {
        let mut store = engine.store();
        let mut state = store.state().unwrap();
        crate::adoption::adopt(&mut state, "02:00:00:00:00:16", "kept-password", None);
        store.save_state(&state).unwrap();
    }
    let heard_again = || super::wiring::heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:16", 3)]);
    engine.observed(heard_again()).await.unwrap();
    let role = |engine: &Engine| engine.infrastructure_item(&switch.id).unwrap().status.ports[1].role;
    let up = |engine: &Engine| {
        let links = engine.links().unwrap();
        let link = links.into_iter().find(|l| l.status.ends[1].item == access_point.id)?;
        Some((link.status.ends[0].item.clone(), link.status.ends[0].port))
    };
    assert_eq!(up(&engine), Some((switch.id.clone(), Some(2))));
    assert_eq!(role(&engine), Some(PortRole::Trunk));

    // Unplugged, not removed: offline, and the switch forgets what it learned on its port 2.
    engine.observed(Observation::presence(Presence::offline("02:00:00:00:00:16"))).await.unwrap();
    engine.readings().items.get_mut(&switch.id).unwrap().learned.retain(|l| l.port != 2);
    engine.observed(heard_again()).await.unwrap();
    assert_eq!(up(&engine), Some((switch.id.clone(), Some(2))), "where it was");
    assert_eq!(role(&engine), Some(PortRole::Trunk), "its port keeps its role");
    assert!(
        engine.anomalies().unwrap().iter().all(|a| a.status.on.item != switch.id || a.status.on.port != Some(2)),
        "nothing to fix on its port: {:?}",
        engine.anomalies().unwrap()
    );

    // Removed: its port is as the wiring has it.
    {
        let mut store = engine.store();
        let generation =
            store.seen_infrastructure().unwrap().iter().find(|s| s.id == access_point.id).unwrap().generation;
        let mut state = store.state().unwrap();
        state.forgotten_infrastructure.insert(access_point.id.clone(), generation);
        store.save_state(&state).unwrap();
    }
    engine.observed(heard_again()).await.unwrap();
    assert_eq!(up(&engine), None);
    assert_eq!(role(&engine), Some(PortRole::Mab), "as an empty port");
    assert!(engine.readings().held.is_empty(), "nothing held for it");
}

/// Unplugged, the switch stops placing it a moment before presence has it offline: while it still
/// counts as online, nothing places it. Its port keeps its role all the same, then and once it is
/// offline (#289).
#[tokio::test]
pub(super) async fn an_adopted_access_point_unplaced_while_still_online_keeps_its_link_and_its_port_its_role() {
    use crate::resources::PortRole;
    let (engine, _mock, switch, access_point) = an_access_point_behind_a_switch().await;
    let trust = infrastructure_patch(None, None, Some(true));
    engine.update_infrastructure(&switch.id, &trust, None).await.unwrap();
    engine.update_infrastructure(&access_point.id, &trust, None).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    {
        let mut store = engine.store();
        let mut state = store.state().unwrap();
        crate::adoption::adopt(&mut state, "02:00:00:00:00:16", "kept-password", None);
        store.save_state(&state).unwrap();
    }
    engine.observed(Observation::presence(Presence::online("02:00:00:00:00:16", None))).await.unwrap();
    let heard_again = || super::wiring::heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:16", 3)]);
    engine.observed(heard_again()).await.unwrap();
    let role = |engine: &Engine| engine.infrastructure_item(&switch.id).unwrap().status.ports[1].role;
    let up = |engine: &Engine| {
        let links = engine.links().unwrap();
        let link = links.into_iter().find(|l| l.status.ends[1].item == access_point.id)?;
        Some((link.status.ends[0].item.clone(), link.status.ends[0].port))
    };
    assert_eq!(up(&engine), Some((switch.id.clone(), Some(2))));
    assert_eq!(role(&engine), Some(PortRole::Trunk));

    // Unplugged: the switch forgets it on its port 2 while presence still has it online.
    engine.readings().items.get_mut(&switch.id).unwrap().learned.retain(|l| l.port != 2);
    engine.observed(heard_again()).await.unwrap();
    assert_eq!(up(&engine), Some((switch.id.clone(), Some(2))), "where it was, while still online");
    assert_eq!(role(&engine), Some(PortRole::Trunk), "its port keeps its role while still online");

    // Then presence has it offline: still where it was, its port still a trunk.
    engine.observed(Observation::presence(Presence::offline("02:00:00:00:00:16"))).await.unwrap();
    engine.observed(heard_again()).await.unwrap();
    assert_eq!(up(&engine), Some((switch.id.clone(), Some(2))), "where it was, once offline");
    assert_eq!(role(&engine), Some(PortRole::Trunk), "its port keeps its role once offline");
    assert!(!engine.readings().held.is_empty(), "its link held");
}

// ---- the Black hole cuts off a switch or an access point and everything through it (#180) ----

/// The access point behind the trusted switch, the appliance activated, with a phone on the access
/// point (`02:00:00:00:00:05`, in Home), which the switch learned on its port 2 too.
async fn a_phone_behind_an_access_point_behind_a_trusted_switch()
-> (Arc<Engine>, Arc<MockHal>, Infrastructure, Infrastructure) {
    use crate::readings::Learned;
    let (engine, mock, switch, access_point) = an_access_point_behind_a_switch().await;
    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    engine.observed(lease("02:00:00:00:00:05", "phone")).await.unwrap();
    let phone = engine.devices().unwrap().into_iter().find(|d| d.spec.name == "phone").unwrap();
    engine.update_device(&phone.id, &super::devices::move_to(GroupId::home()), root(), None).await.unwrap();
    engine
        .readings()
        .items
        .get_mut(&switch.id)
        .unwrap()
        .learned
        .push(Learned { hardware_address: "02:00:00:00:00:05".into(), port: 2 });
    // The access point, as it read: the phone on its Wi-Fi.
    let access_point_reading = crate::readings::ItemReading {
        ports: vec![
            crate::readings::ReadPort { port: 1, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
            crate::readings::ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true },
        ],
        learned: vec![
            Learned { hardware_address: "02:00:00:00:ff:fe".into(), port: 1 },
            Learned { hardware_address: "02:00:00:00:00:05".into(), port: 2 },
        ],
        ..Default::default()
    };
    engine.readings().items.insert(access_point.id.clone(), access_point_reading);
    engine
        .observed(super::wiring::heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:16", 3), ("02:00:00:00:00:05", 3)]))
        .await
        .unwrap();
    (engine, mock, switch, access_point)
}

fn black_hole(mock: &MockHal) -> (Vec<String>, Vec<u32>) {
    let reach = mock.reachability().expect("the reachability area");
    (reach.black_hole, reach.black_hole_ports)
}

#[tokio::test]
pub(super) async fn an_access_point_in_the_black_hole_behind_a_trusted_switch_cuts_off_what_is_behind_it() {
    let (engine, mock, switch, access_point) = a_phone_behind_an_access_point_behind_a_trusted_switch().await;
    assert_eq!(black_hole(&mock), (vec![], vec![]));

    let holed = infrastructure_patch(None, Some(true), None);
    engine.update_infrastructure(&access_point.id, &holed, root()).await.unwrap();

    let cut = vec!["02:00:00:00:00:05".to_string(), "02:00:00:00:00:16".to_string()];
    assert_eq!(black_hole(&mock), (cut, vec![]), "the phone and the access point; the box's port carries the switch");
    let home = mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "home").unwrap();
    assert!(!home.devices.contains(&"02:00:00:00:00:05".to_string()));
    let phone = engine.devices().unwrap().into_iter().find(|d| d.spec.name == "phone").unwrap();
    assert_eq!(phone.spec.group, GroupId::home(), "it keeps its own group");
    let anomaly = engine.anomalies().unwrap().into_iter().find(|a| a.id == format!("black_hole_link:{}:2", switch.id));
    assert_eq!(anomaly.expect("on the switch's port 2").status.fix.as_deref(), Some("Disable port 2."));
    let ports = engine.infrastructure_item(&switch.id).unwrap().status.ports;
    assert_eq!(ports[1].role, Some(crate::resources::PortRole::Disabled));

    // Out of the Black hole, it and the phone are back where they were.
    let out = infrastructure_patch(None, Some(false), None);
    engine.update_infrastructure(&access_point.id, &out, root()).await.unwrap();
    assert_eq!(black_hole(&mock), (vec![], vec![]));
    let home = mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "home").unwrap();
    assert!(home.devices.contains(&"02:00:00:00:00:05".to_string()));
}

#[tokio::test]
pub(super) async fn once_the_port_to_it_is_disabled_the_anomaly_clears_and_the_branch_stays_where_it_was() {
    let (engine, mock, switch, access_point) = a_phone_behind_an_access_point_behind_a_trusted_switch().await;
    let holed = infrastructure_patch(None, Some(true), None);
    engine.update_infrastructure(&access_point.id, &holed, root()).await.unwrap();

    // The owner disables port 2: the switch tells it down, and forgets what it learned there.
    {
        let mut readings = engine.readings();
        let reading = readings.items.get_mut(&switch.id).unwrap();
        reading.ports[1].speed_mbps = None;
        reading.learned.retain(|l| l.port != 2);
    }
    engine
        .observed(super::wiring::heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:16", 3), ("02:00:00:00:00:05", 3)]))
        .await
        .unwrap();

    let up = engine.links().unwrap().into_iter().find(|l| l.status.ends[1].item == access_point.id).expect("its link");
    assert_eq!((up.status.ends[0].item.clone(), up.status.ends[0].port), (switch.id.clone(), Some(2)));
    assert!(engine.anomalies().unwrap().iter().all(|a| !a.id.starts_with("black_hole_link")));
    assert!(black_hole(&mock).0.contains(&"02:00:00:00:00:05".to_string()), "the phone is still cut off");
}

#[tokio::test]
pub(super) async fn moving_a_switch_into_the_black_hole_opens_the_confirm_window_and_it_reverts_by_itself_unless_confirmed()
 {
    let (engine, mock, switch, _) = an_access_point_behind_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;

    let holed = infrastructure_patch(None, Some(true), None);
    engine.update_infrastructure(&switch.id, &holed, root()).await.unwrap();

    // Applied at once, and pending.
    let window = engine.confirm_window().unwrap().expect("the confirm window is open");
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:01:30Z"));
    assert_eq!(black_hole(&mock).1, [3], "it cuts off its port at once");
    assert!(engine.readings().held.contains_key(&switch.id), "held where it was");

    // Nobody confirms it: it reverts, and what the router held for it goes.
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap().spec.black_hole, Some(false));
    assert_eq!(black_hole(&mock), (vec![], vec![]));
    assert!(engine.readings().held.is_empty());
    assert!(summaries(&engine).last().unwrap().ends_with("nobody confirmed it"));
}

#[tokio::test]
pub(super) async fn confirmed_a_switch_stays_in_the_black_hole_and_taking_it_out_needs_no_confirm() {
    let (engine, mock, switch, _) = an_access_point_behind_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, Some(true), None), root()).await.unwrap();
    let window = engine.confirm_window().unwrap().unwrap();

    engine.confirm(window.id, window.id, root()).await.unwrap();
    clock_at(&engine, &mock, "2030-01-07T12:05:00Z").await;
    assert_eq!(black_hole(&mock).1, [3], "it stays");

    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, Some(false), None), root()).await.unwrap();
    assert_eq!(engine.confirm_window().unwrap(), None, "out of the Black hole cuts nobody off");
    assert_eq!(black_hole(&mock), (vec![], vec![]));
}

#[tokio::test]
pub(super) async fn a_switch_in_the_black_hole_alone_on_a_box_port_has_the_port_carry_nothing() {
    let (engine, mock, switch, _) = an_access_point_behind_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();

    let holed = infrastructure_patch(None, Some(true), None);
    engine.update_infrastructure(&switch.id, &holed, root()).await.unwrap();

    let (addresses, ports) = black_hole(&mock);
    assert_eq!(ports, [3]);
    assert!(addresses.contains(&"02:00:00:00:00:16".to_string()), "the access point behind it too");
}
