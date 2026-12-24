//! Each port's traffic rate (#340): bits per second in and out, between the port's last two
//! readings of its byte counters ([`wrenway_adoption::Octets`]), by the time each was read. Like every
//! reading, it is kept in memory alone ([`crate::observations::Readings`]), never in the store.
//!
//! A rate is told only where it can be trusted: not until the second reading, not for a counter that
//! went backwards (the switch restarted, or its counters were cleared), and not where the switch
//! tells no counters. A 32-bit counter (`ifInOctets`) that went backwards may have wrapped once,
//! which it does every 34 seconds at 1 Gbit/s: it is unwrapped, unless that makes the port carry more
//! than its link runs at, which only a restart explains.
//!
//! What a port carried between the two is told too ([`Traffic::carried`]), for the port's live chart
//! (#386).

use std::{collections::BTreeMap, time::Duration};

use tokio::time::Instant;
use wrenway_adoption::Octets;

use crate::resources::Amount;

/// How far apart two readings must be for a rate between them: closer ones (a check reading an item
/// a moment after the schedule did) tell more of the moment the counters were read than of the
/// traffic, so the later one is left out.
pub const SPAN: Duration = Duration::from_secs(1);

/// A port's traffic rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    /// Bits per second it received: what came in from the far end.
    pub in_bps: u64,
    /// Bits per second it sent.
    pub out_bps: u64,
}

/// What the ports of one switch or access point carried between its last two readings: each port that
/// can be told ([`Traffic::rate`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried {
    pub from: Instant,
    pub until: Instant,
    pub ports: BTreeMap<u32, Amount>,
}

/// One switch's or access point's counters, when they were read, and what each port carried since the
/// reading before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Traffic {
    at: Instant,
    octets: BTreeMap<u32, Octets>,
    carried: Option<Carried>,
}

impl Traffic {
    /// Its first reading, read `at`: no rate yet.
    pub fn first(at: Instant, octets: BTreeMap<u32, Octets>) -> Traffic {
        Traffic { at, octets, carried: None }
    }

    /// When the counters it goes by were read.
    pub fn at(&self) -> Instant {
        self.at
    }

    /// With the counters `octets` read `at`, each port's rate since this reading: each port's link
    /// speed in Mbit/s, where `speed` tells it, bounds what a wrapped 32-bit counter may have carried.
    /// A reading earlier than [`SPAN`] after this one leaves it as it is.
    pub fn then(&self, at: Instant, octets: BTreeMap<u32, Octets>, speed: impl Fn(u32) -> Option<u32>) -> Traffic {
        let Some(span) = at.checked_duration_since(self.at).filter(|span| *span >= SPAN) else {
            return self.clone();
        };
        let ports = octets
            .iter()
            .filter_map(|(port, now)| {
                let before = self.octets.get(port)?;
                Some((*port, carried(before, now, span, speed(*port))?))
            })
            .collect();
        Traffic { at, octets, carried: Some(Carried { from: self.at, until: at, ports }) }
    }

    /// Port `port`'s rate, where it can be told.
    pub fn rate(&self, port: u32) -> Option<Rate> {
        let carried = self.carried.as_ref()?;
        let (amount, span) = (carried.ports.get(&port)?, carried.until - carried.from);
        Some(Rate { in_bps: bps(amount.received_bytes, span)?, out_bps: bps(amount.sent_bytes, span)? })
    }

    /// What its ports carried since the reading before; `None` until there are two.
    pub fn carried(&self) -> Option<Carried> {
        self.carried.clone()
    }
}

/// The speed of `bytes` carried in `span`, in bits per second.
fn bps(bytes: u64, span: Duration) -> Option<u64> {
    u64::try_from(u128::from(bytes) * 8 * 1_000_000_000 / span.as_nanos().max(1)).ok()
}

