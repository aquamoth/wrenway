//! Schedules, worked out from the state and the time: each schedule's blocks as they fall on the
//! calendar, and each schedule as clients see it. This is the core's base implementation of
//! schedules: it works the blocks out here, and hands the HAL only which groups' internet is off now
//! (`internet_off.rs`) and when to wake the core next (`alarm.rs`).
//!
//! Every function takes the time as a reading of the HAL's clock in the appliance's time zone (a
//! `jiff::Zoned`), so the blocks follow the clocks at home: "21:00" is 21:00 there, before and after
//! a DST change, and a clock that jumps is simply another time to work them out from. `None` is a
//! time nobody can tell yet (no HAL has connected since the core started): then nothing runs and
//! nothing is next.
//!
//! Blocks are never stored. [`blocks`] is the one place they come from, so whatever changes them
//! (such as an override that skips one) changes the schedules' status, the groups' status, the
//! internet off area and the alarm together.

use std::mem::discriminant;

use jiff::{SignedDuration, Timestamp, ToSpan, Zoned};

use crate::{
    refusal::Refusal,
    resources::{Block, Moment, Schedule, ScheduleStatus},
    state::{BlockChange, GroupId, Override, OverrideKind, ScheduleId, ScheduleSpec, State},
};

/// Every block of every active schedule that runs at `now` or starts within the coming week, with
/// the overrides made on them, earliest start first. Every schedule with a block recurs within a
/// week, so the next block of each is among them.
pub fn blocks(state: &State, now: &Zoned) -> Vec<Block> {
    let mut blocks: Vec<Block> =
        state.schedules.iter().flat_map(|(id, spec)| blocks_of(id, spec, &state.overrides, now)).collect();
    blocks.sort_by_key(|b| b.start.0.timestamp());
    blocks
}

/// The blocks of one schedule that run at `now` or start within the coming week, earliest first.
/// A deactivated schedule has none.
///
/// Each block starts on a day of its spec at its start time, by the clocks at home, and ends at its
/// end time, on the next day when that is at or before the start. A time the clocks skip when they
/// go forward for DST is taken as the time they show an hour later (02:30 is 03:30 that night); a
/// time they show twice when they go back is the first of the two.
///
/// Then each of `overrides` made on one of them changes it: a skipped block is left out, a delayed
/// one starts later, and one ended early ends then. A block that, so changed, no longer runs at or
/// after `now` is left out too.
fn blocks_of(id: &ScheduleId, spec: &ScheduleSpec, overrides: &[Override], now: &Zoned) -> Vec<Block> {
    if !spec.active {
        return vec![];
    }
    let zone = now.time_zone();
    let mut blocks = Vec::new();
    // From yesterday, since a block that started then may still run (none lasts more than a day),
    // to a week from today, so the next block of every day of the week is in.
    for offset in -1..=7 {
        let Ok(day) = now.date().checked_add(offset.days()) else { continue };
        for block in spec.blocks.iter().filter(|b| b.days.iter().any(|d| d.weekday() == day.weekday())) {
            let end_day = if block.end <= block.start { day.tomorrow() } else { Ok(day) };
            let start = block.start.on(day).to_zoned(zone.clone());
            let end = end_day.and_then(|end_day| block.end.on(end_day).to_zoned(zone.clone()));
            let (Ok(start), Ok(end)) = (start, end) else { continue };
            let Some((from, to)) = as_overridden(id, start.timestamp(), end.timestamp(), overrides) else { continue };
            if from < to && to > now.timestamp() {
                blocks.push(Block {
                    schedule: id.clone(),
                    start: Moment(from.to_zoned(zone.clone())),
                    end: Moment(to.to_zoned(zone.clone())),
                    scheduled_start: Moment(start),
                });
            }
        }
    }
    blocks.sort_by_key(|b| b.start.0.timestamp());
    blocks
}

