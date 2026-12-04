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
    assert_eq!(state.forgotten_devices, [tablet.clone()].into());
    assert!(engine.store().seen_device(&tablet).unwrap().is_some(), "kept, for a rollback");
    assert_eq!(engine.devices().unwrap(), vec![]);
    assert!(matches!(engine.device(&tablet), Err(Error::Refused(r)) if r.code() == "no_such_device"));
    assert_eq!(mock.reachability().unwrap(), activated_area(routed(&[], &[], &[]), &[]), "handed nowhere");
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Devices(vec![])), "clients drop it: {heard:?}");
    assert_eq!(summaries(&engine).last().unwrap(), "Forgot device \"tablet\"");
}

#[tokio::test]
pub(super) async fn a_forgotten_device_heard_again_is_new_and_a_rollback_then_brings_back_nothing_more() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    engine.forget_device(&tablet, root_on_the_web(), None).await.unwrap();

    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();

    let [again] = &engine.devices().unwrap()[..] else { panic!("one device") };
    assert_ne!(again.id, tablet);
    assert_eq!(again.spec, DeviceSpec { name: "tablet".into(), group: GroupId::untrusted(), paused: false });
    assert_eq!(engine.store().seen_device(&tablet).unwrap(), None, "what was observed of the old one is dropped");
    // The old one's name comes back to nothing listed: the device is the new one from now on.
    engine.roll_back(RevisionId(2), root_on_the_web(), None).await.unwrap();
    assert_eq!(engine.devices().unwrap(), std::slice::from_ref(again));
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
