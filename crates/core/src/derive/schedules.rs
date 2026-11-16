//! Schedules, worked out from the state and the time: each schedule's blocks as they fall on the
//! calendar, the internet off area they make, and when the core must wake next. This is the core's
//! base implementation of schedules: it works the blocks out and hands the HAL only which groups'
//! internet is off now.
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

use std::collections::BTreeMap;

use jiff::{ToSpan, Zoned};
use wrenway_hal::{Alarm, InternetOff, InternetOffGroup, Time};

use crate::{
    resources::{Block, Moment, Schedule, ScheduleStatus},
    state::{GroupId, ScheduleId, ScheduleSpec, State},
};

/// Every block of every active schedule that runs at `now` or starts within the coming week,
/// earliest start first. Every schedule with a block recurs within a week, so the next block of
/// each is among them.
pub fn blocks(state: &State, now: &Zoned) -> Vec<Block> {
    let mut blocks: Vec<Block> = state.schedules.iter().flat_map(|(id, spec)| blocks_of(id, spec, now)).collect();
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
fn blocks_of(id: &ScheduleId, spec: &ScheduleSpec, now: &Zoned) -> Vec<Block> {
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
            if start.timestamp() < end.timestamp() && end.timestamp() > now.timestamp() {
                blocks.push(Block { schedule: id.clone(), start: Moment(start), end: Moment(end) });
            }
        }
    }
    blocks.sort_by_key(|b| b.start.0.timestamp());
    blocks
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
        let blocks = blocks_of(id, spec, now);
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

/// The internet off area: every access group that a running block covers, each once, with the end
/// of the last of its running blocks, which the HAL keeps by itself. Empty while nobody can tell
/// the time.
pub fn internet_off(state: &State, now: Option<&Zoned>) -> InternetOff {
    let Some(now) = now else { return InternetOff::default() };
    let mut off = BTreeMap::<&GroupId, jiff::Timestamp>::new();
    for block in blocks(state, now).iter().filter(|b| runs_at(b, now)) {
        let Some(spec) = state.schedules.get(&block.schedule) else { continue };
        for group in &spec.groups {
            let end = block.end.0.timestamp();
            off.entry(group).and_modify(|until| *until = (*until).max(end)).or_insert(end);
        }
    }
    let groups = off.into_iter().map(|(id, until)| InternetOffGroup { id: id.0.clone(), until: Some(Time(until)) });
    InternetOff { groups: groups.collect() }
}

