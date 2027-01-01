//! The engine's tests: schedules.

use super::*;

//
// The mock's clock tells UTC. 2030-01-07 is a Monday.

pub(super) fn time(text: &str) -> state::TimeOfDay {
    state::TimeOfDay::try_from(text.to_string()).unwrap()
}

/// A schedule on `groups`, every day from `start` to `end`.
pub(super) fn every_day(name: &str, groups: &[GroupId], start: &str, end: &str) -> ScheduleSpec {
    use state::Day::*;
    let days = vec![Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday];
    let block = state::BlockSpec { days, start: time(start), end: time(end) };
    ScheduleSpec { name: name.into(), groups: groups.to_vec(), blocks: vec![block], active: true }
}

pub(super) fn utc(text: &str) -> jiff::Timestamp {
    text.parse().unwrap()
}

/// The HAL's clock reaches `at`, and says so: its alarm went off, or it jumped.
pub(super) async fn clock_at(engine: &Engine, mock: &MockHal, at: &str) {
    mock.set_time(utc(at));
    engine.observed(Observation::clock(ClockReading::new(utc(at), jiff::SignedDuration::from_hours(1)))).await.unwrap();
}

/// An activated appliance whose HAL's clock stands at `at`.
pub(super) async fn activated_at(at: &str) -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();
    clock_at(&engine, &mock, at).await;
    (engine, mock)
}

pub(super) fn off(groups: &[(&str, &str)]) -> Option<InternetOff> {
    let groups = groups.iter().map(|(id, until)| InternetOffGroup { id: (*id).into(), until: Some(Time(utc(until))) });
    Some(InternetOff { groups: groups.collect() })
}

pub(super) fn wakes_at(at: &str) -> Option<Alarm> {
    Some(Alarm { wake_at: Some(Time(utc(at))) })
}

pub(super) fn one() -> ScheduleId {
    ScheduleId("1".into())
}

/// When a block starts and ends, by UTC.
pub(super) fn times(block: &Option<crate::resources::Block>) -> Option<(String, String)> {
    block.as_ref().map(|b| (b.start.0.timestamp().to_string(), b.end.0.timestamp().to_string()))
}

pub(super) fn from_to(start: &str, end: &str) -> Option<(String, String)> {
    Some((start.into(), end.into()))
}

#[tokio::test]
pub(super) async fn a_new_schedule_is_a_revision_and_the_hal_is_woken_when_its_next_block_starts() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    let mut live = engine.subscribe();

    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    let schedule = engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();

    assert_eq!(schedule.id, one());
    assert_eq!(schedule.spec, bedtime);
    assert_eq!(times(&schedule.status.running), None);
    assert_eq!(times(&schedule.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    assert_eq!(engine.schedules().unwrap(), std::slice::from_ref(&schedule));
    assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Bedtime\""]);
    assert_eq!(mock.internet_off(), off(&[]), "nothing runs yet");
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
    let home = engine.group(&GroupId::home()).unwrap();
    assert_eq!(times(&home.status.next_block), times(&schedule.status.next));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
    assert!(announced.contains(&Changed::Group(home)), "{announced:?}");
}

#[tokio::test]
pub(super) async fn while_a_block_runs_its_groups_internet_is_off_and_the_management_stays_reachable() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;

    let both = every_day("Bedtime", &[GroupId::home(), GroupId::visitors()], "21:00", "07:00");
    let schedule = engine.create_schedule(&both, root_on_the_web()).await.unwrap();

    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z"), ("visitors", "2030-01-08T07:00:00Z")]));
    assert_eq!(
        mock.reachability(),
        Some(activated_area(routed(&[], &[], &[]), &[])),
        "reachability, management included, is untouched"
    );
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T07:00:00Z"), "woken when it ends");
    assert_eq!(times(&schedule.status.running), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    let home = engine.group(&GroupId::home()).unwrap().status;
    assert_eq!(home.access, crate::resources::Access::Limited);
    assert_eq!(times(&home.limited_by), times(&schedule.status.running));
    let untrusted = engine.group(&GroupId::untrusted()).unwrap().status;
    assert_eq!(untrusted.access, crate::resources::Access::Free);
}

#[tokio::test]
pub(super) async fn when_the_hals_alarm_goes_off_at_the_end_of_a_block_the_internet_is_back_on_and_clients_hear_it() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    let mut live = engine.subscribe();

    clock_at(&engine, &mock, "2030-01-08T07:00:00Z").await;

    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"), "the next start");
    assert_eq!(engine.group(&GroupId::home()).unwrap().status.access, crate::resources::Access::Free);
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Group(engine.group(&GroupId::home()).unwrap())), "{announced:?}");
    assert!(announced.contains(&Changed::Schedule(engine.schedule(&one()).unwrap())), "{announced:?}");
    assert_eq!(summaries(&engine).len(), 2, "a block ending is no revision: nobody changed anything");

    clock_at(&engine, &mock, "2030-01-08T21:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]));
}

