use jiff::Zoned;

use super::schedules::{blocks, covers, runs_at, starts_after};
use crate::{
    resources::{Access, Group, GroupStatus},
    state::{GroupId, State},
};

/// An access group as clients see it: the spec someone set (a group an owner created always has one),
/// or the built-in group's default one,
/// and what the appliance works out about it at `now` (a reading of the HAL's clock; `None` while
/// nobody can tell the time). `None` for an id that names no group.
///
/// Its access is paused while it is paused, whatever its schedules say; otherwise limited while a
/// block of one of its schedules runs, and free when nothing stops it. Its next block is the first
/// to start of all its schedules' blocks.
pub fn group(state: &State, id: &GroupId, now: Option<&Zoned>) -> Option<Group> {
    if !state.group_ids().contains(id) {
        return None;
    }
    let spec = state.groups.get(id).cloned().or_else(|| id.default_spec())?;
    let mut status = GroupStatus {
        built_in: id.is_built_in(),
        fixed: id.is_fixed(),
        access: Access::Free,
        limited_by: None,
        next_block: None,
    };
    if let Some(now) = now {
        let mine: Vec<_> = blocks(state, now).into_iter().filter(|b| covers(state, b, id)).collect();
        // Of several blocks that run at once, the one that ends last: until then its internet is off.
        status.limited_by = mine.iter().filter(|b| runs_at(b, now)).max_by_key(|b| b.end.0.timestamp()).cloned();
        status.next_block = mine.into_iter().find(|b| starts_after(b, now));
    }
    // A pause stops everything, whatever its schedules say, so it outranks a running block.
    status.access = match (spec.paused, &status.limited_by) {
        (true, _) => Access::Paused,
        (false, Some(_)) => Access::Limited,
        (false, None) => Access::Free,
    };
    Some(Group { id: id.clone(), spec, status })
}