/// What was carried between `before` and `now`, read `span` apart, on a port whose link runs at
/// `speed_mbps` where it tells.
fn carried(before: &Octets, now: &Octets, span: Duration, speed_mbps: Option<u32>) -> Option<Amount> {
    if before.wraps != now.wraps {
        return None;
    }
    let carried = |from: u64, to: u64| -> Option<u64> {
        if to >= from {
            return Some(to - from);
        }
        // Only a 32-bit counter wraps, and once at most, by what the link could carry.
        let limit = u64::from(u32::MAX);
        if !now.wraps || from > limit || to > limit {
            return None;
        }
        let bytes = to + (limit + 1) - from;
        let rate = bps(bytes, span)?;
        let fastest = speed_mbps.map(|s| u64::from(s) * 1_000_000);
        fastest.is_none_or(|fastest| rate <= fastest + fastest / 10).then_some(bytes)
    };
    Some(Amount {
        received_bytes: carried(before.received, now.received)?,
        sent_bytes: carried(before.sent, now.sent)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn octets(received: u64, sent: u64, wraps: bool) -> BTreeMap<u32, Octets> {
        BTreeMap::from([(1, Octets { received, sent, wraps })])
    }

    fn gigabit(_: u32) -> Option<u32> {
        Some(1000)
    }

    #[test]
    fn a_rate_is_told_from_the_second_reading_by_the_time_between_them() {
        let start = Instant::now();
        let first = Traffic::first(start, octets(1_000, 2_000, false));
        assert_eq!(first.rate(1), None, "one reading tells no rate");

        let second = first.then(start + Duration::from_secs(4), octets(1_000 + 500_000, 2_000 + 1_000, false), gigabit);
        assert_eq!(second.rate(1), Some(Rate { in_bps: 1_000_000, out_bps: 2_000 }));
        assert_eq!(second.rate(2), None, "a port it told no counters for");
        let carried = second.carried().unwrap();
        assert_eq!((carried.from, carried.until), (start, start + Duration::from_secs(4)));
        assert_eq!(carried.ports, BTreeMap::from([(1, Amount { received_bytes: 500_000, sent_bytes: 1_000 })]));
        assert_eq!(first.carried(), None);
    }

    #[test]
    fn a_reading_too_soon_after_the_last_is_left_out() {
        let start = Instant::now();
        let first = Traffic::first(start, octets(0, 0, false));
        let soon = first.then(start + Duration::from_millis(200), octets(10, 10, false), gigabit);
        assert_eq!(soon, first);
        let earlier = first.then(start - Duration::from_secs(2), octets(10, 10, false), gigabit);
        assert_eq!(earlier, first, "one read before it, applied after");
    }

    #[test]
    fn a_counter_that_went_backwards_tells_no_rate() {
        let start = Instant::now();
        let first = Traffic::first(start, octets(5_000_000, 5_000_000, false));
        let restarted = first.then(start + Duration::from_secs(3), octets(1_000, 6_000_000, false), gigabit);
        assert_eq!(restarted.rate(1), None);

        let after = restarted.then(start + Duration::from_secs(6), octets(1_000 + 375, 6_000_000, false), gigabit);
        assert_eq!(after.rate(1), Some(Rate { in_bps: 1_000, out_bps: 0 }), "and one again from the next");
    }

    #[test]
    fn a_32_bit_counter_that_wrapped_once_is_unwrapped_unless_the_link_could_not_carry_it() {
        let start = Instant::now();
        let near_the_top = u64::from(u32::MAX) - 999;
        let first = Traffic::first(start, octets(near_the_top, 0, true));
        // 1000 bytes to the top, then 3000 more: 4000 bytes in 2 seconds.
        let wrapped = first.then(start + Duration::from_secs(2), octets(3_000, 0, true), gigabit);
        assert_eq!(wrapped.rate(1), Some(Rate { in_bps: 16_000, out_bps: 0 }));
        assert_eq!(wrapped.carried().unwrap().ports[&1].received_bytes, 4_000);

        let first = Traffic::first(start, octets(2_000_000_000, 0, true));
        let restarted = first.then(start + Duration::from_secs(2), octets(1_000, 0, true), |_| Some(100));
        assert_eq!(restarted.rate(1), None, "4.3 GB less 2 GB in 2 s is more than 100 Mbit/s carries");

        let first = Traffic::first(start, octets(2_000, 0, false));
        let backwards = first.then(start + Duration::from_secs(2), octets(1_000, 0, false), gigabit);
        assert_eq!(backwards.rate(1), None, "a 64-bit counter never wraps");
    }
}