#[tokio::test]
pub(super) async fn the_hal_is_handed_the_next_alarm_after_each_one_goes_off_even_when_it_is_the_same_time() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    mock.clear_calls();

    // A reading that changes nothing (the clock jumped a minute): the HAL may have dropped its
    // alarm, so it gets it again.
    clock_at(&engine, &mock, "2030-01-07T12:01:00Z").await;

    assert_eq!(mock.calls(), vec![Call::ApplyAlarm(Alarm { wake_at: Some(Time(utc("2030-01-07T21:00:00Z"))) })]);
}

#[tokio::test]
pub(super) async fn a_clock_that_jumps_into_a_block_turns_the_internet_off_and_one_that_jumps_back_out_turns_it_on() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();

    clock_at(&engine, &mock, "2030-01-10T02:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-10T07:00:00Z")]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-10T07:00:00Z"));

    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
}

#[tokio::test]
pub(super) async fn a_deactivated_schedule_turns_nothing_off_until_it_is_activated_again() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    let deactivate = ScheduleSpecPatch { active: Some(false), ..Default::default() };
    let activate = ScheduleSpecPatch { active: Some(true), ..Default::default() };

    let off_now = engine.update_schedule(&one(), &deactivate, root_on_the_web()).await.unwrap();
    assert!(!off_now.spec.active);
    assert_eq!((times(&off_now.status.running), times(&off_now.status.next)), (None, None));
    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), Some(Alarm { wake_at: None }));
    clock_at(&engine, &mock, "2030-01-08T22:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]), "not the next night either");

    engine.update_schedule(&one(), &activate, root_on_the_web()).await.unwrap();
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]));
    assert_eq!(
        summaries(&engine)[1..],
        ["Created schedule \"Bedtime\"", "Deactivated schedule \"Bedtime\"", "Activated schedule \"Bedtime\""]
    );
}

#[tokio::test]
pub(super) async fn a_schedule_is_changed_whole_field_by_field_and_a_change_that_changes_nothing_makes_no_revision() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();

    let earlier = ScheduleSpecPatch {
        blocks: Some(every_day("", &[], "11:00", "13:00").blocks),
        groups: Some(vec![GroupId::untrusted()]),
        ..Default::default()
    };
    let changed = engine.update_schedule(&one(), &earlier, root_on_the_web()).await.unwrap();
    let same = ScheduleSpecPatch { name: Some("Bedtime".into()), ..Default::default() };
    engine.update_schedule(&one(), &same, root_on_the_web()).await.unwrap();

    assert_eq!(changed.spec.groups, vec![GroupId::untrusted()]);
    assert_eq!(times(&changed.status.running), from_to("2030-01-07T11:00:00Z", "2030-01-07T13:00:00Z"));
    assert_eq!(mock.internet_off(), off(&[("untrusted", "2030-01-07T13:00:00Z")]));
    assert_eq!(
        summaries(&engine)[1..],
        [
            "Created schedule \"Bedtime\"",
            "Set schedule \"Bedtime\" to cover Untrusted and set it to 11:00–13:00 every day"
        ]
    );
}

#[tokio::test]
pub(super) async fn a_schedule_that_can_not_be_made_is_refused_and_nothing_changes() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let nobody = every_day("Bedtime", &[], "21:00", "07:00");
    let Err(Error::Refused(refusal)) = engine.create_schedule(&nobody, root_on_the_web()).await else {
        panic!("a schedule with no group was made")
    };
    let Err(Error::Refused(missing)) =
        engine.update_schedule(&ScheduleId("7".into()), &ScheduleSpecPatch::default(), root_on_the_web()).await
    else {
        panic!("schedule 7 was changed")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_groups"));
    assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_schedule"));
    assert_eq!(missing.message(), "There is no schedule 7.");
    assert_eq!(engine.schedules().unwrap(), []);
    assert_eq!(summaries(&engine), ["Activated"]);
    assert_eq!(mock.calls(), vec![], "the HAL was asked nothing");
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
pub(super) async fn after_activate_a_schedule_from_nobody_signed_in_is_refused() {
    let (engine, _mock) = activated_at("2030-01-07T12:00:00Z").await;

    let Err(Error::Refused(refusal)) =
        engine.create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), None).await
    else {
        panic!("a schedule from nobody was made")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
    assert_eq!(engine.schedules().unwrap(), []);
}

