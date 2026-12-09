//! The engine's tests: the SNMP community the appliance picks (#194), which a switch or an access
//! point the owner trusted is read with, and which its check confirms in place of `public`.

use super::*;

/// The SNMP community the engine picked.
fn community(engine: &Engine) -> String {
    engine.store().state().unwrap().snmp_community.expect("a community was picked")
}

/// The communities `192.0.2.N` was read with since `answers` last forgot them.
fn asked_at(answers: &Answers, n: u8) -> Vec<String> {
    let at = std::net::Ipv4Addr::new(192, 0, 2, n);
    answers.asked.lock().unwrap().iter().filter(|(a, _)| *a == at).map(|(_, c)| c.clone()).collect()
}

/// The hall switch, found at `192.0.2.21` as it came, answering `public` read-write, and trusted.
async fn trusted_hall_switch() -> (Arc<Engine>, Arc<Answers>, InfrastructureId) {
    let (engine, _mock, answers) = hearing(vec![answering(21, 2, false, "hall-switch")]).await;
    hear(&engine, 21).await;
    let id = found_items(&engine)[0].id.clone();
    engine.update_infrastructure(&id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    (engine, answers, id)
}

#[tokio::test]
pub(super) async fn the_first_hal_to_connect_has_a_community_picked_which_the_appliance_keeps_from_then_on() {
    let (engine, _) = connected_engine().await;
    let picked = community(&engine);
    assert_eq!(picked.len(), crate::community::LENGTH);
    engine.disconnected().await;

    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();

    assert_eq!(community(&engine), picked);
}

#[tokio::test]
pub(super) async fn a_rollback_to_a_revision_from_before_the_community_keeps_the_community_there_is_now() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let picked = community(&engine);
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    // A revision as a store from before the community holds it, with none, the tablet in Home.
    let old = {
        let mut store = engine.store();
        let now = store.state().unwrap();
        let before = crate::state::State { snmp_community: None, ..now.clone() };
        let made = RevisionStatus {
            made_at: utc("2030-01-01T00:00:00Z"),
            made_by: None,
            summary: "Old".into(),
            same_as_now: true,
        };
        let old = store.save_revision(&before, &made, crate::store::WindowAfter::Unchanged).unwrap();
        store.save_state(&now).unwrap();
        old
    };
    engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();

    engine.roll_back(old.id, root_on_the_web(), None).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(community(&engine), picked);
}

#[tokio::test]
pub(super) async fn the_steps_ask_for_the_routers_community() {
    let (engine, _answers, id) = trusted_hall_switch().await;

    let steps = engine.infrastructure_item(&id).unwrap().status.hand_setup.unwrap();

    assert_eq!(steps.snmp_community, Some(community(&engine)));
}

#[tokio::test]
pub(super) async fn the_routers_community_goes_only_to_a_trusted_switch() {
    let (engine, _mock, answers) = hearing(vec![answering(21, 2, false, "hall-switch")]).await;
    // A device the appliance hears is asked with public alone.
    hear(&engine, 21).await;
    assert_eq!(asked_at(&answers, 21), ["public"]);
    let id = found_items(&engine)[0].id.clone();
    // Reached by cable, it is trusted from the moment it is found (#203): its own first, then public,
    // which a switch fresh from the factory answers.
    engine.observed(online_at("02:00:00:00:00:15", "192.0.2.120")).await.unwrap();
    engine.asked_all().await;
    assert_eq!(asked_at(&answers, 120), [community(&engine), "public".into()]);
    // Reached over Wi-Fi, nobody trusted it: public alone.
    engine.reached_over_wifi(&id).await;
    engine.observed(online_at("02:00:00:00:00:15", "192.0.2.121")).await.unwrap();
    engine.asked_all().await;
    assert!(!asked_at(&answers, 121).contains(&community(&engine)), "{:?}", asked_at(&answers, 121));

    engine.update_infrastructure(&id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.observed(online_at("02:00:00:00:00:15", "192.0.2.21")).await.unwrap();
    engine.asked_all().await;

    assert_eq!(
        asked_at(&answers, 21),
        ["public".to_string(), community(&engine), "public".into()],
        "trusted: its own first"
    );
}

#[tokio::test]
pub(super) async fn the_check_fails_while_a_switch_answers_public_saying_why() {
    let (engine, _answers, id) = trusted_hall_switch().await;

    let (checked, log) = logged(engine.check(&id)).await;

    let checked = checked.unwrap();
    assert_eq!(checked.status.check, Some(crate::resources::Check::Failed));
    let failed = checked.status.check_failure.expect("why");
    assert_eq!(failed.reason, crate::resources::CheckReason::Public);
    assert_eq!(
        failed.why,
        "It answers the SNMP community public, which can change its settings, not the router's. Set the router's community, read-only, as the steps say, and turn public off."
    );
    assert!(log.contains("WARN") && log.contains("failed its check: It answers the SNMP community public"), "{log}");
    assert!(!log.contains(&community(&engine)), "the community is never logged: {log}");
}

#[tokio::test]
pub(super) async fn the_check_fails_while_the_routers_community_can_write_and_passes_once_it_is_read_only() {
    let (engine, answers, id) = trusted_hall_switch().await;
    answers.set_up(21, &community(&engine), true);

    let checked = engine.check(&id).await.unwrap();
    assert_eq!(checked.status.check_failure.map(|f| f.reason), Some(crate::resources::CheckReason::Writes));

    answers.set_up(21, &community(&engine), false);
    super::heard::on_the_infrastructure_vlan(&engine, 21).await;

    let checked = engine.check(&id).await.unwrap();
    assert_eq!((checked.status.check, checked.status.check_failure), (Some(crate::resources::Check::Passed), None));
}

#[tokio::test]
pub(super) async fn the_check_of_a_switch_that_answers_nothing_says_so() {
    let (engine, answers, id) = trusted_hall_switch().await;
    answers.set_up(21, "another-community", false);

    let checked = engine.check(&id).await.unwrap();

    let failed = checked.status.check_failure.expect("why");
    assert_eq!(
        (failed.reason, failed.why.as_str()),
        (crate::resources::CheckReason::NoAnswer, "Nothing answers SNMP at 192.0.2.21.")
    );
}
