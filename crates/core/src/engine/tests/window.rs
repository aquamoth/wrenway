//! The engine's tests: rollback and the confirm window.

use super::*;

//
// The mock's clock stands at 12:00 on 2030-01-07, so a risky change made then is pending until
// 12:01:30.

pub(super) const TABLET: &str = "02:00:00:00:00:01";

/// An activated appliance with three revisions: 1, Activate, with the tablet in Untrusted; 2, the
/// tablet moved to Home; 3, Home renamed "Family". The HAL's clock stands at 12:00 on 2030-01-07.
pub(super) async fn with_three_revisions() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    (engine, mock, tablet)
}

#[tokio::test]
pub(super) async fn rolling_back_hands_the_hal_that_revisions_state_in_every_area_and_is_a_new_revision_pending_for_90_seconds()
 {
    let (engine, mock, tablet) = with_three_revisions().await;
    mock.clear_calls();

    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    assert_eq!(
        handed(&mock),
        vec![
            Call::ApplyAlarm(Alarm { wake_at: Some(Time(utc("2030-01-07T12:01:30Z"))) }),
            Call::ApplyReachability(activated_area(routed(&[], &[], &[TABLET]), &[])),
            Call::ApplyRateLimits(throttled(&[TABLET])),
            Call::ApplyRadius(answered(&engine, &[], &[], &[TABLET])),
            Call::ApplyDhcp(served_from(&[], &[], &[TABLET])),
        ]
    );
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
    let rollback = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(
        (rollback.id, rollback.status.made_at, rollback.status.summary.as_str()),
        (RevisionId(4), utc("2030-01-07T12:00:00Z"), "Rolled back to revision 1")
    );
    assert_eq!(rollback.status.made_by, root_on_the_web());
    assert_eq!(window.id, RevisionId(4), "the window is named by the first revision in it");
    assert_eq!(window.status.revisions, vec![rollback]);
    assert_eq!(window.status.reverts_to, RevisionId(3));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:01:30Z"));
    assert_eq!(engine.confirm_window().unwrap(), Some(window));
}

#[tokio::test]
pub(super) async fn a_confirmed_rollback_stays_past_its_deadline_and_rolling_back_from_it_undoes_it() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(mock.alarm(), Some(Alarm::default()), "nothing to wake the core for");
    clock_at(&engine, &mock, "2030-01-07T12:05:00Z").await;
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted(), "it stays");
    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 1");

    // Undo the rollback: roll back to the revision before it.
    let undo = engine.roll_back(RevisionId(3), root_on_the_web(), None).await.unwrap();
    engine.confirm(undo.id, undo.id, root_on_the_web()).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));
    assert_eq!(summaries(&engine)[3..], ["Rolled back to revision 1", "Rolled back to revision 3"]);
}

#[tokio::test]
pub(super) async fn a_rollback_that_brings_back_another_admin_password_says_so() {
    let (engine, _mock, _tablet) = with_three_revisions().await;
    let new = "harbor-violet-quartz-meadow-208";
    engine.change_password(&AccountId::root(), new, Some(PASSWORD), root_on_the_web(), None).await.unwrap();

    engine.roll_back(RevisionId(3), root_on_the_web(), None).await.unwrap();

    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 3, with the admin password from then");
    assert!(engine.sign_in(&AccountId::root(), PASSWORD, None).await.is_ok());
    assert!(engine.sign_in(&AccountId::root(), new, None).await.is_err());

    engine.roll_back(RevisionId(2), root_on_the_web(), None).await.unwrap();
    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 2", "the password stays as it is");
}

#[tokio::test]
pub(super) async fn with_no_confirm_the_rollback_reverts_when_the_hals_clock_reaches_its_deadline_as_a_revision_of_its_own()
 {
    let (engine, mock, tablet) = with_three_revisions().await;
    let confirmed = (mock.reachability(), mock.rate_limits());
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    let mut live = engine.subscribe();

    clock_at(&engine, &mock, "2030-01-07T12:01:29Z").await;
    assert!(engine.confirm_window().unwrap().is_some(), "a second before, it is still open");

    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!((mock.reachability(), mock.rate_limits()), confirmed, "the HAL has revision 3's state again");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    let revert = engine.revisions().unwrap().pop().unwrap();
    let by_itself = RevisionStatus {
        made_at: utc("2030-01-07T12:01:30Z"),
        made_by: None,
        summary: "Reverted revision 4: nobody confirmed it".into(),
        same_as_now: true,
    };
    assert_eq!(revert, Revision { id: RevisionId(5), status: by_itself });
    let notice = RevertNotice {
        status: RevertNoticeStatus {
            confirm_seconds: 90,
            summary: "Rolled back to revision 1".into(),
            reverted_at: utc("2030-01-07T12:01:30Z"),
            wifi_refused: None,
        },
    };
    assert_eq!(engine.revert_notice(), Some(notice.clone()), "every client is to see it");
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    for heard in [
        Changed::Revision(revert),
        Changed::RevertNotice(Some(notice)),
        Changed::ConfirmWindow(None),
        Changed::Device(engine.device(&tablet).unwrap()),
        Changed::Group(engine.group(&GroupId::home()).unwrap()),
    ] {
        assert!(announced.contains(&heard), "{heard:?} wasn't announced: {announced:?}");
    }
}