#[tokio::test]
pub(super) async fn a_deleted_schedule_turns_nothing_off_any_more_and_clients_hear_every_schedule_without_it() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    let homework = engine
        .create_schedule(&every_day("Homework", &[GroupId::visitors()], "16:00", "18:00"), root_on_the_web())
        .await
        .unwrap();
    let mut live = engine.subscribe();

    engine.delete_schedule(&one(), root_on_the_web()).await.unwrap();

    assert_eq!(engine.schedules().unwrap(), std::slice::from_ref(&homework));
    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T16:00:00Z"));
    assert_eq!(summaries(&engine).last().unwrap(), "Deleted schedule \"Bedtime\"");
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Schedules(vec![homework])), "{announced:?}");
    let Err(Error::Refused(gone)) = engine.delete_schedule(&one(), root_on_the_web()).await else {
        panic!("deleted twice")
    };
    assert_eq!(gone.code(), "no_such_schedule");
}

#[tokio::test]
pub(super) async fn schedules_survive_a_restart_and_a_block_that_runs_is_handed_to_the_hal_as_it_connects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        mock.set_time(utc("2030-01-07T12:00:00Z"));
        engine.connected(mock, BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    assert_eq!(engine.schedules().unwrap().len(), 1, "known before any HAL connects");
    let later = MockHal::new();
    later.set_time(utc("2030-01-07T23:30:00Z"));
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(later.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));
    assert_eq!(later.alarm(), wakes_at("2030-01-08T07:00:00Z"));
    let running = engine.schedule(&one()).unwrap().status.running;
    assert_eq!(times(&running), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}

#[tokio::test]
pub(super) async fn blocks_follow_the_time_zone_saved_with_the_admin_password() {
    let (engine, mock) = connected_engine().await;
    mock.set_time(utc("2030-01-07T12:00:00Z"));
    engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();

    // 21:00 in New York is 02:00 UTC in winter.
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
}

#[tokio::test]
pub(super) async fn a_restore_that_brings_another_time_zone_tells_the_time_in_it_at_once() {
    // A router in New York with a bedtime at 21:00, its configuration downloaded.
    let (there, there_hal) = connected_engine().await;
    there_hal.set_time(utc("2030-01-07T12:00:00Z"));
    there.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
    there.activate(root_on_the_web()).await.unwrap();
    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    there.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    let (_, file) = there.configuration(PASSWORD, false).await.unwrap();
    // This router tells the time in UTC.
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;

    let restored = engine.restore(brought(file), PASSWORD, root_on_the_web(), None).await.unwrap();
    let Restored::InHistory(window) = restored else { panic!("restored as a revision") };
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();

    // With no new reading of the HAL's clock: 21:00 in New York is 02:00 UTC in winter.
    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
}

#[tokio::test]
pub(super) async fn until_the_admin_password_is_saved_the_time_is_told_in_utc_and_then_in_the_zone_saved_with_it() {
    let (engine, mock) = connected_engine().await;
    mock.set_time(utc("2030-01-07T12:00:00Z"));
    engine.create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), None).await.unwrap();
    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00+00:00[UTC]");
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
    let mut live = engine.subscribe();

    engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();

    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let schedule = engine.schedule(&one()).unwrap();
    assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
}

#[tokio::test]
pub(super) async fn the_time_zone_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let later = MockHal::new();
    later.set_time(utc("2030-01-08T03:00:00Z"));
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    // 22:00 in New York: in the block, which ends at 07:00 there, 12:00 UTC.
    assert_eq!(later.internet_off(), off(&[("home", "2030-01-08T12:00:00Z")]));
    let running = engine.schedule(&one()).unwrap().status.running.unwrap();
    assert_eq!(running.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
}

#[tokio::test]
pub(super) async fn a_time_zone_the_appliance_does_not_know_is_refused_and_no_password_is_saved() {
    let (engine, _mock) = connected_engine().await;

    let Err(Error::Refused(refusal)) = engine.save_password(PASSWORD, Some("Atlantis/Lost"), None).await else {
        panic!("saved")
    };

    assert_eq!(refusal.code(), "unknown_time_zone");
    assert!(!engine.password_saved().unwrap());
}

// ---- overrides: skip, delay, end ----

/// Makes an override of `kind` on the block of schedule 1 that starts at `block` as scheduled.
pub(super) async fn override_one(engine: &Engine, kind: state::OverrideKind, block: &str) -> Result<Schedule, Error> {
    engine.override_block(&one(), kind, utc(block), root_on_the_web()).await
}

