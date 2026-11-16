use std::collections::BTreeMap;

use jiff::{Timestamp, Zoned};
use wrenway_hal::{InternetOff, InternetOffGroup, Time};

use super::schedules::{blocks, covers, runs_at};
use crate::state::{GroupId, State};

/// The internet off area: every access group that a running block of one of its schedules covers,
/// each once, with when its internet comes back on. That is the end of its running blocks, and of
/// any block of its that starts before then, so that blocks that follow on without a gap (Homework
/// until 18:00, then Dinner) are one stretch: the HAL keeps that end by itself, and turns the
/// internet back on only once. Empty while nobody can tell the time.
pub fn internet_off(state: &State, now: Option<&Zoned>) -> InternetOff {
    let Some(now) = now else { return InternetOff::default() };
    let blocks = blocks(state, now);
    let mut off = BTreeMap::<&GroupId, Timestamp>::new();
    for block in blocks.iter().filter(|b| runs_at(b, now)) {
        let Some(spec) = state.schedules.get(&block.schedule) else { continue };
        for group in &spec.groups {
            let end = block.end.0.timestamp();
            off.entry(group).and_modify(|until| *until = (*until).max(end)).or_insert(end);
        }
    }
    // The blocks are in order of their start, so one pass follows a stretch to its end.
    for (group, until) in &mut off {
        for block in blocks.iter().filter(|b| covers(state, b, group)) {
            if block.start.0.timestamp() <= *until && block.end.0.timestamp() > *until {
                *until = block.end.0.timestamp();
            }
        }
    }
    let groups = off.into_iter().map(|(id, until)| InternetOffGroup { id: id.0.clone(), until: Some(Time(until)) });
    InternetOff { groups: groups.collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        derive::schedules::fixtures::{EVERY_DAY, block, overridden, spec, utc, with},
        state::{Day, OverrideKind},
    };

    fn until(civil: &str) -> Option<Time> {
        Some(Time(utc(civil).timestamp()))
    }

    // 2030-01-07 is a Monday.

    #[test]
    fn it_names_each_group_a_running_block_covers_once_until_the_last_of_its_blocks_ends() {
        let state = with(vec![
            spec("Homework", &[GroupId::home(), GroupId::visitors()], vec![block(&[Day::Monday], "16:00", "18:00")]),
            spec("Dinner", &[GroupId::home()], vec![block(&[Day::Monday], "17:30", "18:30")]),
            spec("Later", &[GroupId::untrusted()], vec![block(&[Day::Monday], "20:00", "21:00")]),
        ]);

        assert_eq!(
            internet_off(&state, Some(&utc("2030-01-07 17:45"))),
            InternetOff {
                groups: vec![
                    InternetOffGroup { id: "home".into(), until: until("2030-01-07 18:30") },
                    InternetOffGroup { id: "visitors".into(), until: until("2030-01-07 18:00") },
                ]
            }
        );
        assert_eq!(internet_off(&state, Some(&utc("2030-01-07 19:00"))), InternetOff::default());
    }

    #[test]
    fn blocks_that_follow_on_without_a_gap_are_one_stretch_for_the_hal() {
        let state = with(vec![
            spec("Homework", &[GroupId::home()], vec![block(&[Day::Monday], "16:00", "18:00")]),
            spec("Dinner", &[GroupId::home()], vec![block(&[Day::Monday], "18:00", "18:45")]),
            spec("Later", &[GroupId::home()], vec![block(&[Day::Monday], "19:00", "20:00")]),
        ]);

        let off = internet_off(&state, Some(&utc("2030-01-07 17:00")));

        assert_eq!(off.groups, [InternetOffGroup { id: "home".into(), until: until("2030-01-07 18:45") }]);
    }

    #[test]
    fn a_block_ended_early_turns_its_groups_internet_back_on_even_when_another_follows_on_later() {
        let state = with(vec![
            spec("Homework", &[GroupId::home()], vec![block(&[Day::Monday], "16:00", "18:00")]),
            spec("Dinner", &[GroupId::home()], vec![block(&[Day::Monday], "18:00", "18:45")]),
        ]);
        assert_eq!(internet_off(&state, Some(&utc("2030-01-07 17:00"))).groups[0].until, until("2030-01-07 18:45"));

        let ended = overridden(&state, "1", OverrideKind::End, "2030-01-07T16:00:00Z", "2030-01-07 17:00");

        assert_eq!(internet_off(&ended, Some(&utc("2030-01-07 17:00"))), InternetOff::default());
        let dinner = InternetOffGroup { id: "home".into(), until: until("2030-01-07 18:45") };
        assert_eq!(internet_off(&ended, Some(&utc("2030-01-07 18:00"))).groups, [dinner], "Dinner runs as usual");
    }

    #[test]
    fn a_skipped_block_turns_nothing_off() {
        let state = with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")])]);

        let skipped = overridden(&state, "1", OverrideKind::Skip, "2030-01-07T21:00:00Z", "2030-01-07 20:00");

        assert_eq!(internet_off(&skipped, Some(&utc("2030-01-07 23:00"))), InternetOff::default());
    }

    #[test]
    fn a_deactivated_schedule_and_a_time_nobody_can_tell_turn_nothing_off() {
        let mut bedtime = spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")]);
        let on = with(vec![bedtime.clone()]);
        bedtime.active = false;
        let off = with(vec![bedtime]);

        assert_eq!(internet_off(&off, Some(&utc("2030-01-07 23:00"))), InternetOff::default());
        assert_eq!(internet_off(&on, None), InternetOff::default());
    }
}