/// Every access group, in the order they are offered ([`State::group_ids`]).
pub fn groups(state: &State, now: Option<&Zoned>) -> Vec<Group> {
    state.group_ids().iter().filter_map(|id| group(state, id, now)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{BlockSpec, Day, GroupSpec, ScheduleId, ScheduleSpec, TimeOfDay};

    fn named(id: &str, name: &str, fixed: bool) -> Group {
        Group {
            id: GroupId(id.into()),
            spec: GroupSpec {
                name: name.into(),
                paused: false,
                management: id == "home",
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false,
            },
            status: GroupStatus { built_in: true, fixed, access: Access::Free, limited_by: None, next_block: None },
        }
    }

    #[test]
    fn a_fresh_appliance_has_the_four_built_in_groups_and_only_visitors_and_untrusted_are_fixed() {
        assert_eq!(
            groups(&State::default(), None),
            vec![
                named("home", "Home", false),
                named("visitors", "Visitors", true),
                named("untrusted", "Untrusted", true),
                named("black_hole", "Black hole", false),
            ]
        );
    }

    #[test]
    fn a_group_someone_renamed_has_its_new_name_and_keeps_its_place() {
        let mut state = State::default();
        state.groups.insert(
            GroupId::home(),
            GroupSpec {
                name: "Family".into(),
                paused: false,
                management: true,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false,
            },
        );

        assert_eq!(group(&state, &GroupId::home(), None), Some(named("home", "Family", false)));
        assert_eq!(groups(&state, None)[0], named("home", "Family", false));
    }

    #[test]
    fn a_paused_group_says_so_in_its_status_and_is_free_again_once_resumed() {
        let mut state = State::default();
        state.groups.insert(
            GroupId::untrusted(),
            GroupSpec {
                name: "Untrusted".into(),
                paused: true,
                management: false,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false,
            },
        );

        assert_eq!(group(&state, &GroupId::untrusted(), None).unwrap().status.access, Access::Paused);
        assert_eq!(group(&state, &GroupId::home(), None).unwrap().status.access, Access::Free, "only that group");

        state.groups.insert(
            GroupId::untrusted(),
            GroupSpec {
                name: "Untrusted".into(),
                paused: false,
                management: false,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false,
            },
        );
        assert_eq!(group(&state, &GroupId::untrusted(), None).unwrap().status.access, Access::Free);
    }

    #[test]
    fn an_id_that_names_no_group_is_no_group() {
        assert_eq!(group(&State::default(), &GroupId("garage".into()), None), None);
    }

    // ---- schedules ----

    fn utc(civil: &str) -> Zoned {
        civil.parse::<jiff::civil::DateTime>().unwrap().to_zoned(jiff::tz::TimeZone::UTC).unwrap()
    }

    fn schedule(state: &mut State, id: &str, groups: &[GroupId], start: &str, end: &str) {
        let time = |t: &str| TimeOfDay::try_from(t.to_string()).unwrap();
        let block = BlockSpec { days: vec![Day::Monday], start: time(start), end: time(end) };
        let spec =
            ScheduleSpec { name: format!("Schedule {id}"), groups: groups.to_vec(), blocks: vec![block], active: true };
        state.schedules.insert(ScheduleId(id.into()), spec);
    }

    /// (schedule, start, end) of a block, by UTC.
    fn block(block: Option<crate::resources::Block>) -> Option<(String, String, String)> {
        block.map(|b| (b.schedule.0, b.start.0.timestamp().to_string(), b.end.0.timestamp().to_string()))
    }

    fn at(schedule: &str, start: &str, end: &str) -> Option<(String, String, String)> {
        Some((schedule.into(), start.into(), end.into()))
    }

    // 2030-01-07 is a Monday.

    #[test]
    fn a_group_is_limited_while_a_block_of_its_schedules_runs_by_the_one_that_ends_last_and_free_otherwise() {
        let mut state = State::default();
        schedule(&mut state, "1", &[GroupId::home(), GroupId::visitors()], "16:00", "18:00");
        schedule(&mut state, "2", &[GroupId::home()], "17:00", "18:30");
        let now = utc("2030-01-07 17:15");

        let home = group(&state, &GroupId::home(), Some(&now)).unwrap().status;
        let visitors = group(&state, &GroupId::visitors(), Some(&now)).unwrap().status;
        let untrusted = group(&state, &GroupId::untrusted(), Some(&now)).unwrap().status;

        assert_eq!(home.access, Access::Limited);
        assert_eq!(block(home.limited_by), at("2", "2030-01-07T17:00:00Z", "2030-01-07T18:30:00Z"));
        assert_eq!(visitors.access, Access::Limited);
        assert_eq!(block(visitors.limited_by), at("1", "2030-01-07T16:00:00Z", "2030-01-07T18:00:00Z"));
        assert_eq!((untrusted.access, untrusted.limited_by, untrusted.next_block), (Access::Free, None, None));
    }

    #[test]
    fn a_group_gives_the_next_block_of_any_of_its_schedules_free_or_limited() {
        let mut state = State::default();
        schedule(&mut state, "1", &[GroupId::home()], "16:00", "18:00");
        schedule(&mut state, "2", &[GroupId::home()], "20:00", "21:00");

        let morning = group(&state, &GroupId::home(), Some(&utc("2030-01-07 09:00"))).unwrap().status;
        let during = group(&state, &GroupId::home(), Some(&utc("2030-01-07 17:00"))).unwrap().status;

        assert_eq!((morning.access, morning.limited_by), (Access::Free, None));
        assert_eq!(block(morning.next_block), at("1", "2030-01-07T16:00:00Z", "2030-01-07T18:00:00Z"));
        assert_eq!(block(during.next_block), at("2", "2030-01-07T20:00:00Z", "2030-01-07T21:00:00Z"));
    }

    #[test]
    fn a_paused_group_is_paused_whatever_its_schedules_say_and_still_names_the_block_that_runs() {
        let mut state = State::default();
        schedule(&mut state, "1", &[GroupId::home()], "16:00", "18:00");
        state.groups.insert(
            GroupId::home(),
            GroupSpec {
                name: "Home".into(),
                paused: true,
                management: true,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false,
            },
        );

        let home = group(&state, &GroupId::home(), Some(&utc("2030-01-07 17:00"))).unwrap().status;

        assert_eq!(home.access, Access::Paused);
        assert_eq!(block(home.limited_by), at("1", "2030-01-07T16:00:00Z", "2030-01-07T18:00:00Z"));
    }

    #[test]
    fn a_group_follows_its_schedules_overrides_free_once_its_block_is_ended_and_next_after_a_skip() {
        use crate::{derive::schedules::fixtures::overridden, state::OverrideKind};
        let mut state = State::default();
        schedule(&mut state, "1", &[GroupId::home()], "16:00", "18:00");
        let status = |state: &State, civil: &str| group(state, &GroupId::home(), Some(&utc(civil))).unwrap().status;

        let ended = overridden(&state, "1", OverrideKind::End, "2030-01-07T16:00:00Z", "2030-01-07 17:00");
        let home = status(&ended, "2030-01-07 17:00");
        assert_eq!((home.access, home.limited_by), (Access::Free, None));
        assert_eq!(block(home.next_block), at("1", "2030-01-14T16:00:00Z", "2030-01-14T18:00:00Z"));

        let skipped = overridden(&state, "1", OverrideKind::Skip, "2030-01-07T16:00:00Z", "2030-01-07 09:00");
        let home = status(&skipped, "2030-01-07 09:00");
        assert_eq!(block(home.next_block), at("1", "2030-01-14T16:00:00Z", "2030-01-14T18:00:00Z"));
    }
}
