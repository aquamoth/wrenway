//! The engine's tests: changesets: several operations at once, and their preview.

use super::*;

/// A changeset of these operations, written as a client writes them, with no preview behind it.
pub(super) fn changeset(operations: serde_json::Value) -> ChangesetSpec {
    serde_json::from_value(serde_json::json!({ "operations": operations })).unwrap()
}

/// Everything announced so far.
pub(super) fn drained(live: &mut broadcast::Receiver<Changed>) -> Vec<Changed> {
    std::iter::from_fn(|| live.try_recv().ok()).collect()
}

#[tokio::test]
pub(super) async fn a_single_write_and_a_changeset_of_it_hand_over_and_announce_the_same() {
    let moved = serde_json::json!([
        { "op": "update_device", "id": "1", "spec": { "group": "visitors", "paused": true } },
    ]);
    let (single, single_hal, tablet) = activated_with_a_tablet().await;
    let (set, set_hal, _) = activated_with_a_tablet().await;
    let (mut single_live, mut set_live) = (single.subscribe(), set.subscribe());
    single_hal.clear_calls();
    set_hal.clear_calls();

    let patch = DeviceSpecPatch { group: Some(GroupId::visitors()), paused: Some(true), ..Default::default() };
    single.update_device(&tablet, &patch, root_on_the_web(), None).await.unwrap();
    set.apply(&changeset(moved), root_on_the_web(), None).await.unwrap();

    // Each engine picked a RADIUS secret of its own.
    let without_secret = |calls: Vec<Call>| {
        calls.into_iter().map(|call| match call {
            Call::ApplyRadius(radius) => Call::ApplyRadius(wrenway_hal::Radius { secret: String::new(), ..radius }),
            call => call,
        })
    };
    assert!(without_secret(single_hal.calls()).eq(without_secret(set_hal.calls())));
    let announced = drained(&mut single_live);
    assert!(announced.iter().any(|c| matches!(c, Changed::Device(_))), "{announced:?}");
    assert_eq!(announced, drained(&mut set_live));
}

#[tokio::test]
pub(super) async fn a_changeset_applies_every_operation_at_once_as_one_revision_and_the_hal_gets_them_all() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let mut live = engine.subscribe();

    let applied = engine
        .apply(
            &changeset(serde_json::json!([
                { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet", "group": "home" } },
                { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
                { "op": "create_schedule", "spec": every_day("Lunch", &[GroupId::home()], "11:00", "13:00") },
            ])),
            root_on_the_web(),
            None,
        )
        .await
        .unwrap();

    let summary = "Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home; \
                       Paused access group \"Visitors\"; Created schedule \"Lunch\"";
    assert_eq!(summaries(&engine), ["Activated", summary]);
    let revision = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(applied.status.revision, Some(revision.clone()));
    assert_eq!(applied.status.pending, None, "nothing in it is risky");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "Kitchen tablet");
    assert!(engine.group(&GroupId::visitors()).unwrap().spec.paused);
    assert_eq!(engine.schedule(&one()).unwrap().spec.name, "Lunch");
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));
    let heard: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    for item in [
        Changed::Revision(revision),
        Changed::Device(engine.device(&tablet).unwrap()),
        Changed::Group(engine.group(&GroupId::visitors()).unwrap()),
        Changed::Schedule(engine.schedule(&one()).unwrap()),
    ] {
        assert!(heard.contains(&item), "{item:?} wasn't announced: {heard:?}");
    }
}

#[tokio::test]
pub(super) async fn a_changeset_with_one_operation_that_can_not_be_made_makes_none_of_them_and_says_which() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    mock.clear_calls();

    let some_impossible = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
        { "op": "update_group", "id": "home", "spec": { "paused": true } },
        { "op": "update_device", "id": tablet, "spec": { "group": "garage" } },
    ]));

    let refusal = refused(engine.apply(&some_impossible, root_on_the_web(), None).await);

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_group"));
    assert_eq!(refusal.message(), "Operation 3: There is no access group garage.");
    assert_eq!(summaries(&engine), ["Activated"]);
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    assert!(!engine.group(&GroupId::home()).unwrap().spec.paused);
    assert_eq!(handed(&mock), [], "the HAL was handed nothing");
}

#[tokio::test]
pub(super) async fn a_changeset_that_changes_nothing_makes_no_revision() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let nothing = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "group": "untrusted", "paused": false } },
        { "op": "update_group", "id": "home", "spec": { "name": "Home" } },
        { "op": "update_wan", "id": "1", "spec": {} },
    ]));

    let applied = engine.apply(&nothing, root_on_the_web(), None).await.unwrap();

    assert_eq!(applied.status, AppliedStatus { revision: None, pending: None });
    assert_eq!(summaries(&engine), ["Activated"]);
    let preview = engine.preview(&nothing, None).await.unwrap();
    assert_eq!(
        preview.status,
        PreviewStatus { summary: None, diff: vec![], warnings: vec![], risky: false, joins: None }
    );
}

