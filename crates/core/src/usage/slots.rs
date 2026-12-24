//! The arithmetic of slots: how an amount spreads over the time it was carried in (pure).

use crate::resources::Amount;

/// A slot of the lately kept tier, in seconds: 5 minutes.
pub(super) const FIVE_MINUTES: i64 = 300;
/// A slot of the tier kept for ever, or for a year on a small disk ([`super::room`]), in seconds.
pub(super) const HOUR: i64 = 3600;
pub(super) const DAY: i64 = 86_400;

impl std::ops::AddAssign for Amount {
    fn add_assign(&mut self, more: Amount) {
        self.received_bytes = self.received_bytes.saturating_add(more.received_bytes);
        self.sent_bytes = self.sent_bytes.saturating_add(more.sent_bytes);
    }
}

impl Amount {
    pub fn is_zero(&self) -> bool {
        *self == Amount::default()
    }

    /// `of` / `parts` of it, rounded down.
    pub(super) fn part(self, of: i64, parts: i64) -> Amount {
        let part = |bytes: u64| scaled(bytes, of, parts);
        Amount { received_bytes: part(self.received_bytes), sent_bytes: part(self.sent_bytes) }
    }

    /// The speed it was carried at over `milliseconds`.
    pub(super) fn speed(self, milliseconds: i64) -> Speed {
        let bps = |bytes: u64| scaled(bytes, 8000, milliseconds);
        Speed { received_bps: bps(self.received_bytes), sent_bps: bps(self.sent_bytes) }
    }
}

/// `amount` × `of` / `parts`, rounded down.
fn scaled(amount: u64, of: i64, parts: i64) -> u64 {
    let (of, parts) = (u128::from(of.max(0).unsigned_abs()), u128::from(parts.max(1).unsigned_abs()));
    u64::try_from(u128::from(amount) * of / parts).unwrap_or(u64::MAX)
}

/// A speed both ways, in bits per second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Speed {
    pub(super) received_bps: u64,
    pub(super) sent_bps: u64,
}

impl Speed {
    /// The higher of the two, each way.
    pub(super) fn max(self, other: Speed) -> Speed {
        Speed { received_bps: self.received_bps.max(other.received_bps), sent_bps: self.sent_bps.max(other.sent_bps) }
    }
}

/// What a slot holds: how much, and the highest speed in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Slot {
    pub(super) amount: Amount,
    pub(super) peak: Speed,
}

impl Slot {
    /// With `other`, of the same time: the amounts together, and the higher of the speeds.
    pub(super) fn join(&mut self, other: Slot) {
        self.amount += other.amount;
        self.peak = self.peak.max(other.peak);
    }
}

/// The start of the slot of `length` that `moment` is in.
pub(super) fn floor(moment: i64, length: i64) -> i64 {
    moment.div_euclid(length) * length
}

/// `amount`, carried evenly from `from` until `until` (milliseconds since 1970), over the slots of
/// `seconds` that time crosses: each slot's start, in seconds, and its part. The parts add up to
/// `amount`, and a slot whose part is nothing is left out.
pub(super) fn spread(amount: Amount, from: i64, until: i64, seconds: i64) -> Vec<(i64, Amount)> {
    let (length, slot) = (until - from, seconds * 1000);
    let mut parts = Vec::new();
    let mut told = Amount::default();
    let mut start = floor(from, slot);
    while start < until {
        // What was carried by the slot's end, less what was told already: nothing is lost to rounding.
        let by_its_end = amount.part((start + slot).min(until) - from, length);
        let part = Amount {
            received_bytes: by_its_end.received_bytes - told.received_bytes,
            sent_bytes: by_its_end.sent_bytes - told.sent_bytes,
        };
        if !part.is_zero() {
            parts.push((start / 1000, part));
        }
        told = by_its_end;
        start += slot;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(received_bytes: u64, sent_bytes: u64) -> Amount {
        Amount { received_bytes, sent_bytes }
    }

    #[test]
    fn an_amount_within_one_slot_is_all_in_it() {
        assert_eq!(spread(amount(1000, 7), 600_000, 610_000, FIVE_MINUTES), [(600, amount(1000, 7))]);
        assert_eq!(spread(amount(1000, 7), 890_000, 900_000, FIVE_MINUTES), [(600, amount(1000, 7))], "to its end");
    }

    #[test]
    fn an_amount_over_a_border_is_shared_by_the_time_on_each_side_and_the_parts_add_up() {
        let parts = spread(amount(1001, 3), 897_000, 907_000, FIVE_MINUTES);
        assert_eq!(parts, [(600, amount(300, 0)), (900, amount(701, 3))]);
    }

    #[test]
    fn a_long_time_is_spread_over_every_slot_it_crosses_and_nothing_is_lost() {
        let parts = spread(amount(1_000_003, 11), 100_000, 100_000 + 7 * 3_600_000, HOUR);
        assert_eq!(parts.len(), 8);
        let mut all = Amount::default();
        parts.iter().for_each(|(_, part)| all += *part);
        assert_eq!(all, amount(1_000_003, 11));
        assert_eq!((parts[0].0, parts[7].0), (0, 7 * HOUR));
    }

    #[test]
    fn a_slot_whose_part_is_nothing_is_left_out() {
        assert_eq!(spread(amount(1, 0), 0, 900_000, FIVE_MINUTES), [(600, amount(1, 0))]);
        assert_eq!(spread(amount(0, 0), 0, 900_000, FIVE_MINUTES), []);
    }

    #[test]
    fn a_speed_is_bits_per_second() {
        assert_eq!(amount(1_250_000, 0).speed(10_000).received_bps, 1_000_000);
    }
}