/// An activated appliance whose HAL's clock stands at `at`, with Bedtime on Home every night from
/// 21:00 to 07:00.
pub(super) async fn bedtime_at(at: &str) -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = activated_at(at).await;
    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    (engine, mock)
}

#[tokio::test]
pub(super) async fn skipping_the_next_block_is_a_revision_and_the_internet_stays_on_through_it_until_the_block_after_it()
 {
    let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    let mut live = engine.subscribe();

    let schedule = override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();

    assert_eq!(times(&schedule.status.next), from_to("2030-01-08T21:00:00Z", "2030-01-09T07:00:00Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"));
    assert_eq!(summaries(&engine).last().unwrap(), "Skipped schedule \"Bedtime\" on Mon 7 Jan at 21:00");
    let home = engine.group(&GroupId::home()).unwrap();
    assert_eq!(times(&home.status.next_block), times(&schedule.status.next));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
    assert!(announced.contains(&Changed::Group(home)), "{announced:?}");

    clock_at(&engine, &mock, "2030-01-07T22:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]), "on through the skipped block");
    clock_at(&engine, &mock, "2030-01-08T21:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]), "the block after it runs");
}

#[tokio::test]
pub(super) async fn ending_the_running_block_turns_the_internet_back_on_at_once() {
    let (engine, mock) = bedtime_at("2030-01-07T22:10:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));

    let schedule = override_one(&engine, state::OverrideKind::End, "2030-01-07T21:00:00Z").await.unwrap();

    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"));
    assert_eq!(times(&schedule.status.running), None);
    assert_eq!(engine.group(&GroupId::home()).unwrap().status.access, crate::resources::Access::Free);
    assert_eq!(summaries(&engine).last().unwrap(), "Ended schedule \"Bedtime\" early, on Mon 7 Jan at 22:10");
}

#[tokio::test]
pub(super) async fn a_delayed_block_turns_the_internet_off_30_minutes_later_when_the_hals_alarm_goes_off() {
    let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;

    let schedule = override_one(&engine, state::OverrideKind::Delay, "2030-01-07T21:00:00Z").await.unwrap();

    assert_eq!(times(&schedule.status.next), from_to("2030-01-07T21:30:00Z", "2030-01-08T07:00:00Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:30:00Z"));
    clock_at(&engine, &mock, "2030-01-07T21:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]), "not at 21:00");
    clock_at(&engine, &mock, "2030-01-07T21:30:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));
}

#[tokio::test]
pub(super) async fn an_override_that_can_not_be_made_is_refused_and_nothing_changes() {
    let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let Err(Error::Refused(refusal)) = override_one(&engine, state::OverrideKind::End, "2030-01-07T21:00:00Z").await
    else {
        panic!("a block that hasn't started was ended")
    };
    let Err(Error::Refused(nobody)) =
        engine.override_block(&one(), state::OverrideKind::Skip, utc("2030-01-07T21:00:00Z"), None).await
    else {
        panic!("nobody signed in skipped a block")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "block_not_running"));
    assert_eq!(nobody.code(), "not_signed_in");
    assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Bedtime\""]);
    assert_eq!(handed(&mock), vec![], "the HAL was handed nothing");
    assert!(live.try_recv().is_err(), "nothing was announced");
    let next = engine.schedule(&one()).unwrap().status.next;
    assert_eq!(times(&next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}

#[tokio::test]
pub(super) async fn overrides_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        mock.set_time(utc("2030-01-07T20:00:00Z"));
        engine.connected(mock, BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
        override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let later = MockHal::new();
    later.set_time(utc("2030-01-07T22:00:00Z"));
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(later.internet_off(), off(&[]), "still skipped");
    assert_eq!(later.alarm(), wakes_at("2030-01-08T21:00:00Z"));
}

#[tokio::test]
pub(super) async fn a_schedule_deleted_and_made_again_under_its_id_has_none_of_its_overrides() {
    let (engine, _mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();

    engine.delete_schedule(&one(), root_on_the_web()).await.unwrap();
    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    let again = engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();

    assert_eq!(again.id, one());
    assert_eq!(times(&again.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}

#[tokio::test]
pub(super) async fn a_block_moved_to_another_start_and_back_has_none_of_its_overrides() {
    let (engine, _mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();
    let starting = |start: &str| ScheduleSpecPatch {
        blocks: Some(every_day("", &[], start, "07:00").blocks),
        ..Default::default()
    };

    engine.update_schedule(&one(), &starting("22:00"), root_on_the_web()).await.unwrap();
    let back = engine.update_schedule(&one(), &starting("21:00"), root_on_the_web()).await.unwrap();

    assert_eq!(times(&back.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}
