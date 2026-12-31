//! Usage by the day, month and year, from the hours alone, in the appliance's time zone.

use jiff::{ToSpan, Unit, Zoned, civil::Date, tz::TimeZone};

use super::{
    file::Counted,
    slots::{HOUR, Slot, floor},
    tally::{Tally, Whose, told_peak},
};
use crate::{
    resources::{Amount, Moment, Usage, UsageBar, UsagePart, UsagePeriod, UsualAmount, UsualWeek},
    state::GroupId,
    store::StoreError,
};

/// The hours of something, by when each starts (seconds since 1970), in order; one it did nothing in is
/// left out.
type Hours = Vec<(i64, Slot)>;

/// Days in a row: the first, and the day after the last.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Days {
    from: Date,
    until: Date,
}

impl Days {
    /// The `period` that `date` is in.
    fn of(period: UsagePeriod, date: Date) -> Days {
        let from = match period {
            UsagePeriod::Day => date,
            UsagePeriod::Month => date.first_of_month(),
            UsagePeriod::Year => date.first_of_year(),
        };
        Days { from, until: after(period, from) }
    }

    /// When they begin and end in `zone`, in seconds since 1970.
    fn seconds(&self, zone: &TimeZone) -> (i64, i64) {
        (starts(self.from, zone), starts(self.until, zone))
    }

    fn each(&self, step: UsagePeriod) -> impl Iterator<Item = Days> {
        let until = self.until;
        std::iter::successors(Some(self.from), move |from| Some(after(step, *from)))
            .take_while(move |from| *from < until)
            .map(move |from| Days { from, until: after(step, from) })
    }
}

/// The first day after the `period` that begins on `from`.
fn after(period: UsagePeriod, from: Date) -> Date {
    from.saturating_add(match period {
        UsagePeriod::Day => 1.day(),
        UsagePeriod::Month => 1.month(),
        UsagePeriod::Year => 1.year(),
    })
}

/// When the day `date` begins in `zone`, in seconds since 1970.
fn starts(date: Date, zone: &TimeZone) -> i64 {
    // Dates are kept to where every time zone can tell one ([`within_reach`]).
    date.to_zoned(zone.clone()).map_or(0, |start| start.timestamp().as_second())
}

/// `date`, or the nearest a clock can tell in every time zone.
fn within_reach(date: Date) -> Date {
    date.clamp(jiff::civil::date(1970, 1, 2), jiff::civil::date(9000, 1, 1))
}

impl Tally {
    /// How much of `whose` traffic there was in the `period` that `date` is in, today unless given, as
    /// it is `now`, which tells the time zone too.
    pub fn usage(
        &mut self,
        whose: &Whose,
        period: UsagePeriod,
        date: Option<Date>,
        now: &Zoned,
    ) -> Result<Usage, StoreError> {
        self.read(|tally| tally.usage_kept(whose, period, date, now))
    }

    fn usage_kept(
        &self,
        whose: &Whose,
        period: UsagePeriod,
        date: Option<Date>,
        now: &Zoned,
    ) -> rusqlite::Result<Usage> {
        let date = within_reach(date.unwrap_or(now.date()));
        let report = Report::of(period, date, now, self.used_since(whose)?);
        let (from, until) = report.reads();
        let mut parts = Vec::new();
        for line in self.lines(whose) {
            parts.push((line.group, self.hours(&line.series, from, until)?));
        }
        // The home's own hours tell its highest speeds, which its groups' don't: they add up.
        match whose {
            Whose::Home { .. } => {
                let home: Vec<u32> = self.series.get(&Counted::Home).copied().into_iter().collect();
                Ok(report.told(&self.hours(&home, from, until)?, &parts))
            }
            _ => {
                let all = parts.first().map(|(_, hours)| hours.clone()).unwrap_or_default();
                Ok(report.told(&all, &parts))
            }
        }
    }

    /// Since when `whose` usage is counted, in seconds: a group an owner made is counted from its
    /// first hour, since nothing tells when it was made, and so is a way to the internet.
    fn used_since(&self, whose: &Whose) -> rusqlite::Result<Option<i64>> {
        let own = matches!(whose, Whose::Group(group) if group.is_own());
        if own || matches!(whose, Whose::Line(_)) {
            let series = self.lines(whose).into_iter().flat_map(|line| line.series);
            let first = series.map(|series| self.file.first_slot(HOUR, series)).collect::<Result<Vec<_>, _>>()?;
            let first = first.into_iter().flatten().min();
            let since = self.counted_since().map_or(0, |since| since.div_euclid(1000));
            return Ok(first.map(|first| first.max(since)));
        }
        Ok(self.since(whose).map(|since| since.div_euclid(1000)))
    }

