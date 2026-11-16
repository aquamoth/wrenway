use jiff::Zoned;
use wrenway_hal::{Alarm, Time};

use super::schedules::blocks;
use crate::{resources::Moment, state::State};

/// The clock's alarm: when the HAL must wake the core next, with a fresh reading of its clock. That
/// is the first moment after `now` at which any block starts or ends, since that is when the
/// internet off area and the statuses change. No alarm while no schedule is active, or while nobody
/// can tell the time.
///
/// The core never sleeps on a timer of its own: a deadline of any other kind (such as the end of a
/// confirm window) joins this one, as the earliest of them all, and is checked when the reading
/// arrives.
pub fn alarm(state: &State, now: Option<&Zoned>) -> Alarm {
    let Some(now) = now else { return Alarm::default() };
    let after = |moment: &Moment| (moment.0.timestamp() > now.timestamp()).then(|| moment.0.timestamp());
    let next = blocks(state, now).iter().flat_map(|b| [after(&b.start), after(&b.end)]).flatten().min();
    Alarm { wake_at: next.map(Time) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        derive::schedules::fixtures::{EVERY_DAY, block, overridden, spec, utc, with},
        state::{Day, GroupId, OverrideKind},
    };

    // 2030-01-07 is a Monday.

    #[test]
    fn it_is_the_next_moment_any_block_starts_or_ends() {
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
    }

    #[test]
    fn there_is_none_without_an_active_schedule_or_a_time() {
        let mut bedtime = spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")]);
        let on = with(vec![bedtime.clone()]);
        bedtime.active = false;
        let off = with(vec![bedtime]);
        let monday = utc("2030-01-07 12:00");

        assert_eq!(alarm(&State::default(), Some(&monday)), Alarm { wake_at: None });
        assert_eq!(alarm(&off, Some(&monday)), Alarm { wake_at: None });
        assert_eq!(alarm(&on, None), Alarm { wake_at: None });
    }

    #[test]
    fn it_follows_the_overrides_a_delayed_block_wakes_it_when_it_starts_and_a_skipped_one_not_at_all() {
        let state = with(vec![spec("Bedtime", &[GroupId::home()], vec![block(EVERY_DAY, "21:00", "07:00")])]);
        let wake = |state: &State| alarm(state, Some(&utc("2030-01-07 20:00"))).wake_at.map(|t| t.0.to_string());

        let delayed = overridden(&state, "1", OverrideKind::Delay, "2030-01-07T21:00:00Z", "2030-01-07 20:00");
        assert_eq!(wake(&delayed).as_deref(), Some("2030-01-07T21:30:00Z"));
        let skipped = overridden(&state, "1", OverrideKind::Skip, "2030-01-07T21:00:00Z", "2030-01-07 20:00");
        assert_eq!(wake(&skipped).as_deref(), Some("2030-01-08T21:00:00Z"), "the block after it");
    }
}