#[tokio::test]
pub(super) async fn a_clock_that_jumps_forward_past_the_deadline_reverts_at_once_and_one_that_jumps_back_leaves_no_more_than_90_seconds()
 {
    let (engine, mock, _tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    // An hour back, as NTP may set a clock that ran fast: the window doesn't get an hour longer.
    clock_at(&engine, &mock, "2030-01-07T11:00:00Z").await;

    let window = engine.confirm_window().unwrap().expect("still open");
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T11:01:30Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T11:01:30Z"));

    // A day forward: past the deadline at once.
    clock_at(&engine, &mock, "2030-01-08T11:00:00Z").await;

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
}

/// The calls of `mock` that handed it the reachability area.
pub(super) fn reachability_handed(mock: &MockHal) -> Vec<Reachability> {
    mock.calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::ApplyReachability(area) => Some(area),
            _ => None,
        })
        .collect()
}

#[tokio::test]
pub(super) async fn a_change_pending_when_the_core_stops_is_reverted_when_it_starts_and_the_hal_is_never_handed_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let tablet = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        engine.observed(lease(TABLET, "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        mock.set_time(utc("2030-01-07T12:00:00Z"));
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        tablet
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    // Well within the 90 seconds: it is reverted all the same.
    mock.set_time(utc("2030-01-07T12:00:10Z"));
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(
        reachability_handed(&mock),
        [activated_area(routed(&[TABLET], &[], &[]), &[])],
        "only revision 2's state, the confirmed one"
    );
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    let revert = engine.revisions().unwrap().pop().unwrap();
    let by_itself = RevisionStatus {
        made_at: utc("2030-01-07T12:00:10Z"),
        made_by: None,
        summary: "Reverted revision 3: the appliance restarted before it was confirmed".into(),
        same_as_now: true,
    };
    assert_eq!(revert, Revision { id: RevisionId(4), status: by_itself });
}

#[tokio::test]
pub(super) async fn the_revert_notice_stays_across_restarts_until_it_is_dismissed_and_then_every_client_hears_it_gone()
{
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let started = || async {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.erases(factory_reset::Files::beside(&path));
        let mock = MockHal::new();
        mock.set_time(utc("2030-01-07T12:00:10Z"));
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine
    };
    {
        let engine = started().await;
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        assert_eq!(engine.revert_notice(), None, "nothing reverted yet");
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    }
    // The core started again before anyone confirmed it: reverted, and noted.
    let engine = started().await;
    let reverted = engine.revert_notice().expect("noted");
    assert_eq!(reverted.status.summary, "Rolled back to revision 1");
    assert_eq!(reverted.status.reverted_at, utc("2030-01-07T12:00:10Z"));
    drop(engine);

    let engine = started().await;
    assert_eq!(engine.revert_notice(), Some(reverted), "it stays until it is dismissed");
    let mut live = engine.subscribe();
    engine.dismiss_revert_notice().unwrap();

    assert_eq!(engine.revert_notice(), None);
    assert_eq!(live.try_recv().ok(), Some(Changed::RevertNotice(None)));
    engine.dismiss_revert_notice().unwrap();
    assert!(live.try_recv().is_err(), "dismissed again, nothing changes");
    drop(engine);
    assert_eq!(started().await.revert_notice(), None, "and it doesn't come back");
}

#[tokio::test]
pub(super) async fn changes_pending_together_when_the_core_stops_are_reverted_together_when_it_starts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let tablet = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        engine.observed(lease(TABLET, "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
        tablet
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(engine.confirm_window().unwrap(), None);
    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
    assert_eq!(
        summaries(&engine)[5..],
        ["Reverted revisions 3 to 5: the appliance restarted before they were confirmed"]
    );
    let reverted = summaries(&engine)[2..5].join(", ");
    assert_eq!(engine.revert_notice().unwrap().status.summary, reverted, "the summary of each, oldest first");
}

#[tokio::test]
pub(super) async fn when_the_hal_reconnects_it_is_handed_the_running_revision_and_the_window_keeps_its_time() {
    let (engine, mock, _tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    let pending = (mock.reachability(), mock.rate_limits());
    engine.disconnected().await;

    let again = MockHal::new();
    again.set_time(utc("2030-01-07T12:00:40Z"));
    engine.connected(again.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!((again.reachability(), again.rate_limits()), pending, "the pending revision is the running one");
    assert_eq!(again.alarm(), wakes_at("2030-01-07T12:01:30Z"));
    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 1");
    clock_at(&engine, &again, "2030-01-07T12:01:30Z").await;
    assert_eq!(engine.confirm_window().unwrap(), None, "reverted on time");
    assert_eq!(again.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
}

#[tokio::test]
pub(super) async fn while_no_hal_is_connected_a_confirm_is_refused_and_a_window_that_ran_out_meanwhile_reverts_when_one_connects()
 {
    let (engine, _mock, _tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    engine.disconnected().await;

    let Err(Error::Refused(refused)) = engine.confirm(window.id, window.id, root_on_the_web()).await else {
        panic!("confirmed with no HAL")
    };

    assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "no_hal"));
    assert!(engine.confirm_window().unwrap().is_some(), "it keeps running");
    let again = MockHal::new();
    again.set_time(utc("2030-01-07T12:05:00Z"));
    engine.connected(again.clone(), BOX.to_vec()).await.unwrap();
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
    assert_eq!(reachability_handed(&again), [activated_area(routed(&[TABLET], &[], &[]), &[])]);
}

#[tokio::test]
pub(super) async fn a_confirm_names_the_window_it_confirms_and_one_that_is_not_open_is_refused() {
    let (engine, _mock, _tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    let Err(Error::Refused(other)) = engine.confirm(RevisionId(3), RevisionId(3), root_on_the_web()).await else {
        panic!("confirmed a window that isn't open")
    };
    let Err(Error::Refused(nobody)) = engine.confirm(window.id, window.id, None).await else {
        panic!("confirmed by nobody")
    };
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();
    let Err(Error::Refused(again)) = engine.confirm(window.id, window.id, root_on_the_web()).await else {
        panic!("confirmed twice")
    };

    assert_eq!((other.kind, other.code()), (RefusalKind::NotFound, "not_pending"));
    assert_eq!((nobody.kind, nobody.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
    assert_eq!(again.message(), "No change is pending in window 4: it was confirmed or reverted.");
}

#[tokio::test]
pub(super) async fn a_rollback_to_a_revision_there_is_not_or_to_the_state_it_is_in_is_refused_and_nothing_changes() {
    let (engine, _mock, _tablet) = with_three_revisions().await;

    let Err(Error::Refused(missing)) = engine.roll_back(RevisionId(9), root_on_the_web(), None).await else {
        panic!("rolled back to revision 9")
    };
    let Err(Error::Refused(there)) = engine.roll_back(RevisionId(3), root_on_the_web(), None).await else {
        panic!("rolled back to where it is")
    };

    assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_revision"));
    assert_eq!((there.kind, there.code()), (RefusalKind::Invalid, "already_there"));
    assert_eq!(there.message(), "Nothing would change: the router is already set up as at revision 3.");
    assert_eq!(summaries(&engine).len(), 3);
    assert_eq!(engine.confirm_window().unwrap(), None);
}

#[tokio::test]
pub(super) async fn a_change_undone_by_hand_leaves_the_appliance_as_at_the_revision_before_it_which_is_listed_so() {
    let (engine, _mock, tablet) = with_three_revisions().await;
    let same = |engine: &Engine| {
        engine.latest_revisions(None).unwrap().into_iter().map(|r| (r.id.0, r.status.same_as_now)).collect::<Vec<_>>()
    };
    assert_eq!(same(&engine), [(3, true), (2, false), (1, false)]);

    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    engine.update_device(&tablet, &rename("tablet"), root_on_the_web(), None).await.unwrap();

    assert_eq!(same(&engine), [(5, true), (4, false), (3, true), (2, false), (1, false)]);
    let Err(Error::Refused(there)) = engine.roll_back(RevisionId(3), root_on_the_web(), None).await else {
        panic!("rolled back to where it is")
    };
    assert_eq!(there.message(), "Nothing would change: the router is already set up as at revision 3.");
}

#[tokio::test]
pub(super) async fn after_activate_the_wan_set_by_hand_and_a_groups_management_access_go_through_the_window() {
    let (engine, mock, _tablet) = with_three_revisions().await;

    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web(), None).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4), "applied at once");
    let window = engine.confirm_window().unwrap().expect("pending");
    assert_eq!(window.status.revisions[0].status.summary, "Set the WAN to port 4");
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert_eq!(wan_port(&mock), None, "reverted: activated with no WAN");

    let on = GroupSpecPatch { management: Some(true), ..Default::default() };
    engine.update_group(&GroupId::visitors(), &on, root_on_the_web(), None).await.unwrap();

    assert!(mock.reachability().unwrap().groups[1].management, "applied at once");
    let window = engine.confirm_window().unwrap().expect("pending");
    assert_eq!(window.status.revisions[0].status.summary, "Turned on management access for access group \"Visitors\"");
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:03:00Z"));
    clock_at(&engine, &mock, "2030-01-07T12:03:00Z").await;
    assert!(!mock.reachability().unwrap().groups[1].management, "reverted");
    assert!(!engine.group(&GroupId::visitors()).unwrap().spec.management);
}

#[tokio::test]
pub(super) async fn a_change_made_while_a_change_is_pending_is_applied_at_once_and_joins_the_window_restarting_its_90_seconds()
 {
    let (engine, mock, tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    let mut live = engine.subscribe();
    mock.set_time(utc("2030-01-07T12:01:00Z"));

    // Not risky by itself, and from another client: it joins all the same.
    let other = Some(Author { account: AccountId::root(), via: Via::Cli });
    let renamed = engine.update_device(&tablet, &rename("Kitchen tablet"), other, None).await.unwrap();

    assert_eq!(renamed.spec.name, "Kitchen tablet", "applied at once");
    let window = engine.confirm_window().unwrap().expect("still open");
    let pending: Vec<_> = window.status.revisions.iter().map(|r| (r.id, r.status.summary.as_str())).collect();
    assert_eq!(
        pending,
        [
            (RevisionId(4), "Rolled back to revision 1"),
            (RevisionId(5), "Renamed device \"tablet\" to \"Kitchen tablet\"")
        ]
    );
    assert_eq!(window.id, RevisionId(4), "the same window");
    assert_eq!(window.status.reverts_to, RevisionId(3));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:30Z"), "90 seconds from the rename");
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T12:02:30Z"));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::ConfirmWindow(Some(window))), "{announced:?}");

    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert!(engine.confirm_window().unwrap().is_some(), "the first deadline is no longer the one");
}

#[tokio::test]
pub(super) async fn a_rollback_made_while_a_change_is_pending_answers_the_window_it_joined_and_its_confirm_keeps_every_change_in_it()
 {
    let (engine, mock, tablet) = with_three_revisions().await;
    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web(), None).await.unwrap();
    mock.set_time(utc("2030-01-07T12:00:30Z"));

    let window = engine.roll_back(RevisionId(2), root_on_the_web(), None).await.unwrap();

    let pending: Vec<_> = window.status.revisions.iter().map(|r| r.status.summary.as_str()).collect();
    assert_eq!(pending, ["Set the WAN to port 4", "Rolled back to revision 2"]);
    assert_eq!((window.id, window.status.reverts_to), (RevisionId(4), RevisionId(3)));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:00Z"));

    engine.confirm(window.id, RevisionId(5), root_on_the_web()).await.unwrap();

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(mock.alarm(), Some(Alarm::default()), "nothing to wake the core for");
    clock_at(&engine, &mock, "2030-01-07T12:10:00Z").await;
    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 2", "nothing reverted");
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home", "the rollback stays");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(wan_port(&mock), None, "revision 2 had no WAN: the rollback set none");
}

#[tokio::test]
pub(super) async fn a_schedule_made_and_overridden_while_a_change_is_pending_joins_the_window_and_reverts_with_it() {
    let (engine, mock, _tablet) = with_three_revisions().await;
    let before = mock.internet_off();
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    mock.set_time(utc("2030-01-07T12:00:20Z"));
    engine.create_schedule(&every_day("Lunch", &[GroupId::home()], "11:00", "13:00"), root_on_the_web()).await.unwrap();
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-07T13:00:00Z")]), "applied at once");
    mock.set_time(utc("2030-01-07T12:00:40Z"));

    engine
        .override_block(&one(), state::OverrideKind::End, utc("2030-01-07T11:00:00Z"), root_on_the_web())
        .await
        .unwrap();

    assert_eq!(mock.internet_off(), off(&[]), "applied at once");
    let window = engine.confirm_window().unwrap().expect("still open");
    let pending: Vec<_> = window.status.revisions.iter().map(|r| r.status.summary.as_str()).collect();
    assert_eq!(
        pending,
        [
            "Rolled back to revision 1",
            "Created schedule \"Lunch\"",
            "Ended schedule \"Lunch\" early, on Mon 7 Jan at 12:00"
        ]
    );
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:10Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T12:02:10Z"));

    clock_at(&engine, &mock, "2030-01-07T12:02:10Z").await;

    assert_eq!(engine.schedules().unwrap(), vec![]);
    assert_eq!(mock.internet_off(), before);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 to 6: nobody confirmed them");
}

#[tokio::test]
pub(super) async fn a_window_that_gathers_more_changes_than_a_page_of_revisions_holds_them_all_under_its_id() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let first = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    for n in 1..=REVISIONS_PER_PAGE {
        engine.update_device(&tablet, &rename(&format!("tablet {n}")), root_on_the_web(), None).await.unwrap();
    }

    let window = engine.confirm_window().unwrap().expect("still open");

    assert_eq!(window.id, first.id);
    assert_eq!(window.status.revisions.len(), REVISIONS_PER_PAGE + 1);
    assert_eq!(window.status.revisions[0].status.summary, "Rolled back to revision 1");
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 to 104: nobody confirmed them");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
}

#[tokio::test]
pub(super) async fn a_change_that_comes_after_the_deadline_by_the_hals_clock_is_refused_and_the_window_reverts_first() {
    let (engine, mock, tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    // The deadline passes, and the HAL's reading of it hasn't reached the core yet.
    mock.set_time(utc("2030-01-07T12:01:31Z"));

    let Err(Error::Refused(late)) =
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await
    else {
        panic!("a change restarted a window that had run out")
    };

    assert_eq!((late.kind, late.code()), (RefusalKind::Conflict, "reverted"));
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine)[3..], ["Rolled back to revision 1", "Reverted revision 4: nobody confirmed it"]);
    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]), "the HAL has revision 3's state");
    assert_eq!(mock.alarm(), Some(Alarm::default()));
}