    /// The hours of `series` together that start from `from` until `until`.
    fn hours(&self, series: &[u32], from: i64, until: i64) -> rusqlite::Result<Hours> {
        if let [one] = series {
            return self.file.slots(HOUR, *one, from, until);
        }
        let mut hours = std::collections::BTreeMap::new();
        for series in series {
            for (start, slot) in self.file.slots(HOUR, *series, from, until)? {
                hours.entry(start).or_insert_with(Slot::default).join(slot);
            }
        }
        Ok(hours.into_iter().collect())
    }
}

/// Which usage is told, and as of when.
struct Report<'a> {
    period: UsagePeriod,
    days: Days,
    /// The period before.
    before: Days,
    /// What the usual week is taken from: the day's month, or the period itself.
    usual: Days,
    now: &'a Zoned,
    /// Since when anything is counted, in seconds since 1970.
    since: Option<i64>,
}

impl Report<'_> {
    fn of(period: UsagePeriod, date: Date, now: &Zoned, since: Option<i64>) -> Report<'_> {
        let days = Days::of(period, date);
        let before = Days::of(period, days.from.saturating_sub(1.day()));
        let usual = match period {
            UsagePeriod::Day => Days::of(UsagePeriod::Month, date),
            _ => days.clone(),
        };
        Report { period, days, before, usual, now, since }
    }

    /// The hours it is told from: when the first starts, and when the last ends.
    fn reads(&self) -> (i64, i64) {
        let zone = self.now.time_zone();
        let (from, until) = self.usual.seconds(zone);
        (from.min(starts(self.before.from, zone)), until.max(starts(self.days.until, zone)))
    }

    /// The usage, from `all` the hours, and each line's own part of them.
    fn told(&self, all: &Hours, parts: &[(Option<GroupId>, Hours)]) -> Usage {
        let zone = self.now.time_zone();
        let now = self.now.timestamp().as_second();
        let (from, until) = self.days.seconds(zone);
        let so_far = (from..until).contains(&now);
        let counted_since = self.since.and_then(|since| jiff::Timestamp::from_second(since).ok());
        let mut total = Amount::default();
        within(all, from, until).iter().for_each(|(_, slot)| total += slot.amount);
        Usage {
            period: self.period,
            from: self.days.from,
            until: self.days.until,
            so_far,
            counted_since: counted_since.map(|since| since.to_zoned(zone.clone()).date()),
            total,
            before: self.before(all, so_far),
            bars: self.bars(from, until, now).into_iter().map(|bar| told_bar(bar, all, parts, zone)).collect(),
            usual_week: self.usual_week(all, now),
        }
    }

    /// When each bar that has started begins and ends, in seconds: a day's hours, 23 or 25 as the
    /// clocks change, a month's days or a year's months.
    fn bars(&self, from: i64, until: i64, now: i64) -> Vec<(i64, i64)> {
        let zone = self.now.time_zone();
        let bars: Vec<(i64, i64)> = match self.period {
            UsagePeriod::Day => {
                (from..until).step_by(HOUR as usize).map(|start| (start, (start + HOUR).min(until))).collect()
            }
            UsagePeriod::Month => self.days.each(UsagePeriod::Day).map(|day| day.seconds(zone)).collect(),
            UsagePeriod::Year => self.days.each(UsagePeriod::Month).map(|month| month.seconds(zone)).collect(),
        };
        bars.into_iter().filter(|(start, _)| *start <= now).collect()
    }

    /// Everything in the period before; while this one is still going on, up to as many days and hours
    /// into it. `None` when the counting started later than it did.
    fn before(&self, all: &Hours, so_far: bool) -> Option<Amount> {
        let zone = self.now.time_zone();
        let (from, ended) = self.before.seconds(zone);
        self.since.filter(|since| *since <= from)?;
        let mut until = ended;
        if so_far {
            let days = self.now.date().since((Unit::Day, self.days.from)).map_or(0, |days| days.get_days());
            let day = self.before.from.saturating_add(days.days());
            let same = day.to_datetime(self.now.time()).to_zoned(zone.clone());
            until = same.map_or(ended, |same| same.timestamp().as_second().min(ended));
        }
        let mut before = Amount::default();
        for (start, slot) in within(all, from, until) {
            // Of the hour it stops short in, as much as has gone by; one that starts in the period is all
            // the period's, however late that ends.
            let gone_by = if until < ended { (until - start).min(HOUR) } else { HOUR };
            before += slot.amount.part(gone_by, HOUR);
        }
        Some(before)
    }

    /// What a usual week is, by the whole hours and whole days counted until `now`.
    fn usual_week(&self, all: &Hours, now: i64) -> UsualWeek {
        let zone = self.now.time_zone();
        let mut hours: Vec<Vec<Amounts>> = vec![vec![Amounts::default(); 24]; 7];
        let mut by_hour: Vec<Amounts> = vec![Amounts::default(); 24];
        let mut by_weekday: Vec<Amounts> = vec![Amounts::default(); 7];
        if let Some(since) = self.since {
            let (from, until) = self.usual.seconds(zone);
            let first = floor(from.max(since) + HOUR - 1, HOUR);
            let mut counted = within(all, first, until).iter().peekable();
            for start in (first..until.min(floor(now, HOUR))).step_by(HOUR as usize) {
                let amount = counted.next_if(|(at, _)| *at == start).map_or_else(Amount::default, |(_, s)| s.amount);
                let Ok(at) = jiff::Timestamp::from_second(start) else { continue };
                let at = at.to_zoned(zone.clone());
                let (weekday, hour) = (weekday(at.date()), usize::from(at.hour().unsigned_abs()));
                hours[weekday][hour].add(amount);
                by_hour[hour].add(amount);
            }
            for day in self.usual.each(UsagePeriod::Day) {
                let (from, until) = day.seconds(zone);
                if since <= from && until <= now {
                    let mut amount = Amount::default();
                    within(all, from, until).iter().for_each(|(_, slot)| amount += slot.amount);
                    by_weekday[weekday(day.from)].add(amount);
                }
            }
        }
        let medians = |all: Vec<Amounts>| all.into_iter().map(Amounts::median).collect::<Vec<_>>();
        UsualWeek {
            from: self.usual.from,
            until: self.usual.until,
            hours: hours.into_iter().map(medians).collect(),
            by_hour: medians(by_hour),
            by_weekday: medians(by_weekday),
        }
    }
}

