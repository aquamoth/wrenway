//! The history a live chart starts from: days, then hours, then 5 minutes, then the readings in memory.

use std::collections::BTreeMap;

use super::{
    file::Counted,
    recent::STRETCH,
    slots::{DAY, FIVE_MINUTES, HOUR, Slot, Speed, floor},
    tally::{Tally, Whose, told_peak},
};
use crate::{
    resources::{Amount, TrafficHistory, TrafficSeries},
    state::GroupId,
    store::StoreError,
};

/// How far back the slices are an hour long, in seconds; before that, a day.
const HOURS_FOR: i64 = 30 * DAY;
/// How far back they are 5 minutes long, up to where memory begins.
const FIVE_MINUTES_FOR: i64 = 2 * DAY;

/// Several series told as one line: an access group's in the whole home's, or all there is of anything
/// else.
pub(super) struct Line {
    pub(super) group: Option<GroupId>,
    pub(super) series: Vec<u32>,
}

/// A slice of time: when it starts and how long it is, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slice {
    start: i64,
    length: i64,
}

/// The slices of one length, and the slots in the file they are told from.
struct Tier {
    /// How long its slots are in the file, in seconds.
    slots: i64,
    /// How long its slices are, in seconds.
    slices: i64,
    /// When its first slice starts, in seconds.
    from: i64,
    /// When its last ends, in milliseconds: where the next tier begins.
    until: i64,
}

impl Tier {
    fn slices(&self) -> impl Iterator<Item = Slice> {
        let (length, until) = (self.slices * 1000, self.until);
        let starts = (self.from * 1000..until).step_by(usize::try_from(length).unwrap_or(1));
        starts.map(move |start| Slice { start, length: length.min(until - start) })
    }
}

impl Tally {
    /// The lines `whose` traffic is told in: the whole home's one for each access group that carried
    /// anything, in the order they are offered, then the infrastructure's, then those deleted since
    /// together; anything else's is one.
    pub(super) fn lines(&self, whose: &Whose) -> Vec<Line> {
        let one = |series: Vec<u32>| vec![Line { group: None, series }];
        let of = |counted: Counted| self.series.get(&counted).copied().into_iter().collect::<Vec<u32>>();
        match whose {
            Whose::Home { groups } => {
                let mut named: Vec<GroupId> = groups.clone();
                named.push(GroupId::infrastructure());
                let deleted = self.series.iter().filter_map(|(counted, id)| match counted {
                    Counted::Group(group) if !named.iter().any(|g| g.0 == *group) => Some(*id),
                    _ => None,
                });
                let deleted = Line { group: None, series: deleted.collect() };
                named
                    .into_iter()
                    .map(|group| Line { series: of(Counted::Group(group.0.clone())), group: Some(group) })
                    .chain([deleted])
                    .filter(|line| !line.series.is_empty())
                    .collect()
            }
            Whose::Group(group) => one(of(Counted::Group(group.0.clone()))),
            Whose::Device { addresses, .. } => one(self
                .series
                .iter()
                .filter(|(c, _)| matches!(c, Counted::Address { address, .. } if addresses.contains(address)))
                .map(|(_, id)| *id)
                .collect()),
            Whose::Port(port) => one(of(Counted::Port(*port))),
            Whose::PortOf(..) => vec![],
        }
    }

    /// Since when anything of `whose` can have been counted, in milliseconds. A device first seen later
    /// than now, before the clock was set back, is counted as long as anything is.
    pub(super) fn since(&self, whose: &Whose) -> Option<i64> {
        match whose {
            Whose::Device { first_seen, .. } if self.now().is_some_and(|now| *first_seen <= now) => {
                self.counted_since().map(|since| since.max(*first_seen))
            }
            _ => self.counted_since(),
        }
    }

    /// `whose` traffic over time, as it is `now` (milliseconds since 1970).
    pub fn history(&mut self, whose: &Whose, now: i64) -> Result<TrafficHistory, StoreError> {
        self.read(|tally| tally.history_kept(whose, now))
    }