/// When the block of schedule `id` scheduled from `start` to `end` starts and ends, with the
/// overrides made on it; `None` when one skips it. An override names its block by the schedule and
/// the start as scheduled.
fn as_overridden(
    id: &ScheduleId,
    start: Timestamp,
    end: Timestamp,
    overrides: &[Override],
) -> Option<(Timestamp, Timestamp)> {
    let (mut from, mut to) = (start, end);
    for change in overrides.iter().filter(|o| o.schedule == *id && o.block == start).map(|o| o.change) {
        match change {
            BlockChange::Skip => return None,
            BlockChange::Delay { start } => from = from.max(start),
            BlockChange::End { at } => to = to.min(at),
        }
    }
    Some((from, to))
}

/// Whether `block` runs at `now`: from its start, up to but not including its end.
pub fn runs_at(block: &Block, now: &Zoned) -> bool {
    block.start.0.timestamp() <= now.timestamp() && now.timestamp() < block.end.0.timestamp()
}

/// Whether `block` starts after `now`.
pub fn starts_after(block: &Block, now: &Zoned) -> bool {
    block.start.0.timestamp() > now.timestamp()
}

/// Whether `block` is of a schedule that covers access group `group`.
pub fn covers(state: &State, block: &Block, group: &GroupId) -> bool {
    state.schedules.get(&block.schedule).is_some_and(|spec| spec.groups.contains(group))
}

/// A schedule as clients see it: its spec, and its running and next block at `now`. `None` for an
/// id that names no schedule.
pub fn schedule(state: &State, id: &ScheduleId, now: Option<&Zoned>) -> Option<Schedule> {
    let spec = state.schedules.get(id)?;
    let mut status = ScheduleStatus { running: None, next: None };
    if let Some(now) = now {
        let blocks = blocks_of(id, spec, &state.overrides, now);
        status.running = blocks.iter().find(|b| runs_at(b, now)).cloned();
        status.next = blocks.into_iter().find(|b| starts_after(b, now));
    }
    Some(Schedule { id: id.clone(), spec: spec.clone(), status })
}

/// Every schedule, oldest first.
pub fn schedules(state: &State, now: Option<&Zoned>) -> Vec<Schedule> {
    let mut ids: Vec<&ScheduleId> = state.schedules.keys().collect();
    ids.sort_by(|a, b| a.order().cmp(&b.order()));
    ids.into_iter().filter_map(|id| schedule(state, id, now)).collect()
}

/// `state` with an override of `kind` made at `now` on the block of schedule `id` that starts at
/// `block` as scheduled, and the summary of what it did, as its revision says it.
pub fn with_override(
    state: &State,
    id: &ScheduleId,
    kind: OverrideKind,
    block: Timestamp,
    now: Option<&Zoned>,
) -> Result<Option<(State, String)>, Refusal> {
    let spec = state.schedules.get(id).ok_or_else(|| no_schedule(id))?;
    let item = format!("schedule \"{}\"", spec.name);
    if kind == OverrideKind::Skip
        && state.overrides.iter().any(|o| o.schedule == *id && o.block == block && o.change == BlockChange::Skip)
    {
        return Ok(None);
    }
    let found = now.and_then(|now| {
        let found =
            blocks_of(id, spec, &state.overrides, now).into_iter().find(|b| b.scheduled_start.0.timestamp() == block);
        found.map(|found| (found, now))
    });
    let Some((found, now)) = found else {
        let zone = now.map_or(jiff::tz::TimeZone::UTC, |now| now.time_zone().clone());
        let when = on_the_wall(&block.to_zoned(zone));
        return Err(Refusal::invalid(
            "no_such_block",
            format!("Schedule \"{}\" has no block on {when} to change.", spec.name),
        ));
    };
    let running = runs_at(&found, now);
    let the_block = format!("The block of {item} on {}", on_the_wall(&found.start.0));
    let (change, summary) = match kind {
        OverrideKind::Skip if running => {
            let message = format!("{the_block} has started, so it can't be skipped: end it instead.");
            return Err(Refusal::invalid("block_running", message));
        }
        OverrideKind::End if !running => {
            let message = format!("{the_block} hasn't started, so it can't be ended: skip it instead.");
            return Err(Refusal::invalid("block_not_running", message));
        }
        OverrideKind::Skip => (BlockChange::Skip, format!("Skipped {item} on {}", on_the_wall(&found.start.0))),
        OverrideKind::Delay => {
            // From its start, or from now when it runs: each delay gives 30 more minutes online.
            let from = found.start.0.timestamp().max(now.timestamp());
            let start = from.saturating_add(DELAY).unwrap_or(Timestamp::MAX);
            (
                BlockChange::Delay { start },
                format!("Delayed {item} to {}", on_the_wall(&start.to_zoned(now.time_zone().clone()))),
            )
        }
        OverrideKind::End => {
            (BlockChange::End { at: now.timestamp() }, format!("Ended {item} early, on {}", on_the_wall(now)))
        }
    };
    let mut state = state.clone();
    // A block keeps one override of each kind: a later delay replaces the one before it.
    let same = |o: &Override| o.schedule == *id && o.block == block && discriminant(&o.change) == discriminant(&change);
    state.overrides.retain(|o| !same(o));
    state.overrides.push(Override { schedule: id.clone(), block, change });
    state.overrides = lasting_overrides(&state, Some(now));
    Ok(Some((state, summary)))
}

