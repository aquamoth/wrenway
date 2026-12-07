//! The engine's tests: forgetting a device, a switch or an access point (#163).

use super::*;

fn to_home() -> DeviceSpecPatch {
    DeviceSpecPatch { group: Some(GroupId::home()), ..Default::default() }
}

#[tokio::test]
pub(super) async fn a_forgotten_device_has_nothing_set_for_it_and_its_observation_is_kept_for_a_rollback() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &to_home(), root_on_the_web(), None).await.unwrap();
    assert_eq!(mock.reachability().unwrap(), activated_area(routed(&["02:00:00:00:00:01"], &[], &[]), &[]));
    let mut live = engine.subscribe();

    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();

    let state = engine.store().state().unwrap();
    assert_eq!(state.devices.get(&tablet), None);
    assert_eq!(state.forgotten_devices, [(tablet.clone(), 0)].into());
    assert!(engine.store().seen_device(&tablet).unwrap().is_some(), "kept, for a rollback");
    assert_eq!(engine.devices().unwrap(), vec![]);
    assert!(matches!(engine.device(&tablet), Err(Error::Refused(r)) if r.code() == "no_such_device"));
    assert_eq!(mock.reachability().unwrap(), activated_area(routed(&[], &[], &[]), &[]), "handed nowhere");
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Devices(vec![])), "clients drop it: {heard:?}");
    assert_eq!(summaries(&engine).last().unwrap(), "Forgot device \"tablet\"");
}

#[tokio::test]
pub(super) async fn a_forgotten_device_heard_again_is_new_under_its_id_and_a_rollback_to_before_brings_it_back_as_it_was()
 {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    engine.update_device(&tablet, &to_home(), root_on_the_web(), None).await.unwrap();
    let before = engine.revisions().unwrap().last().unwrap().id;
    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();

    // Online, it is heard again at once: new, with nothing set for it, under the id it had.
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();

    let [again] = &engine.devices().unwrap()[..] else { panic!("one device") };
    assert_eq!(again.id, tablet);
    assert_eq!(again.spec, DeviceSpec { name: "tablet".into(), group: GroupId::untrusted(), paused: false });
    engine.roll_back(before, root_on_the_web(), None).await.unwrap();
    let [back] = &engine.devices().unwrap()[..] else { panic!("one device, no duplicate") };
    assert_eq!(back.id, tablet);
    assert_eq!(back.spec, DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false });
}

#[tokio::test]
pub(super) async fn a_trusted_switch_forgotten_online_comes_back_untrusted_and_a_rollback_to_before_trusts_it_again() {
    let (engine, _mock, switch) = with_a_switch().await;
    // Reached over Wi-Fi, so trust is the owner's (#203), and a new one waits for it again.
    engine.reached_over_wifi(&switch.id).await;
    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();
    engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();

    engine.forget_infrastructure(&switch.id, root_on_the_web()).await.unwrap();

    let [again] = &found_items(&engine)[..] else { panic!("one switch") };
    assert_eq!((&again.id, again.spec.trusted), (&switch.id, Some(false)), "new, under the id it had");
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    let [back] = &found_items(&engine)[..] else { panic!("one switch, no duplicate") };
    assert_eq!((&back.id, back.spec.trusted), (&switch.id, Some(true)));
}

#[tokio::test]
pub(super) async fn a_device_forgotten_again_once_it_was_heard_again_is_forgotten_and_heard_again_new() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &to_home(), root_on_the_web(), None).await.unwrap();
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();
    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
    engine.observed(presence("02:00:00:00:00:01", false)).await.unwrap();
    engine.update_device(&tablet, &to_home(), root_on_the_web(), None).await.unwrap();

    // Set up again, and forgotten again: it is a change, and it is gone until it is heard again.
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();

    assert_eq!(engine.devices().unwrap(), vec![]);
    assert_eq!(summaries(&engine).last().unwrap(), "Forgot device \"tablet\"");
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let [again] = &engine.devices().unwrap()[..] else { panic!("one device") };
    assert_eq!((&again.id, &again.spec.group), (&tablet, &GroupId::untrusted()));
}

#[tokio::test]
pub(super) async fn the_device_driving_setup_forgotten_before_activate_leaves_nobody_driving_it() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    engine.save_password(PASSWORD, None, Some(&tablet)).await.unwrap();
    assert_eq!(engine.store().state().unwrap().driving_setup, Some(tablet.clone()));

    engine.forget_device(&tablet, None, None).await.unwrap();

    assert_eq!(engine.store().state().unwrap().driving_setup, None);
}
