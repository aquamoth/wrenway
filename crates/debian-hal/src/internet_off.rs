//! Internet off as the HAL keeps it (pure): the groups whose internet is off, each until its time.
//!
//! The core hands the groups whose internet is off now, each with `until`, when the HAL turns it
//! back on by itself, by its own clock, even if the core hands nothing new by then. The HAL keeps
//! them here, and its own timer wakes it at the first `until` to come ([`Off::next_end`]); the
//! firewall carries the groups still off as one nftables set of their marks
//! ([`crate::render::internet_off`]). No nft timeout is used, so the set always lists exactly the
//! groups that are off, and the readback compares it like any other.
//!
//! An `until` is a moment by the clock (UTC), so the timer is the clock's kind of timer
//! ([`crate::clock::Timer`]), armed at that moment, and told of every jump. On a jump:
//!
//! - **forward**, past an `until`: that group's internet is back on at once, as it would have been
//!   by then.
//! - **back**, while a group is off: it stays off until the clock reaches its `until` again.
//! - **back**, past an `until` that has already come: the group stays on. The HAL forgets each
//!   group whose `until` has come, so a jump never turns the internet off again. The core hears of
//!   every jump (a clock reading) and hands the area again when a block runs then.

use std::collections::BTreeMap;

use jiff::Timestamp;
use wrenway_hal::InternetOff;

/// The groups whose internet is off, each until its time, or until the core says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Off {
    until: BTreeMap<String, Option<Timestamp>>,
}

impl Off {
    /// The area as the core handed it, at `now`: a group whose `until` has come is on already.
    /// Refuses a group named twice.
    pub fn handed(area: &InternetOff, now: Timestamp) -> Result<Self, String> {
        let mut off = Off::default();
        for group in &area.groups {
            if off.until.insert(group.id.clone(), group.until.map(|t| t.0)).is_some() {
                return Err(format!("the group {:?} is named twice", group.id));
            }
        }
        off.end(now);
        Ok(off)
    }

    /// Forgets each group whose `until` has come by `now`, and gives them, so their internet is
    /// back on.
    pub fn end(&mut self, now: Timestamp) -> Vec<String> {
        let ended: Vec<String> =
            self.until.iter().filter(|(_, until)| until.is_some_and(|t| t <= now)).map(|(id, _)| id.clone()).collect();
        for id in &ended {
            self.until.remove(id);
        }
        ended
    }

    /// The groups whose internet is off.
    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.until.keys().map(String::as_str)
    }

    /// When the next group's internet comes back on by itself, if one's does.
    pub fn next_end(&self) -> Option<Timestamp> {
        self.until.values().flatten().min().copied()
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{InternetOffGroup, Time};

    use super::*;

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    fn area(groups: &[(&str, Option<&str>)]) -> InternetOff {
        InternetOff {
            groups: groups
                .iter()
                .map(|(id, until)| InternetOffGroup { id: id.to_string(), until: until.map(|t| Time(at(t))) })
                .collect(),
        }
    }

    fn groups(off: &Off) -> Vec<&str> {
        off.groups().collect()
    }

    #[test]
    fn each_group_is_off_until_its_time_and_the_first_to_come_is_next() {
        let off = Off::handed(
            &area(&[("kids", Some("2030-01-01T07:00:00Z")), ("tv", Some("2030-01-01T06:00:00Z")), ("iot", None)]),
            at("2030-01-01T00:00:00Z"),
        )
        .unwrap();

        assert_eq!(groups(&off), ["iot", "kids", "tv"]);
        assert_eq!(off.next_end(), Some(at("2030-01-01T06:00:00Z")));
    }

    #[test]
    fn a_group_whose_time_has_come_is_on_at_once() {
        let off = Off::handed(&area(&[("kids", Some("2029-12-31T23:00:00Z"))]), at("2030-01-01T00:00:00Z")).unwrap();

        assert_eq!(groups(&off), Vec::<&str>::new());
        assert_eq!(off.next_end(), None);
    }

    #[test]
    fn a_group_with_no_time_stays_off_until_the_core_says() {
        let mut off = Off::handed(&area(&[("kids", None)]), at("2030-01-01T00:00:00Z")).unwrap();

        assert_eq!(off.end(at("2099-01-01T00:00:00Z")), Vec::<String>::new());
        assert_eq!(groups(&off), ["kids"]);
        assert_eq!(off.next_end(), None);
    }

    #[test]
    fn when_the_clock_reaches_a_time_that_group_is_on_and_the_next_comes_after() {
        let mut off = Off::handed(
            &area(&[("kids", Some("2030-01-01T07:00:00Z")), ("tv", Some("2030-01-01T06:00:00Z"))]),
            at("2030-01-01T00:00:00Z"),
        )
        .unwrap();

        let ended = off.end(at("2030-01-01T06:00:00Z"));

        assert_eq!(ended, ["tv"]);
        assert_eq!(groups(&off), ["kids"]);
        assert_eq!(off.next_end(), Some(at("2030-01-01T07:00:00Z")));
    }

    #[test]
    fn a_jump_forward_past_both_times_turns_both_on() {
        let mut off = Off::handed(
            &area(&[("kids", Some("2030-01-01T07:00:00Z")), ("tv", Some("2030-01-01T06:00:00Z"))]),
            at("2030-01-01T00:00:00Z"),
        )
        .unwrap();

        assert_eq!(off.end(at("2030-01-02T00:00:00Z")), ["kids", "tv"]);
        assert_eq!(off.next_end(), None);
    }

    #[test]
    fn a_jump_back_keeps_a_group_off_until_its_time_and_never_turns_one_off_again() {
        let mut off = Off::handed(
            &area(&[("kids", Some("2030-01-01T07:00:00Z")), ("tv", Some("2030-01-01T06:00:00Z"))]),
            at("2030-01-01T00:00:00Z"),
        )
        .unwrap();
        off.end(at("2030-01-01T06:30:00Z"));

        let ended = off.end(at("2029-06-01T00:00:00Z"));

        assert_eq!(ended, Vec::<String>::new());
        assert_eq!(groups(&off), ["kids"], "tv stays on");
        assert_eq!(off.next_end(), Some(at("2030-01-01T07:00:00Z")));
    }

    #[test]
    fn a_group_named_twice_is_refused() {
        let twice = area(&[("kids", None), ("kids", Some("2030-01-01T07:00:00Z"))]);

        assert_eq!(Off::handed(&twice, at("2030-01-01T00:00:00Z")), Err("the group \"kids\" is named twice".into()));
    }
}
