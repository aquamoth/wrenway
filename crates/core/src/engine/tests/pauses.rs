//! The engine's tests: pauses.

use super::*;

pub(super) fn pause_group(paused: bool) -> GroupSpecPatch {
    GroupSpecPatch { paused: Some(paused), ..Default::default() }
}

pub(super) fn pause_device(paused: bool) -> DeviceSpecPatch {
    DeviceSpecPatch { paused: Some(paused), ..Default::default() }
}

#[tokio::test]
pub(super) async fn pausing_a_group_pauses_its_devices_at_the_hal_is_announced_and_is_a_revision_and_so_is_a_resume() {
    let (engine, mock, _tablet) = activated_with_a_tablet().await;
    let before = mock.reachability();
    let mut live = engine.subscribe();

    let paused = engine.update_group(&GroupId::untrusted(), &pause_group(true), root_on_the_web(), None).await.unwrap();

    assert_eq!(paused.status.access, Access::Paused);
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Group(paused)), "the group was announced: {announced:?}");
    assert_eq!(
        mock.reachability(),
        Some(Reachability {
            paused: vec!["02:00:00:00:00:01".into()],
            ..activated_area(routed(&[], &[], &["02:00:00:00:00:01"]), &[])
        })
    );

    let resumed =
        engine.update_group(&GroupId::untrusted(), &pause_group(false), root_on_the_web(), None).await.unwrap();

    assert_eq!(resumed.status.access, Access::Free);
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Group(resumed)), "the group was announced: {announced:?}");
    assert_eq!(mock.reachability(), before, "the earlier reachability, back");
    assert_eq!(
        summaries(&engine),
        ["Activated", "Paused access group \"Untrusted\"", "Resumed access group \"Untrusted\""]
    );
}

#[tokio::test]
pub(super) async fn pausing_a_device_pauses_only_that_device_at_the_hal_and_is_a_revision() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();

    let paused = engine.update_device(&tablet, &pause_device(true), root_on_the_web(), None).await.unwrap();

    assert!(paused.spec.paused);
    assert_eq!(paused.spec.group, GroupId::untrusted(), "it stays in its group");
    assert_eq!(
        mock.reachability(),
        Some(Reachability {
            paused: vec!["02:00:00:00:00:01".into()],
            ..activated_area(routed(&[], &[], &["02:00:00:00:00:01", "02:00:00:00:00:02"]), &[])
        })
    );
    assert_eq!(engine.group(&GroupId::untrusted()).unwrap().status.access, Access::Free, "its group is untouched");
    assert_eq!(summaries(&engine), ["Activated", "Paused device \"tablet\""]);
}

#[tokio::test]
pub(super) async fn pauses_survive_a_restart_of_the_core_and_a_hal_that_connects_is_handed_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let (tablet, before) = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        engine.update_device(&tablet, &pause_device(true), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::untrusted(), &pause_group(true), root_on_the_web(), None).await.unwrap();
        (tablet, mock.reachability())
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert!(engine.device(&tablet).unwrap().spec.paused);
    assert_eq!(engine.group(&GroupId::untrusted()).unwrap().status.access, Access::Paused);
    assert_eq!(mock.reachability(), before);
    assert_eq!(before.unwrap().paused, ["02:00:00:00:00:01", "02:00:00:00:00:02"]);
}

#[tokio::test]
pub(super) async fn activate_runs_once_and_the_wizard_is_gone_after_it() {
    let (engine, _mock) = engine_with_password().await;
    engine.update_setup(&SetupSpecPatch { step: Some(Step::Ready) }).unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    let again = refusal(engine.activate(root_on_the_web()).await);
    let Err(Error::Refused(moved)) = engine.update_setup(&SetupSpecPatch { step: Some(Step::Check) }) else {
        panic!("the wizard moved after Activate")
    };

    assert_eq!((again.kind, again.code()), (RefusalKind::Conflict, "activated"));
    assert_eq!(engine.revisions().unwrap().len(), 1);
    assert_eq!((moved.kind, moved.code()), (RefusalKind::Invalid, "activated"));
    assert_eq!(engine.setup().unwrap().spec.step, Step::Ready);
}

#[tokio::test]
pub(super) async fn after_activate_a_lease_on_another_port_does_not_move_the_wan() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(upstream(1, 0, None, false)).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    // Before Activate this would make port 2 the WAN at once.
    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(1));
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(1));
    assert_eq!(engine.wans().unwrap()[0].status.other_routers, vec![2]);
    assert_eq!(dhcp_ports(&mock), vec![2, 3, 4], "another router on port 2 is blocked, and port 2 still served (#312)");
}

#[tokio::test]
pub(super) async fn activated_with_no_wan_a_lease_later_makes_no_wan_by_itself() {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();

    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), None, "a travel router on a LAN port never becomes the WAN");
    assert_eq!(engine.wans().unwrap()[0].spec.port, None);
}

#[tokio::test]
pub(super) async fn after_a_restart_the_appliance_is_still_activated_and_the_hal_is_handed_the_same_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let first = MockHal::new();
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(first.clone(), BOX.to_vec()).await.unwrap();
        engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    assert!(engine.setup().unwrap().status.activated, "known before any HAL connects");
    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

    let areas = |mock: &MockHal| (mock.networks(), mock.reachability(), mock.dhcp());
    assert_eq!(areas(&second), areas(&first));
    assert_eq!(wan_port(&second), Some(1), "the WAN, before any port reports");
    assert_eq!(engine.revisions().unwrap().len(), 1);
}