/// When the core must wake next: the first moment after `now` at which any block starts or ends,
/// since that is when the internet off area and the statuses change. No alarm while no schedule is
/// active, or while nobody can tell the time.
pub fn alarm(state: &State, now: Option<&Zoned>) -> Alarm {
    let Some(now) = now else { return Alarm::default() };
    let after = |moment: &Moment| (moment.0.timestamp() > now.timestamp()).then(|| moment.0.timestamp());
    let next = blocks(state, now).iter().flat_map(|b| [after(&b.start), after(&b.end)]).flatten().min();
    Alarm { wake_at: next.map(Time) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{BlockSpec, Day, TimeOfDay};

    /// A wall-clock time in a zone, such as `zoned("2030-01-07 21:00", "UTC")`.
    pub(crate) fn zoned(civil: &str, zone: &str) -> Zoned {
        civil.parse::<jiff::civil::DateTime>().unwrap().to_zoned(jiff::tz::TimeZone::get(zone).unwrap()).unwrap()
    }

    fn utc(civil: &str) -> Zoned {
        zoned(civil, "UTC")
    }

    fn block(days: &[Day], start: &str, end: &str) -> BlockSpec {
        let time = |t: &str| TimeOfDay::try_from(t.to_string()).unwrap();
        BlockSpec { days: days.to_vec(), start: time(start), end: time(end) }
    }

    fn spec(name: &str, groups: &[GroupId], blocks: Vec<BlockSpec>) -> ScheduleSpec {
        ScheduleSpec { name: name.into(), groups: groups.to_vec(), blocks, active: true }
    }

    fn with(schedules: Vec<ScheduleSpec>) -> State {
        let mut state = State::default();
        for (n, spec) in schedules.into_iter().enumerate() {
            state.schedules.insert(ScheduleId((n + 1).to_string()), spec);
        }
        state
    }

    fn one(id: &str) -> ScheduleId {
        ScheduleId(id.into())
    }

    /// A block of schedule "1" as RFC 3339 text: (start, end).
    fn shown(block: &Option<Block>) -> Option<(String, String)> {
        let text = |m: &Moment| m.0.timestamp().display_with_offset(m.0.offset()).to_string();
        block.as_ref().map(|b| (text(&b.start), text(&b.end)))
    }

    fn texts(start: &str, end: &str) -> Option<(String, String)> {
        Some((start.into(), end.into()))
    }

    const EVERY_DAY: &[Day] =
        &[Day::Monday, Day::Tuesday, Day::Wednesday, Day::Thursday, Day::Friday, Day::Saturday, Day::Sunday];

    // 2030-01-07 is a Monday.

    #[test]
    fn a_block_runs_from_its_start_up_to_its_end_on_its_days_and_the_next_one_is_a_week_on() {
        let state = with(vec![spec("Homework", &[GroupId::home()], vec![block(&[Day::Monday], "16:00", "18:00")])]);
        let status = |at: &str| schedule(&state, &one("1"), Some(&utc(at))).unwrap().status;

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
        let status = |at: &str| schedule(&state, &one("1"), Some(&utc(at))).unwrap().status;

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

        let status = schedule(&state, &one("1"), Some(&now)).unwrap().status;

        assert_eq!((status.running, status.next), (None, None));
        assert_eq!(internet_off(&state, Some(&now)), InternetOff::default());
        assert_eq!(alarm(&state, Some(&now)), Alarm { wake_at: None });
    }

    #[test]
    fn while_nobody_can_tell_the_time_nothing_runs_and_nothing_is_next() {
        let state = with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "00:00", "00:00")])]);

        let status = schedule(&state, &one("1"), None).unwrap().status;

        assert_eq!((status.running, status.next), (None, None));
        assert_eq!(internet_off(&state, None), InternetOff::default());
        assert_eq!(alarm(&state, None), Alarm { wake_at: None });
    }

    #[test]
    fn a_block_keeps_its_hours_on_the_wall_across_the_night_the_clocks_go_forward() {
        // In New York the clocks go from 02:00 to 03:00 on Sunday 2030-03-10: that night is an hour
        // shorter, so the block from 21:00 to 07:00 lasts nine hours, not ten.
        let state = with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")])]);
        let now = zoned("2030-03-09 22:00", "America/New_York");

        let running = schedule(&state, &one("1"), Some(&now)).unwrap().status.running;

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

        let running = schedule(&state, &one("1"), Some(&now)).unwrap().status.running;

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

        let next = schedule(&state, &one("1"), Some(&now)).unwrap().status.next;

        assert_eq!(shown(&next), texts("2030-03-10T23:00:00-04:00", "2030-03-11T06:00:00-04:00"));
        assert_eq!(next.unwrap().start.0.timestamp().to_string(), "2030-03-11T03:00:00Z");
    }

    #[test]
    fn a_start_in_the_hour_the_clocks_skip_is_taken_as_the_time_they_show_then() {
        let state = with(vec![spec("Early", &[GroupId::home()], vec![block(&[Day::Sunday], "02:30", "04:00")])]);
        let now = zoned("2030-03-09 12:00", "America/New_York");

        let next = schedule(&state, &one("1"), Some(&now)).unwrap().status.next;

        assert_eq!(shown(&next), texts("2030-03-10T03:30:00-04:00", "2030-03-10T04:00:00-04:00"));
    }

    #[test]
    fn internet_off_names_each_group_a_running_block_covers_once_until_the_last_of_its_blocks_ends() {
        let state = with(vec![
            spec("Homework", &[GroupId::home(), GroupId::visitors()], vec![block(&[Day::Monday], "16:00", "18:00")]),
            spec("Dinner", &[GroupId::home()], vec![block(&[Day::Monday], "17:30", "18:30")]),
            spec("Later", &[GroupId::untrusted()], vec![block(&[Day::Monday], "20:00", "21:00")]),
        ]);
        let at = |civil: &str| Some(Time(utc(civil).timestamp()));

        assert_eq!(
            internet_off(&state, Some(&utc("2030-01-07 17:45"))),
            InternetOff {
                groups: vec![
                    InternetOffGroup { id: "home".into(), until: at("2030-01-07 18:30") },
                    InternetOffGroup { id: "visitors".into(), until: at("2030-01-07 18:00") },
                ]
            }
        );
        assert_eq!(internet_off(&state, Some(&utc("2030-01-07 19:00"))), InternetOff::default());
    }

    #[test]
    fn the_alarm_is_the_next_moment_any_block_starts_or_ends() {
        let state = with(vec![
            spec("Homework", &[GroupId::home()], vec![block(&[Day::Monday], "16:00", "18:00")]),
            spec("Dinner", &[GroupId::visitors()], vec![block(&[Day::Monday], "17:30", "18:30")]),
        ]);
        let wake = |civil: &str| alarm(&state, Some(&utc(civil))).wake_at.map(|t| t.0.to_string());

        assert_eq!(wake("2030-01-07 12:00").as_deref(), Some("2030-01-07T16:00:00Z"));
        assert_eq!(wake("2030-01-07 16:00").as_deref(), Some("2030-01-07T17:30:00Z"), "not the start it is at");
        assert_eq!(wake("2030-01-07 17:30").as_deref(), Some("2030-01-07T18:00:00Z"));
        assert_eq!(wake("2030-01-07 18:00").as_deref(), Some("2030-01-07T18:30:00Z"));
        assert_eq!(wake("2030-01-07 18:30").as_deref(), Some("2030-01-14T16:00:00Z"));
        assert_eq!(alarm(&State::default(), Some(&utc("2030-01-07 12:00"))), Alarm { wake_at: None });
    }

    #[test]
    fn schedules_are_listed_oldest_first() {
        let mut state = State::default();
        for id in ["10", "2", "1"] {
            let named = spec(&format!("Schedule {id}"), &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")]);
            state.schedules.insert(one(id), named);
        }

        let ids: Vec<String> = schedules(&state, None).into_iter().map(|s| s.id.0).collect();

        assert_eq!(ids, ["1", "2", "10"]);
    }
}