    fn history_kept(&self, whose: &Whose, now: i64) -> rusqlite::Result<TrafficHistory> {
        if let Whose::PortOf(id, port) = whose {
            return Ok(self.port_history(id, *port, now));
        }
        let lines = self.lines(whose);
        let Some(since) = self.since(whose) else { return Ok(told(&[], &lines, &[], now)) };
        let booted = self.booted();
        let memory = self.recent.samples().next().map_or(now, |first| booted + first.from);

        let from = |length: i64| floor(since.div_euclid(1000), length);
        let hours = floor(now.div_euclid(1000) - HOURS_FOR, DAY);
        let five_minutes = floor(now.div_euclid(1000) - FIVE_MINUTES_FOR, HOUR);
        let tiers = [
            Tier { slots: HOUR, slices: DAY, from: from(DAY), until: hours * 1000 },
            Tier { slots: HOUR, slices: HOUR, from: hours.max(from(HOUR)), until: five_minutes * 1000 },
            Tier {
                slots: FIVE_MINUTES,
                slices: FIVE_MINUTES,
                from: five_minutes.max(from(FIVE_MINUTES)),
                until: memory,
            },
        ];

        let mut slices: Vec<Slice> = Vec::new();
        let mut columns: Vec<Vec<Slot>> = lines.iter().map(|_| Vec::new()).collect();
        for tier in tiers {
            let first = slices.len();
            slices.extend(tier.slices());
            for (line, column) in lines.iter().zip(&mut columns) {
                column.resize(slices.len(), Slot::default());
                if slices.len() == first {
                    continue;
                }
                for series in &line.series {
                    // The slot memory begins in is told below.
                    let until = floor(tier.until.div_euclid(1000), tier.slots);
                    for (start, slot) in self.file.slots(tier.slots, *series, tier.from, until)? {
                        let Ok(nth) = usize::try_from((start - tier.from) / tier.slices) else { continue };
                        let Some(told) = column.get_mut(first + nth) else { continue };
                        told.join(slot);
                    }
                }
            }
        }
        // When the slot memory begins in starts, and which slice tells its part from before.
        let begins_in = floor(memory.div_euclid(1000), FIVE_MINUTES);
        let before = slices.len().checked_sub(1).filter(|n| slices[*n].start == begins_in * 1000);
        let mut in_slot: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        in_slot.entry(begins_in).or_default().extend(before);
        for sample in self.recent.samples().filter(|sample| booted + sample.until > since) {
            in_slot.entry(sample.slot).or_default().push(slices.len());
            slices.push(Slice { start: booted + sample.from, length: sample.length() });
            for (line, column) in lines.iter().zip(&mut columns) {
                let mut amount = Amount::default();
                line.series.iter().filter_map(|series| sample.amounts.get(series)).for_each(|a| amount += *a);
                column.push(Slot { amount, peak: sample.speed(amount) });
            }
        }
        // What the slots memory has part of hold more than it: from before it began, and what was counted
        // at the same time of day before the clock was set back.
        for (line, column) in lines.iter().zip(&mut columns) {
            for series in &line.series {
                let recalled = self.recalled(*series);
                for (start, slot) in self.file.slots(FIVE_MINUTES, *series, begins_in, now.div_euclid(1000) + 1)? {
                    let known = recalled.get(&start).copied().unwrap_or_default();
                    let more = less(slot.amount, known.amount);
                    let filled = self.filled.max(memory).min((start + FIVE_MINUTES) * 1000);
                    // Nothing after now is told.
                    if more.is_zero() || filled > now {
                        continue;
                    }
                    let within = in_slot.get(&start).into_iter().flatten().copied();
                    let within: Vec<usize> = within.filter(|n| slices[*n].start < filled).collect();
                    share(more, &within, &slices, column);
                    if let Some(first) = before.filter(|first| within.contains(first)) {
                        let peak = peak_before(slot.peak, known.peak, more);
                        column[first].peak = column[first].peak.max(peak);
                    }
                }
            }
        }
        Ok(told(&slices, &lines, &columns, now))
    }