/// The overrides of `state` that aren't over at `now`: those whose schedule still has their block
/// as scheduled, still to end. One whose block has ended is over; so is one whose schedule no longer
/// has that block, because the schedule was deleted or its block now starts at another time. A
/// deactivated schedule keeps its overrides, for when it is activated again. While nobody can tell
/// the time, every one is kept.
///
/// An override that is over changes nothing, but it would stay in the state, and in every revision
/// after it, for good. So each change to the schedules or their overrides keeps only these: the
/// state never holds more than the overrides still to come, and no timer is needed to drop them.
pub fn lasting_overrides(state: &State, now: Option<&Zoned>) -> Vec<Override> {
    let Some(now) = now else { return state.overrides.clone() };
    let has_block = |o: &Override| {
        let Some(spec) = state.schedules.get(&o.schedule) else { return false };
        let scheduled = ScheduleSpec { active: true, ..spec.clone() };
        blocks_of(&o.schedule, &scheduled, &[], now).iter().any(|b| b.scheduled_start.0.timestamp() == o.block)
    };
    state.overrides.iter().filter(|o| has_block(o)).cloned().collect()
}

/// How long a delay is: 30 minutes, by the clock, so across a DST change too.
const DELAY: SignedDuration = SignedDuration::from_mins(30);

/// A moment as a revision's summary says it, by the clocks at home: "Mon 7 Jan at 21:00".
fn on_the_wall(moment: &Zoned) -> String {
    moment.strftime("%a %-d %b at %H:%M").to_string()
}

fn no_schedule(id: &ScheduleId) -> Refusal {
    Refusal::not_found("no_such_schedule", format!("There is no schedule {id}."))
}

/// Schedules to work out blocks from, for the tests of this module and of those that use its blocks.
#[cfg(test)]
pub(super) mod fixtures {
    use jiff::Zoned;

    use crate::state::{BlockSpec, Day, GroupId, OverrideKind, ScheduleId, ScheduleSpec, State, TimeOfDay};

    /// Every day of the week.
    pub const EVERY_DAY: &[Day] =
        &[Day::Monday, Day::Tuesday, Day::Wednesday, Day::Thursday, Day::Friday, Day::Saturday, Day::Sunday];

    /// A wall-clock time in a zone, such as `zoned("2030-01-07 21:00", "UTC")`.
    pub fn zoned(civil: &str, zone: &str) -> Zoned {
        civil.parse::<jiff::civil::DateTime>().unwrap().to_zoned(jiff::tz::TimeZone::get(zone).unwrap()).unwrap()
    }

    pub fn utc(civil: &str) -> Zoned {
        zoned(civil, "UTC")
    }