/// Which day of the week `date` is, Monday 0.
fn weekday(date: Date) -> usize {
    usize::from(date.weekday().to_monday_zero_offset().unsigned_abs())
}

/// Those of `hours` that start from `from` until `until`.
fn within(hours: &Hours, from: i64, until: i64) -> &[(i64, Slot)] {
    let first = hours.partition_point(|(start, _)| *start < from);
    let last = hours.partition_point(|(start, _)| *start < until);
    hours.get(first..last).unwrap_or_default()
}

fn told_bar((from, until): (i64, i64), all: &Hours, parts: &[(Option<GroupId>, Hours)], zone: &TimeZone) -> UsageBar {
    let moment = |second: i64| {
        Moment(jiff::Timestamp::from_second(second).unwrap_or(jiff::Timestamp::MAX).to_zoned(zone.clone()))
    };
    let mut highest = Slot::default().peak;
    for (_, slot) in within(all, from, until) {
        highest = highest.max(told_peak(*slot, HOUR * 1000));
    }
    let part = |(group, hours): &(Option<GroupId>, Hours)| {
        let mut amount = Amount::default();
        within(hours, from, until).iter().for_each(|(_, slot)| amount += slot.amount);
        let Amount { received_bytes, sent_bytes } = amount;
        (!amount.is_zero()).then(|| UsagePart { group: group.clone(), received_bytes, sent_bytes })
    };
    UsageBar {
        from: moment(from),
        until: moment(until),
        parts: parts.iter().filter_map(part).collect(),
        peak_received_bps: highest.received_bps,
        peak_sent_bps: highest.sent_bps,
    }
}

/// Amounts to take the median of.
#[derive(Debug, Clone, Default)]
struct Amounts {
    received: Vec<u64>,
    sent: Vec<u64>,
    total: Vec<u64>,
}

impl Amounts {
    fn add(&mut self, amount: Amount) {
        self.received.push(amount.received_bytes);
        self.sent.push(amount.sent_bytes);
        self.total.push(amount.received_bytes.saturating_add(amount.sent_bytes));
    }

    /// The median of each, on its own; `None` of none.
    fn median(self) -> Option<UsualAmount> {
        Some(UsualAmount {
            received_bytes: median(self.received)?,
            sent_bytes: median(self.sent)?,
            total_bytes: median(self.total)?,
        })
    }
}

/// The middle one of `all`; of an even number, the mean of the middle two.
fn median(mut all: Vec<u64>) -> Option<u64> {
    all.sort_unstable();
    let upper = *all.get(all.len() / 2)?;
    match all.len() % 2 {
        1 => Some(upper),
        _ => {
            let lower = all[all.len() / 2 - 1];
            Some(lower + (upper - lower) / 2)
        }
    }
}
