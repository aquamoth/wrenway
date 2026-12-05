//! The engine's tests: switches and access points: hand setup, the check, trust and the Black hole.

use super::*;

/// An engine that heard the switch `hall-switch` at `192.0.2.21` (`02:00:00:00:00:15`), which
/// answers its check, before it left the network again, and the switch itself as clients see it.
pub(super) async fn with_a_switch() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
    let (engine, mock, _) = hearing(vec![answering(21, 2, false, "hall-switch")]).await;
    hear(&engine, 21).await;
    engine.observed(presence("02:00:00:00:00:15", false)).await.unwrap();
    let switch = found_items(&engine).pop().unwrap();
    (engine, mock, switch)
}

pub(super) fn infrastructure_patch(
    name: Option<&str>,
    group: Option<GroupId>,
    trusted: Option<bool>,
) -> InfrastructureSpecPatch {
    InfrastructureSpecPatch { name: name.map(Into::into), group, trusted }
}

#[tokio::test]
pub(super) async fn a_switch_heard_is_in_untrusted_and_in_the_setup_group_at_the_hal_until_activate() {
    let (engine, mock, switch) = with_a_switch().await;

    assert_eq!(switch.spec.group, Some(GroupId::untrusted()));
    assert_eq!(switch.spec.trusted, Some(false));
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
    let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("the switch was announced") };
    assert!(item.status.online);
    assert_eq!(found_items(&engine), [item]);

    engine.observed(presence("02:00:00:00:00:15", false)).await.unwrap();
    let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("the switch was announced") };
    assert!(!item.status.online);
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
    let holed = infrastructure_patch(None, Some(GroupId::black_hole()), None);
    let holed = engine.update_infrastructure(&switch.id, &holed, None).await.unwrap();

    assert_eq!(holed.spec.group, Some(GroupId::black_hole()));
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:15"])), "nobody is black-holed before Activate");
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &["02:00:00:00:00:15"])));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));

    let out = infrastructure_patch(None, Some(GroupId::untrusted()), None);
    engine.update_infrastructure(&switch.id, &out, root()).await.unwrap();
    assert_eq!(mock.reachability().unwrap().groups, routed(&[], &[], &["02:00:00:00:00:15"]));
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap().spec.name, "Hall switch");
}

#[tokio::test]
pub(super) async fn after_activate_a_change_to_a_switch_is_a_revision_and_a_rollback_brings_back_what_it_was() {
    let (engine, _mock, switch) = with_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();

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
    // At the HAL it is placed once, as infrastructure: in the setup group, until Activate.
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:16"])));
    // Its next lease is no device's either: it is where the access point is now.
    let mut live = engine.subscribe();
    engine.observed(lease("02:00:00:00:00:16", "attic-ap")).await.unwrap();
    let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("clients hear the access point") };
    assert_eq!(item.status.ip_address, Some("192.0.2.10".into()));
    assert_eq!(engine.devices().unwrap(), vec![]);
}

// ---- trust goes outward, one hop at a time (#175) ----

/// An engine that heard the hall switch (`02:00:00:00:00:15`) and the attic access point
/// (`02:00:00:00:00:16`) on the box's port 3, nobody trusting either, the access point on the
/// switch's port 2 as the switch's reading tells, and both as clients see them.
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
    engine.readings().insert(switch.id.clone(), reading);
    engine.observed(super::wiring::heard(&[("02:00:00:00:00:15", 3), ("02:00:00:00:00:16", 3)])).await.unwrap();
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
    let trusted = engine.update_infrastructure(&access_point.id, &trust, None).await.unwrap();
    assert_eq!(trusted.spec.trusted, Some(true));
}

#[tokio::test]
pub(super) async fn an_extender_on_the_wifi_of_an_access_point_nobody_trusted_waits_for_it() {
    use crate::readings::{ItemReading, Learned, ReadPort, Station};
    let (engine, _mock, _) =
        hearing(vec![answering(22, 78, true, "attic-ap"), answering(23, 78, true, "landing-extender")]).await;
    hear(&engine, 22).await;
    hear(&engine, 23).await;
    let items = found_items(&engine);
    let attic = items.iter().find(|i| i.spec.name == "attic-ap").unwrap().clone();
    let extender = items.iter().find(|i| i.spec.name == "landing-extender").unwrap().clone();
    // The attic lists the extender among its Wi-Fi clients.
    let reading = ItemReading {
        ports: vec![
            ReadPort { port: 1, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
            ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true },
        ],
        learned: vec![
            Learned { hardware_address: "02:00:00:00:ff:fe".into(), port: 1 },
            Learned { hardware_address: "02:00:00:00:00:17".into(), port: 2 },
        ],
        stations: vec![Station { hardware_address: "02:00:00:00:00:17".into(), signal_dbm: -67 }],
        ..ItemReading::default()
    };
    engine.readings().insert(attic.id.clone(), reading);
    engine.observed(super::wiring::heard(&[("02:00:00:00:00:16", 3), ("02:00:00:00:00:17", 3)])).await.unwrap();

    // Placed on the attic's Wi-Fi, though nobody trusted either.
    let over_wifi =
        engine.links().unwrap().into_iter().find(|l| l.status.ends[1].item == extender.id).expect("its link");
    assert_eq!(over_wifi.status.ends[0].item, attic.id);
    assert_eq!(over_wifi.status.source, crate::resources::LinkSource::WifiClient);

    let trust = infrastructure_patch(None, None, Some(true));
    let Err(Error::Refused(refusal)) = engine.update_infrastructure(&extender.id, &trust, None).await else {
        panic!("refused")
    };
    assert_eq!(
        (refusal.code(), refusal.message()),
        (
            "behind_untrusted",
            "\"landing-extender\" is behind \"attic-ap\", which isn't trusted yet: trust \"attic-ap\" first."
        )
    );
    engine.update_infrastructure(&attic.id, &trust, None).await.unwrap();
    assert_eq!(engine.update_infrastructure(&extender.id, &trust, None).await.unwrap().spec.trusted, Some(true));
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