#[tokio::test]
pub(super) async fn with_no_confirm_every_change_in_the_window_reverts_together_as_one_revision() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let confirmed = (mock.reachability(), mock.rate_limits());
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    mock.set_time(utc("2030-01-07T12:01:00Z"));
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

    clock_at(&engine, &mock, "2030-01-07T12:02:30Z").await;

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!((mock.reachability(), mock.rate_limits()), confirmed, "the HAL has revision 3's state again");
    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    let revert = engine.revisions().unwrap().pop().unwrap();
    let by_itself = RevisionStatus {
        made_at: utc("2030-01-07T12:02:30Z"),
        made_by: None,
        summary: "Reverted revisions 4 and 5: nobody confirmed them".into(),
        same_as_now: true,
    };
    assert_eq!(revert, Revision { id: RevisionId(6), status: by_itself });
}

#[tokio::test]
pub(super) async fn a_confirm_that_comes_after_the_deadline_by_the_hals_clock_is_refused_and_the_change_reverts() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    // The deadline passes, and the HAL's reading of it hasn't reached the core yet.
    mock.set_time(utc("2030-01-07T12:01:31Z"));

    let Err(Error::Refused(late)) = engine.confirm(window.id, window.id, root_on_the_web()).await else {
        panic!("confirmed after the deadline")
    };

    assert_eq!((late.kind, late.code()), (RefusalKind::NotFound, "not_pending"));
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
}

#[tokio::test]
pub(super) async fn rolling_back_across_the_wan_and_a_schedule_hands_the_hal_every_area_as_it_was() {
    let (engine, mock, _tablet) = with_three_revisions().await;
    let before = (mock.networks(), mock.dhcp(), mock.internet_off(), mock.reachability(), mock.rate_limits());
    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web(), None).await.unwrap();
    engine.confirm(RevisionId(4), RevisionId(4), root_on_the_web()).await.unwrap();
    engine.create_schedule(&every_day("Lunch", &[GroupId::home()], "11:00", "13:00"), root_on_the_web()).await.unwrap();
    engine
        .update_device(&engine.devices().unwrap()[0].id, &move_to(GroupId::visitors()), root_on_the_web(), None)
        .await
        .unwrap();
    assert_ne!(
        (mock.networks(), mock.dhcp(), mock.internet_off()),
        (before.0.clone(), before.1.clone(), before.2.clone())
    );

    let window = engine.roll_back(RevisionId(3), root_on_the_web(), None).await.unwrap();
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();

    assert_eq!((mock.networks(), mock.dhcp(), mock.internet_off(), mock.reachability(), mock.rate_limits()), before);
    assert_eq!(engine.schedules().unwrap(), vec![]);
}
