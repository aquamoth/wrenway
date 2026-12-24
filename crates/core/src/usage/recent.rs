//! The latest readings of the counters, in memory: as they were read for 10 minutes, and 10 seconds
//! together for 2 hours.

use std::collections::{BTreeMap, VecDeque};

use super::slots::{FIVE_MINUTES, Speed, floor, spread};
use crate::resources::Amount;

/// How long readings are kept as they were read, in milliseconds.
const AS_READ: i64 = 10 * 60 * 1000;
/// How long they are kept at all.
const KEPT: i64 = 2 * 3600 * 1000;
/// How long the readings put together are, about 10 seconds: what the highest speed is told by too, so
/// that a page watching, which has them read every second, raises none.
pub(super) const STRETCH: i64 = 9_000;

/// What was carried between two readings. Its times are the time since the box booted, in milliseconds,
/// which no jump of the clock moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Sample {
    pub(super) from: i64,
    pub(super) until: i64,
    /// The slot of 5 minutes it lies in, by when that starts, in seconds since 1970; 0 for one that is in
    /// no slot.
    pub(super) slot: i64,
    /// How much of each thing counted, by its number; one left out carried nothing, or wasn't told.
    pub(super) amounts: BTreeMap<u32, Amount>,
}

impl Sample {
    pub(super) fn length(&self) -> i64 {
        self.until - self.from
    }

    pub(super) fn speed(&self, amount: Amount) -> Speed {
        amount.speed(self.length())
    }

    /// Its parts in each slot of 5 minutes its time crosses, since the box booted at `booted`
    /// (milliseconds since 1970): each has just what the slot gets.
    pub(super) fn by_slot(self, booted: i64) -> Vec<Sample> {
        let (from, until) = (booted + self.from, booted + self.until);
        let starts = (floor(from, FIVE_MINUTES * 1000)..until).step_by(FIVE_MINUTES as usize * 1000);
        let mut parts: Vec<Sample> = starts
            .map(|start| Sample {
                from: start.max(from) - booted,
                until: (start + FIVE_MINUTES * 1000).min(until) - booted,
                slot: start / 1000,
                amounts: BTreeMap::new(),
            })
            .collect();
        for (counted, amount) in self.amounts {
            for (slot, amount) in spread(amount, from, until, FIVE_MINUTES) {
                if let Some(part) = parts.iter_mut().find(|part| part.slot == slot) {
                    part.amounts.insert(counted, amount);
                }
            }
        }
        parts
    }

    /// With `next`, which goes on from it.
    pub(super) fn join(&mut self, next: Sample) {
        self.until = next.until;
        for (counted, amount) in next.amounts {
            *self.amounts.entry(counted).or_default() += amount;
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Recent {
    /// The older ones, 10 seconds together.
    merged: VecDeque<Sample>,
    /// The latest, as they were read.
    as_read: VecDeque<Sample>,
}

impl Recent {
    /// Keeps `sample`, the latest, and lets go of what is too old.
    pub(super) fn push(&mut self, sample: Sample) {
        let now = sample.until;
        self.as_read.push_back(sample);
        while self.as_read.front().is_some_and(|s| s.until < now - AS_READ) {
            let Some(old) = self.as_read.pop_front() else { break };
            match self.merged.back_mut() {
                Some(last) if last.until == old.from && last.slot == old.slot && last.length() < STRETCH => {
                    last.join(old)
                }
                _ => self.merged.push_back(old),
            }
        }
        while self.merged.front().is_some_and(|s| s.until < now - KEPT) {
            self.merged.pop_front();
        }
    }

    /// Every one kept, oldest first.
    pub(super) fn samples(&self) -> impl Iterator<Item = &Sample> {
        self.merged.iter().chain(&self.as_read)
    }

    pub(super) fn clear(&mut self) {
        self.merged.clear();
        self.as_read.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(from: i64, until: i64, received_bytes: u64) -> Sample {
        Sample { from, until, slot: 0, amounts: BTreeMap::from([(1, Amount { received_bytes, sent_bytes: 0 })]) }
    }

    #[test]
    fn readings_are_kept_as_read_for_ten_minutes_then_ten_seconds_together_and_two_hours_in_all() {
        let mut recent = Recent::default();
        let second = 1000;
        for n in 0..3 * 3600 {
            recent.push(sample(n * second, (n + 1) * second, 100));
        }

        let now = 3 * 3600 * second;
        let kept: Vec<&Sample> = recent.samples().collect();
        assert!(kept.windows(2).all(|two| two[0].until == two[1].from), "none missing between two");
        let lengths = |older_than: i64| kept.iter().filter(move |s| s.until < now - older_than).map(|s| s.length());
        assert!(kept.iter().filter(|s| s.from >= now - AS_READ).all(|s| s.length() == second));
        assert!(lengths(AS_READ + 20 * second).all(|length| length == STRETCH));
        assert!(kept[0].until >= now - KEPT && kept[0].from <= now - KEPT + 10 * second);
        assert!(kept.len() < 1500, "{}", kept.len());
        let bytes: u64 = kept.iter().map(|s| s.amounts[&1].received_bytes).sum();
        assert_eq!(bytes, 100 * u64::try_from((now - kept[0].from) / second).unwrap(), "every byte of that time");
    }

    #[test]
    fn a_reading_over_a_slots_border_is_kept_as_what_each_slot_got_and_never_put_together_over_it() {
        // Booted a second before the hour; the slot's border is at 301 seconds.
        let booted = 3_599_000;
        let parts = sample(297_000, 307_000, 1001).by_slot(booted);
        let told = |s: &Sample| (s.from, s.until, s.slot, s.amounts[&1].received_bytes);
        assert_eq!(
            parts.iter().map(told).collect::<Vec<_>>(),
            [(297_000, 301_000, 3600, 400), (301_000, 307_000, 3900, 601)]
        );
        let mut recent = Recent::default();
        parts.into_iter().for_each(|part| recent.push(part));
        recent.push(sample(AS_READ + 400_000, AS_READ + 401_000, 1));
        assert_eq!(recent.samples().count(), 3);
    }

    #[test]
    fn readings_with_a_gap_between_are_never_put_together() {
        let mut recent = Recent::default();
        recent.push(sample(0, 2_000, 1));
        recent.push(sample(5_000, 7_000, 1));
        recent.push(sample(AS_READ + 20_000, AS_READ + 21_000, 1));
        assert_eq!(recent.samples().count(), 3);
    }
}
