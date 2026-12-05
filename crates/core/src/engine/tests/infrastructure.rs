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