#[tokio::test]
pub(super) async fn a_preview_answers_what_would_change_and_the_revision_it_was_made_against_and_changes_nothing() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let device = engine.device(&tablet).unwrap();
    let home = engine.group(&GroupId::home()).unwrap();
    mock.clear_calls();
    let mut live = engine.subscribe();
    let wanted = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet", "group": "home" } },
        { "op": "create_schedule", "spec": every_day("Lunch", &[GroupId::home()], "11:00", "13:00") },
    ]));

    let preview = engine.preview(&wanted, None).await.unwrap();

    assert_eq!(preview.spec, ChangesetSpec { base: Some(RevisionId(1)), ..wanted });
    let status = preview.status;
    assert_eq!(
        status.summary.as_deref(),
        Some("Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home; Created schedule \"Lunch\"")
    );
    assert_eq!((status.warnings, status.risky), (vec![], false));
    let [
        Difference::Devices { id: device_id, before: Some(device_before), after: Some(device_after) },
        Difference::Groups { id: group_id, before: Some(group_before), after: Some(group_after) },
        Difference::Schedules { id: schedule_id, before: None, after: Some(schedule) },
    ] = &status.diff[..]
    else {
        panic!("not the diff: {:?}", status.diff)
    };
    assert_eq!((device_id, device_before), (&tablet, &device));
    let renamed = DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false, icon: None };
    assert_eq!(device_after.id, tablet);
    assert_eq!(device_after.spec, renamed);
    assert!(device_after.status.shown, "placed in Home even while offline");
    // Home is no different as people set it, but the schedule covers it now: its next block.
    assert_eq!((group_id, group_before), (&GroupId::home(), &home));
    assert_eq!(times(&group_after.status.next_block), from_to("2030-01-01T11:00:00Z", "2030-01-01T13:00:00Z"));
    assert_eq!((schedule_id, schedule.spec.name.as_str()), (&one(), "Lunch"));
    assert_eq!(engine.device(&tablet).unwrap(), device, "nothing changed");
    assert_eq!(engine.schedules().unwrap(), vec![]);
    assert_eq!(summaries(&engine), ["Activated"]);
    assert_eq!(handed(&mock), [], "the HAL was handed nothing");
    assert!(live.try_recv().is_err(), "nobody heard of anything");
}

/// The changeset of these operations as a preview of them now hands it back, ready to apply.
pub(super) async fn previewed(engine: &Engine, operations: serde_json::Value) -> ChangesetSpec {
    engine.preview(&changeset(operations), None).await.unwrap().spec
}

pub(super) fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> Refusal {
    match result {
        Err(Error::Refused(refusal)) => refusal,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
pub(super) async fn applying_a_previewed_changeset_is_refused_once_something_it_touches_changed_and_not_for_anything_else()
 {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let rename =
        previewed(&engine, serde_json::json!([{ "op": "update_device", "id": tablet, "spec": { "name": "Kitchen" } }]))
            .await;
    let pause_home =
        previewed(&engine, serde_json::json!([{ "op": "update_group", "id": "home", "spec": { "paused": true } }]))
            .await;

    // Meanwhile another client moves the tablet: the rename touches it, pausing Home doesn't.
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

    let stale = refused(engine.apply(&rename, root_on_the_web(), None).await);
    assert_eq!((stale.kind, stale.code()), (RefusalKind::Conflict, "changed_since_preview"));
    assert_eq!(stale.message(), "Device 1 changed since this changeset was previewed at revision 1: preview it again.");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    let again = refused(engine.preview(&rename, None).await);
    assert_eq!(again.code(), "changed_since_preview", "a preview of it says so too");
    engine.apply(&pause_home, root_on_the_web(), None).await.unwrap();
    assert!(engine.group(&GroupId::home()).unwrap().spec.paused);
    assert_eq!(summaries(&engine), ["Activated", "Moved device \"tablet\" to Home", "Paused access group \"Home\""]);
}

#[tokio::test]
pub(super) async fn of_two_previewed_changesets_that_create_a_schedule_the_second_is_refused_once_the_first_is_applied()
{
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    let create = |name| {
        serde_json::json!([
            { "op": "create_schedule", "spec": every_day(name, &[GroupId::home()], "11:00", "13:00") }
        ])
    };
    let lunch = previewed(&engine, create("Lunch")).await;
    let dinner = previewed(&engine, create("Dinner")).await;

    engine.apply(&lunch, root_on_the_web(), None).await.unwrap();
    let second = refused(engine.apply(&dinner, root_on_the_web(), None).await);

    assert_eq!(
        second.message(),
        "The schedules changed since this changeset was previewed at revision 1: preview it again."
    );
    let gone = ChangesetSpec { base: Some(RevisionId(9)), ..lunch };
    assert_eq!(refused(engine.apply(&gone, root_on_the_web(), None).await).code(), "no_such_revision");
    assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Lunch\""]);
}