    /// What memory has of `series` in each slot of 5 minutes, by when that starts, in seconds: how much,
    /// and its highest speed.
    fn recalled(&self, series: u32) -> BTreeMap<i64, Slot> {
        let mut recalled: BTreeMap<i64, Slot> = BTreeMap::new();
        for sample in self.recent.samples() {
            let Some(amount) = sample.amounts.get(&series) else { continue };
            recalled.entry(sample.slot).or_default().join(Slot { amount: *amount, peak: sample.speed(*amount) });
        }
        recalled
    }

    /// The history of port `port` of `id`, another item of infrastructure than the appliance: what
    /// memory has.
    fn port_history(&self, id: &crate::state::InfrastructureId, port: u32, now: i64) -> TrafficHistory {
        let booted = self.booted();
        let samples = self.ports.get(id).into_iter().flat_map(|recent| recent.samples());
        let (slices, column): (Vec<Slice>, Vec<Slot>) = samples
            .filter_map(|sample| {
                let amount = *sample.amounts.get(&port)?;
                let slice = Slice { start: booted + sample.from, length: sample.length() };
                Some((slice, Slot { amount, peak: sample.speed(amount) }))
            })
            .unzip();
        told(&slices, &[Line { group: None, series: vec![] }], &[column], now)
    }
}

/// Spreads `amount` over the slices of `column` that `within` names, by how long each is.
fn share(amount: Amount, within: &[usize], slices: &[Slice], column: &mut [Slot]) {
    let whole: i64 = within.iter().map(|n| slices[*n].length).sum();
    let (mut gone, mut told) = (0, Amount::default());
    for n in within {
        gone += slices[*n].length;
        let by_its_end = amount.part(gone, whole);
        column[*n].amount += less(by_its_end, told);
        told = by_its_end;
    }
}

/// The highest speed in a slot before memory begins, when `amount` was carried then: the slot's own,
/// `highest`, unless memory has one as high, `recalled`, so that nobody can tell; nor more than all of it
/// in 10 seconds.
fn peak_before(highest: Speed, recalled: Speed, amount: Amount) -> Speed {
    let most = amount.speed(STRETCH);
    let before = |highest: u64, recalled: u64, most: u64| if highest > recalled { highest.min(most) } else { 0 };
    Speed {
        received_bps: before(highest.received_bps, recalled.received_bps, most.received_bps),
        sent_bps: before(highest.sent_bps, recalled.sent_bps, most.sent_bps),
    }
}

/// `amount` without `part` of it.
fn less(amount: Amount, part: Amount) -> Amount {
    Amount {
        received_bytes: amount.received_bytes.saturating_sub(part.received_bytes),
        sent_bytes: amount.sent_bytes.saturating_sub(part.sent_bytes),
    }
}

/// `columns`, one of each of `lines`, over `slices`, as clients read them.
fn told(slices: &[Slice], lines: &[Line], columns: &[Vec<Slot>], now: i64) -> TrafficHistory {
    let seconds = |milliseconds: i64| milliseconds as f64 / 1000.0;
    let series = lines.iter().enumerate().map(|(n, line)| {
        let slots = columns.get(n).map(Vec::as_slice).unwrap_or_default();
        let peaks = slices.iter().zip(slots).map(|(slice, slot)| told_peak(*slot, slice.length));
        let (peak_received_bps, peak_sent_bps) = peaks.map(|peak| (peak.received_bps, peak.sent_bps)).unzip();
        TrafficSeries {
            group: line.group.clone(),
            received_bytes: slots.iter().map(|slot| slot.amount.received_bytes).collect(),
            sent_bytes: slots.iter().map(|slot| slot.amount.sent_bytes).collect(),
            peak_received_bps,
            peak_sent_bps,
        }
    });
    TrafficHistory {
        now: seconds(now),
        starts: slices.iter().map(|slice| seconds(slice.start)).collect(),
        seconds: slices.iter().map(|slice| seconds(slice.length)).collect(),
        series: series.collect(),
    }
}