    /// A block on `days`, from `start` to `end`, written as a client writes them.
    pub fn block(days: &[Day], start: &str, end: &str) -> BlockSpec {
        let time = |t: &str| TimeOfDay::try_from(t.to_string()).unwrap();
        BlockSpec { days: days.to_vec(), start: time(start), end: time(end) }
    }

    pub fn spec(name: &str, groups: &[GroupId], blocks: Vec<BlockSpec>) -> ScheduleSpec {
        ScheduleSpec { name: name.into(), groups: groups.to_vec(), blocks, active: true }
    }

    /// A state with these schedules, numbered from "1" in the order given.
    pub fn with(schedules: Vec<ScheduleSpec>) -> State {
        let mut state = State::default();
        for (n, spec) in schedules.into_iter().enumerate() {
            state.schedules.insert(ScheduleId((n + 1).to_string()), spec);
        }
        state
    }

    /// `state` with an override of `kind` made at `at` (a wall-clock time in UTC) on the block of
    /// schedule `schedule` that starts at `block` as scheduled (RFC 3339), as a client asks for it.
    pub fn overridden(state: &State, schedule: &str, kind: OverrideKind, block: &str, at: &str) -> State {
        let id = ScheduleId(schedule.into());
        let made = super::with_override(state, &id, kind, block.parse().unwrap(), Some(&utc(at)));
        made.unwrap().expect("the override changes something").0
    }
}

#[cfg(test)]
mod tests {
    use super::{fixtures::*, *};
    use crate::state::Day;

    fn id(id: &str) -> ScheduleId {
        ScheduleId(id.into())
    }

    /// A block as RFC 3339 text, as clients get it: (start, end).
    fn shown(block: &Option<Block>) -> Option<(String, String)> {
        let text = |m: &Moment| m.0.timestamp().display_with_offset(m.0.offset()).to_string();
        block.as_ref().map(|b| (text(&b.start), text(&b.end)))
    }

    fn texts(start: &str, end: &str) -> Option<(String, String)> {
        Some((start.into(), end.into()))
    }

    // 2030-01-07 is a Monday.

    #[test]
    fn a_block_runs_from_its_start_up_to_its_end_on_its_days_and_the_next_one_is_a_week_on() {
        let state = with(vec![spec("Homework", &[GroupId::home()], vec![block(&[Day::Monday], "16:00", "18:00")])]);
        let status = |at: &str| schedule(&state, &id("1"), Some(&utc(at))).unwrap().status;

        let before = status("2030-01-07 15:59");
        assert_eq!(shown(&before.running), None);
        assert_eq!(shown(&before.next), texts("2030-01-07T16:00:00+00:00", "2030-01-07T18:00:00+00:00"));

        let during = status("2030-01-07 16:00");
        assert_eq!(shown(&during.running), texts("2030-01-07T16:00:00+00:00", "2030-01-07T18:00:00+00:00"));
        assert_eq!(shown(&during.next), texts("2030-01-14T16:00:00+00:00", "2030-01-14T18:00:00+00:00"));

        let after = status("2030-01-07 18:00");
        assert_eq!(shown(&after.running), None, "it ends at its end");
        assert_eq!(shown(&after.next), texts("2030-01-14T16:00:00+00:00", "2030-01-14T18:00:00+00:00"));
    }

    #[test]
    fn a_block_whose_end_is_not_after_its_start_runs_into_the_next_day() {
        let state = with(vec![spec(
            "Bedtime",
            &[GroupId::home()],
            vec![block(&[Day::Monday], "21:00", "07:00"), block(&[Day::Saturday], "00:00", "00:00")],
        )]);
        let status = |at: &str| schedule(&state, &id("1"), Some(&utc(at))).unwrap().status;

        assert_eq!(
            shown(&status("2030-01-08 06:59").running),
            texts("2030-01-07T21:00:00+00:00", "2030-01-08T07:00:00+00:00"),
            "Monday night's block runs on Tuesday morning"
        );
        assert_eq!(shown(&status("2030-01-08 07:00").running), None);
        assert_eq!(
            shown(&status("2030-01-12 12:00").running),
            texts("2030-01-12T00:00:00+00:00", "2030-01-13T00:00:00+00:00"),
            "00:00 to 00:00 is the whole day"
        );
    }