// The device a request comes from is handed in, as the API does from the request's address.

/// Whether the HAL was last handed Home with management access.
pub(super) fn home_manages(mock: &MockHal) -> bool {
    mock.reachability().unwrap().groups.iter().any(|group| group.id == "home" && group.management)
}

#[tokio::test]
pub(super) async fn a_changeset_that_cuts_the_callers_own_management_access_is_risky_in_its_preview_and_goes_through_the_window()
 {
    let (engine, mock, tablet) = with_three_revisions().await;
    // Another group has it, so Home's may be turned off.
    let on = GroupSpecPatch { management: Some(true), ..Default::default() };
    engine.update_group(&GroupId::visitors(), &on, root_on_the_web(), None).await.unwrap();
    let window = engine.confirm_window().unwrap().unwrap();
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();
    let off = changeset(serde_json::json!([
        { "op": "update_group", "id": "home", "spec": { "management": false } },
    ]));

    let preview = engine.preview(&off, Some(&tablet)).await.unwrap();

    assert!(preview.status.risky);
    let codes: Vec<_> = preview.status.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(codes, ["cuts_your_management_access", "management_access"]);
    let from_elsewhere = engine.preview(&off, None).await.unwrap();
    let codes: Vec<_> = from_elsewhere.status.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(codes, ["management_access"], "risky for Home's devices, but not the caller's own");

    let applied = engine.apply(&preview.spec, root_on_the_web(), Some(&tablet)).await.unwrap();

    assert!(!home_manages(&mock), "applied at once");
    let revision = applied.status.revision.unwrap();
    let window = applied.status.pending.expect("pending in the window");
    assert_eq!((window.id, window.status.revisions.clone()), (revision.id, vec![revision]));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:01:30Z"));
    assert_eq!(engine.confirm_window().unwrap(), Some(window));
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert!(engine.group(&GroupId::home()).unwrap().spec.management, "reverted, nobody confirmed it");
    assert!(home_manages(&mock));
}

#[tokio::test]
pub(super) async fn the_lockout_rules_refuse_a_single_write_a_changeset_and_its_preview_from_the_device_alike() {
    let (engine, _mock, tablet) = with_three_revisions().await;
    let before = summaries(&engine);
    let pause_home_too = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
        { "op": "update_group", "id": "home", "spec": { "paused": true } },
    ]));

    let codes = [
        refused(engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), Some(&tablet)).await),
        refused(engine.update_group(&GroupId::home(), &pause_group(true), root_on_the_web(), Some(&tablet)).await),
        refused(engine.preview(&pause_home_too, Some(&tablet)).await),
        refused(engine.apply(&pause_home_too, root_on_the_web(), Some(&tablet)).await),
    ]
    .map(|refusal| refusal.code());

    assert_eq!(codes, ["cuts_your_own_access"; 4]);
    assert_eq!(summaries(&engine), before, "nothing changed");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
}

#[tokio::test]
pub(super) async fn a_changeset_applied_while_a_change_is_pending_joins_the_window_as_one_revision_and_its_preview_says_so()
 {
    let (engine, mock, tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    mock.set_time(utc("2030-01-07T12:01:00Z"));
    let both = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
        { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
    ]));

    let preview = engine.preview(&both, None).await.unwrap();

    assert!(!preview.status.risky, "not risky by itself");
    assert_eq!(preview.status.joins, Some(window.clone()), "it would join the window open now");

    let applied = engine.apply(&preview.spec, root_on_the_web(), None).await.unwrap();

    let revision = applied.status.revision.expect("one revision");
    assert_eq!(revision.id, RevisionId(5));
    let joined = applied.status.pending.expect("pending in the window it joined");
    assert_eq!(joined.id, window.id);
    assert_eq!(joined.status.revisions[1..], [revision]);
    assert_eq!(joined.status.deadline.0.timestamp(), utc("2030-01-07T12:02:30Z"), "90 seconds from it");
    assert_eq!(engine.confirm_window().unwrap(), Some(joined));
    clock_at(&engine, &mock, "2030-01-07T12:02:30Z").await;
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 and 5: nobody confirmed them");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    assert!(!engine.group(&GroupId::visitors()).unwrap().spec.paused);
    let nothing_open = engine.preview(&both, None).await.unwrap();
    assert_eq!(nothing_open.status.joins, None);
}