    #[test]
    fn a_deactivated_schedule_has_no_running_or_next_block() {
        let mut bedtime = spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")]);
        bedtime.active = false;
        let state = with(vec![bedtime]);
        let now = utc("2030-01-07 23:00");

        let status = schedule(&state, &id("1"), Some(&now)).unwrap().status;

        assert_eq!((status.running, status.next), (None, None));
    }

    #[test]
    fn while_nobody_can_tell_the_time_nothing_runs_and_nothing_is_next() {
        let state = with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "00:00", "00:00")])]);

        let status = schedule(&state, &id("1"), None).unwrap().status;

        assert_eq!((status.running, status.next), (None, None));
    }

    #[test]
    fn a_block_keeps_its_hours_on_the_wall_across_the_night_the_clocks_go_forward() {
        // In New York the clocks go from 02:00 to 03:00 on Sunday 2030-03-10: that night is an hour
        // shorter, so the block from 21:00 to 07:00 lasts nine hours, not ten.
        let state = with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")])]);
        let now = zoned("2030-03-09 22:00", "America/New_York");

        let running = schedule(&state, &id("1"), Some(&now)).unwrap().status.running;

        assert_eq!(shown(&running), texts("2030-03-09T21:00:00-05:00", "2030-03-10T07:00:00-04:00"));
        let block = running.unwrap();
        assert_eq!(block.end.0.timestamp().to_string(), "2030-03-10T11:00:00Z");
        assert_eq!(block.end.0.timestamp().duration_since(block.start.0.timestamp()).as_hours(), 9);
    }

    #[test]
    fn a_block_keeps_its_hours_on_the_wall_across_the_night_the_clocks_go_back() {
        // In New York the clocks go from 02:00 back to 01:00 on Sunday 2030-11-03: eleven hours.
        let state = with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")])]);
        let now = zoned("2030-11-02 21:00", "America/New_York");

        let running = schedule(&state, &id("1"), Some(&now)).unwrap().status.running;

        assert_eq!(shown(&running), texts("2030-11-02T21:00:00-04:00", "2030-11-03T07:00:00-05:00"));
        let block = running.unwrap();
        assert_eq!(block.end.0.timestamp().duration_since(block.start.0.timestamp()).as_hours(), 11);
    }

    #[test]
    fn the_next_block_after_the_clocks_go_forward_starts_at_its_hour_on_the_wall() {
        let state = with(vec![spec("Night", &[GroupId::home()], vec![block(EVERY_DAY, "23:00", "06:00")])]);
        // Noon on the Sunday the clocks went forward: the next block starts at 23:00 on the wall, now
        // summer time, which by UTC is an hour earlier than Saturday's 23:00 was.
        let now = zoned("2030-03-10 12:00", "America/New_York");

        let next = schedule(&state, &id("1"), Some(&now)).unwrap().status.next;

        assert_eq!(shown(&next), texts("2030-03-10T23:00:00-04:00", "2030-03-11T06:00:00-04:00"));
        assert_eq!(next.unwrap().start.0.timestamp().to_string(), "2030-03-11T03:00:00Z");
    }

    #[test]
    fn a_start_in_the_hour_the_clocks_skip_is_taken_as_the_time_they_show_then() {
        let state = with(vec![spec("Early", &[GroupId::home()], vec![block(&[Day::Sunday], "02:30", "04:00")])]);
        let now = zoned("2030-03-09 12:00", "America/New_York");

        let next = schedule(&state, &id("1"), Some(&now)).unwrap().status.next;

        assert_eq!(shown(&next), texts("2030-03-10T03:30:00-04:00", "2030-03-10T04:00:00-04:00"));
    }

    // ---- overrides ----

    fn bedtime() -> State {
        with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")])])
    }

    #[test]
    fn a_skipped_block_does_not_run_and_the_block_after_it_runs_as_usual() {
        let state = overridden(&bedtime(), "1", OverrideKind::Skip, "2030-01-07T21:00:00Z", "2030-01-07 20:00");
        let status = |at: &str| schedule(&state, &id("1"), Some(&utc(at))).unwrap().status;

        let before = status("2030-01-07 20:00");
        assert_eq!(shown(&before.next), texts("2030-01-08T21:00:00+00:00", "2030-01-09T07:00:00+00:00"));
        let through = status("2030-01-07 22:00");
        assert_eq!(shown(&through.running), None, "nothing runs through it");
        assert_eq!(shown(&through.next), texts("2030-01-08T21:00:00+00:00", "2030-01-09T07:00:00+00:00"));
        let after = status("2030-01-08 22:00");
        assert_eq!(shown(&after.running), texts("2030-01-08T21:00:00+00:00", "2030-01-09T07:00:00+00:00"));
    }

    /// When a block starts as scheduled, as clients get it.
    fn scheduled(block: &Option<Block>) -> Option<String> {
        block
            .as_ref()
            .map(|b| b.scheduled_start.0.timestamp().display_with_offset(b.scheduled_start.0.offset()).to_string())
    }

    #[test]
    fn a_delayed_block_starts_30_minutes_later_and_each_delay_adds_30_more() {
        let once = overridden(&bedtime(), "1", OverrideKind::Delay, "2030-01-07T21:00:00Z", "2030-01-07 20:00");
        let status = |state: &State, at: &str| schedule(state, &id("1"), Some(&utc(at))).unwrap().status;

        let next = status(&once, "2030-01-07 20:00").next;
        assert_eq!(shown(&next), texts("2030-01-07T21:30:00+00:00", "2030-01-08T07:00:00+00:00"));
        assert_eq!(
            scheduled(&next).as_deref(),
            Some("2030-01-07T21:00:00+00:00"),
            "still named by its scheduled start"
        );
        assert_eq!(shown(&status(&once, "2030-01-07 21:15").running), None);
        assert_eq!(shown(&status(&once, "2030-01-07 21:30").running), shown(&next));

        let twice = overridden(&once, "1", OverrideKind::Delay, "2030-01-07T21:00:00Z", "2030-01-07 20:10");
        let next = status(&twice, "2030-01-07 20:10").next;
        assert_eq!(shown(&next), texts("2030-01-07T22:00:00+00:00", "2030-01-08T07:00:00+00:00"));
    }

    #[test]
    fn a_running_block_that_is_delayed_stops_now_and_starts_again_30_minutes_later() {
        let state = overridden(&bedtime(), "1", OverrideKind::Delay, "2030-01-07T21:00:00Z", "2030-01-07 22:10");
        let status = schedule(&state, &id("1"), Some(&utc("2030-01-07 22:10"))).unwrap().status;

        assert_eq!(shown(&status.running), None);
        assert_eq!(shown(&status.next), texts("2030-01-07T22:40:00+00:00", "2030-01-08T07:00:00+00:00"));
    }

    #[test]
    fn a_running_block_that_is_ended_stops_now_and_the_next_one_runs_as_usual() {
        let state = overridden(&bedtime(), "1", OverrideKind::End, "2030-01-07T21:00:00Z", "2030-01-07 22:10");
        let status = |at: &str| schedule(&state, &id("1"), Some(&utc(at))).unwrap().status;

        let ended = status("2030-01-07 22:10");
        assert_eq!(shown(&ended.running), None);
        assert_eq!(shown(&ended.next), texts("2030-01-08T21:00:00+00:00", "2030-01-09T07:00:00+00:00"));
        assert_eq!(shown(&status("2030-01-08 21:00").running), shown(&ended.next));
        assert_eq!(
            shown(&status("2030-01-07 21:30").running),
            texts("2030-01-07T21:00:00+00:00", "2030-01-07T22:10:00+00:00"),
            "it ran until it was ended, as a clock set back finds"
        );
    }

    #[test]
    fn only_a_block_that_has_not_started_can_be_skipped_only_a_running_one_ended_and_only_one_still_to_end_changed() {
        let state = bedtime();
        let refused = |kind: OverrideKind, block: &str, at: &str| {
            let made = with_override(&state, &id("1"), kind, block.parse().unwrap(), Some(&utc(at)));
            let refusal = made.expect_err("it was made");
            assert_eq!(refusal.kind, crate::refusal::RefusalKind::Invalid);
            (refusal.code(), refusal.message().to_string())
        };

        assert_eq!(
            refused(OverrideKind::Skip, "2030-01-07T21:00:00Z", "2030-01-07 22:00"),
            (
                "block_running",
                "The block of schedule \"Bedtime\" on Mon 7 Jan at 21:00 has started, so it can't be skipped: end it \
                 instead."
                    .into()
            )
        );
        assert_eq!(
            refused(OverrideKind::End, "2030-01-07T21:00:00Z", "2030-01-07 20:00"),
            (
                "block_not_running",
                "The block of schedule \"Bedtime\" on Mon 7 Jan at 21:00 hasn't started, so it can't be ended: skip \
                 it instead."
                    .into()
            )
        );
        let none = ("no_such_block", "Schedule \"Bedtime\" has no block on Mon 7 Jan at 21:00 to change.".to_string());
        assert_eq!(refused(OverrideKind::Delay, "2030-01-07T21:00:00Z", "2030-01-08 08:00"), none, "it has passed");
        assert_eq!(refused(OverrideKind::Delay, "2030-01-07T21:05:00Z", "2030-01-07 20:00").0, "no_such_block");
        let mut off = state.clone();
        off.schedules.get_mut(&id("1")).unwrap().active = false;
        let deactivated = with_override(
            &off,
            &id("1"),
            OverrideKind::Skip,
            "2030-01-07T21:00:00Z".parse().unwrap(),
            Some(&utc("2030-01-07 20:00")),
        );
        assert_eq!(deactivated.unwrap_err().code(), "no_such_block");
        let unknown =
            with_override(&state, &id("7"), OverrideKind::Skip, "2030-01-07T21:00:00Z".parse().unwrap(), None);
        assert_eq!(unknown.unwrap_err().code(), "no_such_schedule");

        let skipped = overridden(&state, "1", OverrideKind::Skip, "2030-01-07T21:00:00Z", "2030-01-07 20:00");
        let again = with_override(
            &skipped,
            &id("1"),
            OverrideKind::Skip,
            "2030-01-07T21:00:00Z".parse().unwrap(),
            Some(&utc("2030-01-07 20:01")),
        );
        assert_eq!(again, Ok(None), "skipped already: nothing changes");
    }

    #[test]
    fn a_delay_is_30_minutes_by_the_clock_so_across_the_hour_the_clocks_go_back_it_starts_at_the_same_hour_on_the_wall()
    {
        // In New York the clocks go from 02:00 back to 01:00 on Sunday 2030-11-03. The block starts
        // at 01:45 the first time the clocks show it (summer time); 30 minutes later they show 01:15.
        let state = with(vec![spec("Early", &[GroupId::home()], vec![block(&[Day::Sunday], "01:45", "03:00")])]);
        let saturday = zoned("2030-11-02 12:00", "America/New_York");

        let (delayed, summary) = with_override(
            &state,
            &id("1"),
            OverrideKind::Delay,
            "2030-11-03T05:45:00Z".parse().unwrap(),
            Some(&saturday),
        )
        .unwrap()
        .unwrap();

        let next = schedule(&delayed, &id("1"), Some(&saturday)).unwrap().status.next;
        assert_eq!(shown(&next), texts("2030-11-03T01:15:00-05:00", "2030-11-03T03:00:00-05:00"));
        assert_eq!(scheduled(&next).as_deref(), Some("2030-11-03T01:45:00-04:00"));
        assert_eq!(summary, "Delayed schedule \"Early\" to Sun 3 Nov at 01:15");
    }

    #[test]
    fn each_override_says_what_it_did_to_which_block_by_the_clocks_at_home() {
        let summary = |kind: OverrideKind, at: &str| {
            let made =
                with_override(&bedtime(), &id("1"), kind, "2030-01-07T21:00:00Z".parse().unwrap(), Some(&utc(at)));
            made.unwrap().unwrap().1
        };

        assert_eq!(
            summary(OverrideKind::Skip, "2030-01-07 20:00"),
            "Skipped schedule \"Bedtime\" on Mon 7 Jan at 21:00"
        );
        assert_eq!(
            summary(OverrideKind::Delay, "2030-01-07 20:00"),
            "Delayed schedule \"Bedtime\" to Mon 7 Jan at 21:30"
        );
        assert_eq!(
            summary(OverrideKind::Delay, "2030-01-07 23:50"),
            "Delayed schedule \"Bedtime\" to Tue 8 Jan at 00:20"
        );
        assert_eq!(
            summary(OverrideKind::End, "2030-01-07 22:10"),
            "Ended schedule \"Bedtime\" early, on Mon 7 Jan at 22:10"
        );
    }

    #[test]
    fn an_override_whose_block_has_passed_has_no_further_effect_and_the_next_change_drops_it() {
        let mondays = with(vec![spec("Mondays", &[GroupId::home()], vec![block(&[Day::Monday], "21:00", "23:00")])]);
        let skipped = overridden(&mondays, "1", OverrideKind::Skip, "2030-01-07T21:00:00Z", "2030-01-07 20:00");

        let a_week_on = schedule(&skipped, &id("1"), Some(&utc("2030-01-14 22:00"))).unwrap().status;
        assert_eq!(shown(&a_week_on.running), texts("2030-01-14T21:00:00+00:00", "2030-01-14T23:00:00+00:00"));
        assert_eq!(lasting_overrides(&skipped, Some(&utc("2030-01-07 22:59"))).len(), 1, "until its block ends");
        assert_eq!(lasting_overrides(&skipped, Some(&utc("2030-01-07 23:00"))), [], "over once its block has ended");
        let next = overridden(&skipped, "1", OverrideKind::Delay, "2030-01-14T21:00:00Z", "2030-01-14 20:00");
        assert_eq!(next.overrides.len(), 1, "the delay alone: the skip is over");
    }

    #[test]
    fn an_override_lasts_while_its_schedule_has_its_block_deactivated_or_not() {
        let skipped = overridden(&bedtime(), "1", OverrideKind::Skip, "2030-01-07T21:00:00Z", "2030-01-07 20:00");
        let lasting = |change: &dyn Fn(&mut State)| {
            let mut state = skipped.clone();
            change(&mut state);
            lasting_overrides(&state, Some(&utc("2030-01-07 20:00"))).len()
        };

        assert_eq!(lasting(&|_| {}), 1);
        assert_eq!(lasting(&|s| s.schedules.get_mut(&id("1")).unwrap().active = false), 1, "deactivated");
        assert_eq!(
            lasting(&|s| s.schedules.get_mut(&id("1")).unwrap().blocks[0].end = "06:00".to_string().try_into().unwrap()),
            1,
            "a new end"
        );
        assert_eq!(
            lasting(
                &|s| s.schedules.get_mut(&id("1")).unwrap().blocks[0].start = "22:00".to_string().try_into().unwrap()
            ),
            0,
            "a new start: no such block"
        );
        assert_eq!(
            lasting(&|s| {
                s.schedules.remove(&id("1"));
            }),
            0,
            "deleted"
        );
        assert_eq!(lasting_overrides(&skipped, None).len(), 1, "while nobody can tell the time, every one");
    }

    #[test]
    fn schedules_are_listed_oldest_first() {
        let mut state = State::default();
        for n in ["10", "2", "1"] {
            let named = spec(&format!("Schedule {n}"), &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")]);
            state.schedules.insert(ScheduleId(n.into()), named);
        }

        let ids: Vec<String> = schedules(&state, None).into_iter().map(|s| s.id.0).collect();

        assert_eq!(ids, ["1", "2", "10"]);
    }
}
