//! The tally over a time a test makes up: its slots, its histories and its usage.

use std::collections::BTreeMap;

use jiff::{Timestamp, Zoned, civil::date, tz::TimeZone};
use wrenway_hal::{DeviceCounters, PortCounters};

use super::*;
use crate::resources::{Amount, TrafficHistory, Usage, UsagePeriod, UsualAmount};

const TABLET: &str = "02:00:00:00:00:01";
const MB: u64 = 1_000_000;

/// A box that counts one tablet in Home, and the tally that reads it.
struct Counting {
    tally: Tally,
    clock: Clock,
    boot: u32,
    counters: DeviceCounters,
}

impl Counting {
    /// Counting from `start` on, when the box had been up for a second.
    fn from(start: &str, tally: Tally) -> Counting {
        let counters = DeviceCounters { hardware_address: TABLET.into(), group: "home".into(), ..Default::default() };
        let start = start.parse::<Zoned>().unwrap().timestamp().as_millisecond();
        let mut counting = Counting { tally, clock: Clock { now: start - 1000, since_boot: 0 }, boot: 1, counters };
        counting.carry(1, 0, 0);
        counting
    }

    fn in_memory(start: &str) -> Counting {
        Counting::from(start, Tally::in_memory())
    }

    /// `seconds` go by, in which the tablet receives `received` bytes and sends `sent`, read once at
    /// their end.
    fn carry(&mut self, seconds: i64, received: u64, sent: u64) {
        self.clock.now += seconds * 1000;
        self.clock.since_boot += seconds * 1000;
        self.counters.received_bytes += received;
        self.counters.sent_bytes += sent;
        self.read();
    }

    /// All the tablet carried since the box booted.
    fn amount(&self) -> Amount {
        Amount { received_bytes: self.counters.received_bytes, sent_bytes: self.counters.sent_bytes }
    }

    fn read(&mut self) {
        self.tally.told(self.clock, &self.boot.to_string());
        self.tally.count(self.clock, std::slice::from_ref(&self.counters), &[], &BTreeMap::new(), None);
    }

    /// The box starts again, its clock at `now`, and the core with it, on the file at `path`.
    fn restart(&mut self, now: &str, path: &std::path::Path) {
        self.tally.write();
        self.tally = Tally::kept_in(path);
        self.boot += 1;
        self.set(now);
        self.clock.since_boot = 0;
        self.counters.received_bytes = 0;
        self.counters.sent_bytes = 0;
    }

    /// The clock is set to `now`.
    fn set(&mut self, now: &str) {
        self.clock.now = now.parse::<Zoned>().unwrap().timestamp().as_millisecond();
    }

    /// `hours` go by, each with `received` bytes, read at the end of each.
    fn hours(&mut self, hours: usize, received: u64) {
        (0..hours).for_each(|_| self.carry(3600, received, 0));
    }

    fn history(&mut self) -> TrafficHistory {
        self.tally.history(&Whose::Group(GroupId::home()), self.clock.now).unwrap()
    }

    fn usage(&mut self, period: UsagePeriod, day: Option<jiff::civil::Date>, zone: &str) -> Usage {
        let zone = TimeZone::get(zone).unwrap();
        let now = Timestamp::from_millisecond(self.clock.now).unwrap().to_zoned(zone);
        self.tally.usage(&Whose::Group(GroupId::home()), period, day, &now).unwrap()
    }
}

fn received(history: &TrafficHistory) -> u64 {
    history.series[0].received_bytes.iter().sum()
}

/// How many slices of each length there are, in order.
fn lengths(history: &TrafficHistory) -> Vec<(f64, usize)> {
    let mut lengths: Vec<(f64, usize)> = Vec::new();
    for seconds in &history.seconds {
        match lengths.last_mut() {
            Some((length, count)) if length == seconds => *count += 1,
            _ => lengths.push((*seconds, 1)),
        }
    }
    lengths
}

/// Each slice begins where the one before ended.
fn without_gaps(history: &TrafficHistory) -> bool {
    (1..history.starts.len())
        .all(|n| (history.starts[n - 1] + history.seconds[n - 1] - history.starts[n]).abs() < 0.002)
}

#[test]
fn a_history_is_of_days_then_hours_then_five_minutes_then_the_readings_and_adds_up() {
    let mut counting = Counting::in_memory("2030-03-01T00:00:00Z[UTC]");
    // 40 days by the hour, then a day and three hours by the reading.
    counting.hours(40 * 24, 3600);
    for _ in 0..27 * 360 {
        counting.carry(10, 10, 0);
    }

    let history = counting.history();

    assert_eq!(received(&history), (41 * 24 + 3) * 3600);
    assert!(without_gaps(&history));
    let lengths = lengths(&history);
    // 41 days and 3 hours in, days end 30 days back, at that day's start; the first holds the second
    // before the start too.
    assert_eq!(lengths[0], (86_400.0, 12), "{lengths:?}");
    assert_eq!(lengths[1], (3600.0, 28 * 24 + 3));
    assert_eq!(lengths[2].0, 300.0);
    assert_eq!(lengths.last(), Some(&(10.0, 720 + 1)));
    assert!(history.series[0].peak_received_bps.iter().all(|bps| *bps <= 8), "10 bytes in 10 seconds");
}

#[test]
fn watching_raises_no_highest_speed() {
    let mut counting = Counting::in_memory("2030-06-12T10:00:00Z[UTC]");
    // 10 MB in one second of ten, read every second.
    for second in 0..30 {
        counting.carry(1, if second == 13 { 10 * MB } else { 0 }, 0);
    }
    let day = counting.usage(UsagePeriod::Day, None, "UTC");
    assert_eq!(day.total.received_bytes, 10 * MB);
    let highest = day.bars[10].peak_received_bps;
    assert!((8_000_000..9_000_000).contains(&highest), "over 9 to 10 seconds, not 80 Mbit/s: {highest}");
    let lately = counting.history().series[0].peak_received_bps.iter().copied().max();
    assert_eq!(lately, Some(80_000_000), "the readings themselves tell the second");
}

#[test]
fn a_clock_that_jumps_moves_where_readings_land_and_never_what_they_come_to() {
    let mut counting = Counting::in_memory("2020-01-01T00:00:00Z[UTC]");
    counting.carry(10, 1000, 0);
    // The clock is set, ten years later.
    counting.clock.now += Timestamp::from_second(315_619_200).unwrap().as_millisecond();
    counting.carry(10, 1000, 0);
    let day = counting.usage(UsagePeriod::Day, None, "UTC");
    assert_eq!((day.from, day.total.received_bytes), (date(2030, 1, 1), 1000));
    assert_eq!(day.counted_since, Some(date(2029, 12, 31)), "the counting began as the box booted, a second before");
    let history = counting.history();
    assert_eq!(received(&history), 1000);
    assert!(without_gaps(&history));

    // Then an hour back.
    counting.clock.now -= 3_600_000;
    counting.carry(10, 500, 0);
    counting.carry(10, 500, 0);
    let history = counting.history();
    assert!(without_gaps(&history), "{:?}", history.starts);
    assert_eq!(received(&history), 1000, "what lies after now isn't told");
    assert_eq!(counting.usage(UsagePeriod::Year, Some(date(2030, 1, 1)), "UTC").total.received_bytes, 1000);
    assert_eq!(counting.usage(UsagePeriod::Year, Some(date(2029, 1, 1)), "UTC").total.received_bytes, 1000);
    // And once that time comes again, it has both.
    counting.carry(3600, 0, 0);
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 1000);
}

#[test]
fn a_chart_adds_up_to_the_usage_however_the_readings_lie_over_the_slots() {
    let mut counting = Counting::in_memory("2030-06-12T10:00:00Z[UTC]");
    // 10 MB every 7 seconds, read every second; the readings put together never fit the 5 minutes.
    for second in 0..3 * 3600u64 {
        counting.carry(1, if second % 7 == 0 { 10 * MB } else { 0 }, 0);
        if second > 7200 && second % 61 == 0 {
            let history = counting.history();
            assert_eq!(received(&history), counting.counters.received_bytes, "at {second}");
            assert!(without_gaps(&history));
        }
    }
}

#[test]
fn the_first_slice_from_before_memory_has_no_speed_reached_since() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(100, 100, 0);
    counting.tally.write();
    counting.tally = Tally::kept_in(&file);
    counting.carry(10, 10 * MB, 0);
    let history = counting.history();
    let speeds = &history.series[0].peak_received_bps;
    assert_eq!((history.seconds[1], speeds[1], speeds[2]), (100.0, 8, 8 * MB), "{:?}", history.seconds);

    // One reached before is told, for as long as memory has none as high.
    counting.tally.write();
    counting.tally = Tally::kept_in(&file);
    counting.carry(10, MB, 0);
    assert_eq!(counting.history().series[0].peak_received_bps[1..], [8 * MB, 8 * MB / 10]);
}

#[test]
fn an_hour_nothing_was_carried_in_has_no_highest_speed() {
    let mut counting = Counting::in_memory("2030-06-12T10:00:00Z[UTC]");
    counting.carry(3585, 0, 0);
    // Read every second, a download ends 2 seconds before the hour does.
    for second in 0..60 {
        counting.carry(1, if second < 13 { 12 * MB } else { 0 }, 0);
    }
    let bars = counting.usage(UsagePeriod::Day, None, "UTC").bars;
    assert!(bars[10].peak_received_bps > 50_000_000, "{}", bars[10].peak_received_bps);
    assert_eq!((bars[11].parts.len(), bars[11].peak_received_bps), (0, 0));
}

#[test]
fn a_clock_behind_at_a_later_start_never_loses_since_when_is_counted() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-01-01T00:00:00Z[UTC]", Tally::kept_in(&file));
    counting.hours(40 * 24, 1000);
    counting.restart("1970-01-02T00:00:00Z[UTC]", &file);
    counting.carry(10, 5, 0);
    assert!(counting.history().starts.len() < 10, "by the wrong clock, only this start is there");

    // NTP sets it.
    counting.set("2030-02-10T00:01:00Z[UTC]");
    counting.tally.told(counting.clock, &counting.boot.to_string());
    assert!(counting.history().starts.len() < 2000, "told right, and nothing counted since");
    counting.carry(10, 7, 0);
    let since = |counting: &mut Counting| counting.usage(UsagePeriod::Month, None, "UTC").counted_since;
    assert_eq!(since(&mut counting), Some(date(2029, 12, 31)));
    assert_eq!(received(&counting.history()), 40 * 24 * 1000 + 7);
    assert!(counting.usage(UsagePeriod::Month, None, "UTC").before.unwrap().received_bytes >= 9 * 24 * 1000);

    // Nor when it is set wrong by hand and right again, or was wrong until the box restarted.
    counting.set("2039-01-01T00:00:00Z[UTC]");
    counting.carry(10, 1, 0);
    counting.set("2030-02-10T01:00:00Z[UTC]");
    counting.carry(10, 1, 0);
    assert_eq!(since(&mut counting), Some(date(2029, 12, 31)));
    counting.restart("1970-01-02T00:00:00Z[UTC]", &file);
    counting.carry(10, 5, 0);
    counting.restart("2030-02-11T00:00:00Z[UTC]", &file);
    counting.carry(10, 5, 0);
    assert_eq!(since(&mut counting), Some(date(2029, 12, 31)));
}

#[test]
fn a_first_start_by_a_clock_not_set_yet_is_no_time_counted() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2029-05-31T00:00:00Z[UTC]", Tally::kept_in(&file));
    counting.hours(2, 10);
    // Restarted before the clock is set.
    counting.restart("2029-05-31T03:00:00Z[UTC]", &file);
    counting.carry(10, 5, 0);
    counting.set("2030-03-01T00:00:00Z[UTC]");
    counting.hours(20 * 24, 1000);
    let year = counting.usage(UsagePeriod::Year, None, "UTC");
    assert_eq!(year.counted_since, Some(date(2030, 2, 28)));
    assert_eq!(year.usual_week.by_hour[5].unwrap().received_bytes, 1000);
    assert_eq!(counting.usage(UsagePeriod::Month, None, "UTC").before, None);
}

#[test]
fn a_box_switched_off_for_months_goes_on_where_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-05-01T00:00:00Z[UTC]", Tally::kept_in(&file));
    counting.hours(100 * 24, 1000);
    for restarted in ["2031-02-25T00:00:00Z[UTC]", "2031-03-06T00:00:00Z[UTC]", "2031-03-15T00:00:00Z[UTC]"] {
        counting.restart(restarted, &file);
        counting.hours(9 * 24, 1000);
        let usage = counting.usage(UsagePeriod::Month, None, "UTC");
        assert_eq!(usage.counted_since, Some(date(2030, 4, 30)), "{restarted}");
    }
    assert_eq!(received(&counting.history()), 127 * 24 * 1000);
    assert!(counting.usage(UsagePeriod::Month, None, "UTC").before.is_some());
}

#[test]
fn a_core_killed_after_the_clock_was_set_forward_counts_nothing_twice() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(60, 1000, 0);
    counting.tally.write();
    counting.set("2030-06-14T10:00:00Z[UTC]");
    counting.tally = Tally::kept_in(&file);
    counting.carry(10, 30, 0);
    assert_eq!(counting.usage(UsagePeriod::Month, None, "UTC").total.received_bytes, 1030);
}

#[test]
fn a_reading_after_a_long_time_is_spread_over_it() {
    let mut counting = Counting::in_memory("2030-06-12T10:00:00Z[UTC]");
    counting.carry(3 * 3600, 3 * MB, 0);
    let day = counting.usage(UsagePeriod::Day, None, "UTC");
    let bars: Vec<u64> = day.bars.iter().flat_map(|bar| &bar.parts).map(|part| part.received_bytes).collect();
    assert_eq!(bars, [MB, MB, MB]);
    assert_eq!(day.bars[11].peak_received_bps, 8 * MB / 3600);
    let history = counting.history();
    assert_eq!((received(&history), without_gaps(&history)), (3 * MB, true));
}

#[test]
fn what_went_over_the_cable_and_each_phone_is_told_apart_a_phone_by_the_name_it_last_had() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut tally = Tally::kept_in(&file);
    let start = "2030-06-12T10:00:00Z".parse::<Timestamp>().unwrap().as_millisecond();
    let read = |tally: &mut Tally, second: i64, ports: &[(u32, u64)], phone: &str| {
        let clock = Clock { now: start + second * 1000, since_boot: second * 1000 };
        let ports: Vec<PortCounters> = ports
            .iter()
            .map(|(port, received)| PortCounters { port: *port, received_bytes: *received, sent_bytes: 0 })
            .collect();
        let lines =
            BTreeMap::from([(1, Line::cable()), (101, Line::phone("A1", phone)), (102, Line::phone("B1", "Waiting"))]);
        tally.told(clock, "1");
        tally.count(clock, &[], &ports, &lines, Some(101)).unwrap()
    };
    let carried = read(&mut tally, 10, &[(1, 100), (2, 7), (101, 30)], "Phone");
    assert_eq!(carried.ports.iter().map(|p| p.port).collect::<Vec<_>>(), [1, 2], "a phone is no port");
    read(&mut tally, 20, &[(1, 150), (2, 7), (101, 50), (102, 3)], "Phone");
    // Unplugged, and in again: its counter starts over, however much it has counted when it is read.
    read(&mut tally, 30, &[(1, 150)], "Phone");
    read(&mut tally, 40, &[(1, 150), (101, 60)], "Phone");
    // Under another name.
    read(&mut tally, 50, &[(1, 150), (101, 5)], "Kitchen phone");
    tally.write();

    let mut tally = Tally::kept_in(&file);
    let now = Timestamp::from_millisecond(start + 50_000).unwrap().to_zoned(TimeZone::UTC);
    let told: Vec<_> = tally
        .ways_out()
        .into_iter()
        .map(|line| {
            let usage = tally.usage(&Whose::Line(line.id().into()), UsagePeriod::Month, None, &now).unwrap();
            (line.id().to_string(), line.name().map(String::from), usage.total.received_bytes)
        })
        .collect();
    assert_eq!(told, [("cable".into(), None, 150), ("A1".into(), Some("Kitchen phone".into()), 115)]);
}

#[test]
fn a_core_started_again_goes_on_and_a_box_started_again_starts_from_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(10, 1000, 0);
    counting.tally.write();
    // Counted, but not written: a core killed now counts it again from the file's counters.
    counting.carry(10, 300, 0);

    counting.tally = Tally::kept_in(&file);
    counting.carry(10, 100, 0);
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 1400);

    // The box restarts, and has been up for longer than when it was last read.
    counting.restart("2030-06-12T10:02:00Z[UTC]", &file);
    counting.carry(3600, 5000, 0);
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 6400);
}

#[test]
fn five_minutes_are_kept_three_days_and_hours_for_ever() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-01-01T00:00:00Z[UTC]", Tally::kept_in(&file));
    for _ in 0..200 {
        counting.carry(3600, 3600, 0);
        counting.tally.write();
    }
    let db = rusqlite::Connection::open(&file).unwrap();
    let slots = |seconds: i64| -> i64 {
        // The home, the group and the address.
        db.query_row("SELECT count(*) / 3 FROM slots WHERE seconds = ?1", [seconds], |r| r.get(0)).unwrap()
    };
    assert_eq!(slots(3600), 200);
    assert_eq!(slots(300), 72 * 12);
}

/// A tablet used for 400 days on a disk of `bytes`: when its oldest hour left started, how many days
/// before the end, and how much the file holds.
fn on_a_disk_of(bytes: u64) -> (Counting, i64, u64) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut tally = Tally::kept_in(&file);
    tally.file.on_a_disk_of(bytes);
    let mut counting = Counting::from("2030-01-01T00:00:00Z[UTC]", tally);
    for _ in 0..400 {
        counting.hours(24, MB);
        counting.tally.write();
    }
    let db = rusqlite::Connection::open(&file).unwrap();
    let number = |sql: &str| -> i64 { db.query_row(sql, [], |r| r.get(0)).unwrap() };
    let oldest = number("SELECT min(start) FROM slots WHERE seconds = 3600");
    let pages = number("PRAGMA page_count") - number("PRAGMA freelist_count");
    let days = (counting.clock.now / 1000 - oldest) / 86_400;
    (counting, days, (pages * number("PRAGMA page_size")) as u64)
}

#[test]
fn a_small_disk_keeps_a_year_and_says_since_when() {
    let (mut counting, days, _) = on_a_disk_of(13 << 20);

    assert_eq!(days, 366);
    let usage = counting.usage(UsagePeriod::Year, None, "UTC");
    assert_eq!(usage.counted_since, Some(date(2030, 2, 4)), "not since the counting began");
    assert_eq!(on_a_disk_of(512 << 20).1, 400, "a larger one keeps it all");
}

#[test]
fn a_disk_too_small_for_a_year_keeps_the_latest_that_fits() {
    let (mut counting, days, holds) = on_a_disk_of(1 << 20);

    assert!(holds <= (1 << 20) / 2, "{holds}");
    assert!((60..366).contains(&days), "{days}");
    let month = counting.usage(UsagePeriod::Month, Some(date(2031, 1, 15)), "UTC");
    assert_eq!(month.total.received_bytes, 31 * 24 * MB, "last month is whole");
    assert_eq!(on_a_disk_of(1 << 16).1, 7, "and a week whatever it takes");
}

#[test]
fn a_file_damaged_where_its_slots_are_is_set_aside_and_what_waits_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(10, 1000, 0);
    counting.tally.write();
    // Closed, so its log is moved into it.
    counting.tally = Tally::in_memory();
    // It opens, since only the slots' own page is damaged: the next write finds it.
    let db = rusqlite::Connection::open(&file).unwrap();
    let page = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap() as usize;
    let (slots, size) = (page("SELECT rootpage FROM sqlite_schema WHERE name = 'slots'"), page("PRAGMA page_size"));
    drop(db);
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[(slots - 1) * size..slots * size].fill(7);
    std::fs::write(&file, bytes).unwrap();
    counting.tally = Tally::kept_in(&file);

    counting.carry(10, 300, 0);
    counting.tally.write();

    assert!(dir.path().join(UNREADABLE).exists());
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 300);
    counting.tally = Tally::kept_in(&file);
    counting.carry(10, 5, 0);
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 305);
}

#[test]
fn a_file_damaged_where_only_a_read_looks_is_set_aside_too() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-01-01T00:00:00Z[UTC]", Tally::kept_in(&file));
    counting.hours(100 * 24, 1000);
    counting.tally.write();
    counting.tally = Tally::in_memory();
    // The pages of the slots, but for the newest of each series, which the writes touch.
    let db = rusqlite::Connection::open(&file).unwrap();
    let size: usize = db.query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0)).unwrap() as usize;
    drop(db);
    let mut bytes = std::fs::read(&file).unwrap();
    let leaves = bytes.chunks_mut(size).filter(|page| page[0] == 0x0a);
    let damaged = leaves.skip(5).step_by(2).map(|page| page.fill(7)).count();
    assert!(damaged > 5, "{damaged}");
    std::fs::write(&file, bytes).unwrap();
    counting.tally = Tally::kept_in(&file);
    counting.carry(10, 300, 0);

    let year = counting.usage(UsagePeriod::Year, None, "UTC");

    assert!(dir.path().join(UNREADABLE).exists());
    assert!(year.total.received_bytes <= 300);
    counting.carry(10, 5, 0);
    assert!(received(&counting.history()) >= 5);
    assert!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes >= 5);
}

#[test]
fn a_file_that_cant_be_opened_now_is_left_alone_and_gone_on_in_once_it_can() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(10, 1000, 0);
    counting.tally.write();
    counting.tally = Tally::in_memory();
    // SQLite can't make its log.
    let in_the_way = dir.path().join(format!("{FILE}-wal"));
    std::fs::create_dir(&in_the_way).unwrap();
    for _ in 0..2 {
        counting.tally = Tally::kept_in(&file);
        counting.carry(10, 100, 0);
        assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total, counting.amount(), "in memory, since boot");
    }
    assert!(!dir.path().join(UNREADABLE).exists());

    std::fs::remove_dir(&in_the_way).unwrap();
    counting.tally.write();
    counting.carry(10, 30, 0);
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 1230);
    counting.tally = Tally::kept_in(&file);
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 1230, "in the file");
}

#[test]
fn a_forgotten_devices_usage_is_gone_for_good_once_it_is_heard_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(10, 5000, 50);
    counting.tally.write();
    counting.tally.start_anew(&[TABLET.to_string()]);
    // The power goes, with nothing written since.
    counting.tally = Tally::kept_in(&file);
    let tablet = Whose::Device { addresses: vec![TABLET.into()], first_seen: 0 };
    let now = Timestamp::from_millisecond(counting.clock.now).unwrap().to_zoned(TimeZone::UTC);
    let usage = counting.tally.usage(&tablet, UsagePeriod::Day, None, &now).unwrap();
    assert_eq!(usage.total, Amount::default());
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 5000, "the group keeps it");
}

#[test]
fn a_device_forgotten_while_the_file_cant_be_opened_is_gone_from_it_once_it_can() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(10, 5000, 50);
    counting.tally.write();
    counting.tally = Tally::in_memory();
    let in_the_way = dir.path().join(format!("{FILE}-wal"));
    std::fs::create_dir(&in_the_way).unwrap();
    counting.tally = Tally::kept_in(&file);
    counting.carry(10, 100, 0);
    counting.tally.start_anew(&[TABLET.to_string()]);
    std::fs::remove_dir(&in_the_way).unwrap();
    counting.tally.write();
    counting.carry(10, 30, 0);

    let tablet = Whose::Device { addresses: vec![TABLET.into()], first_seen: 0 };
    let now = Timestamp::from_millisecond(counting.clock.now).unwrap().to_zoned(TimeZone::UTC);
    let usage = counting.tally.usage(&tablet, UsagePeriod::Day, None, &now).unwrap();
    assert_eq!(usage.total.received_bytes, 130, "only what it carried since the file's last counters");
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 5130, "the group keeps it");
}

#[test]
fn a_file_a_newer_core_wrote_is_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let db = rusqlite::Connection::open(&file).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    let mut counting = Counting::from("2030-06-12T10:00:00Z[UTC]", Tally::kept_in(&file));
    counting.carry(10, 300, 0);
    assert_eq!(counting.usage(UsagePeriod::Day, None, "UTC").total.received_bytes, 300);
    assert!(dir.path().join(UNREADABLE).exists() && file.exists());
}

#[test]
fn a_day_has_23_or_25_hours_as_the_clocks_change() {
    // Berlin goes to summer time on 31 March 2030 at 2, and back on 27 October at 3.
    let mut counting = Counting::in_memory("2030-03-29T00:00:00+01:00[Europe/Berlin]");
    counting.hours(5 * 24, 1);
    let day = |counting: &mut Counting, day| counting.usage(UsagePeriod::Day, Some(day), "Europe/Berlin");
    let short = day(&mut counting, date(2030, 3, 31));
    assert_eq!((short.bars.len(), short.total.received_bytes), (23, 23));
    let hours: Vec<i8> = short.bars.iter().map(|bar| bar.from.0.hour()).collect();
    assert_eq!(hours[..4], [0, 1, 3, 4]);

    let mut counting = Counting::in_memory("2030-10-26T00:00:00+02:00[Europe/Berlin]");
    counting.hours(4 * 24, 1);
    let long = day(&mut counting, date(2030, 10, 27));
    assert_eq!((long.bars.len(), long.total.received_bytes), (25, 25));
    assert_eq!(long.before, Some(Amount { received_bytes: 24, sent_bytes: 0 }));
    let month = counting.usage(UsagePeriod::Month, None, "Europe/Berlin");
    assert_eq!(month.bars[26].parts[0].received_bytes, 25);
    let sunday = month.usual_week.by_weekday[6].unwrap();
    assert_eq!(sunday.total_bytes, 25);
}

#[test]
fn an_hour_belongs_to_the_local_hour_it_starts_in() {
    // Kolkata is five and a half hours ahead: 18:00 in UTC is half past eleven in the evening there.
    let mut counting = Counting::in_memory("2030-06-12T18:00:00Z[UTC]");
    counting.hours(1, 100);
    counting.hours(1, 7);
    let day = counting.usage(UsagePeriod::Day, None, "Asia/Kolkata");
    assert_eq!((day.from, day.total.received_bytes), (date(2030, 6, 13), 7));
    assert_eq!(day.bars[0].parts[0].received_bytes, 7);
}

#[test]
fn the_day_before_is_told_just_as_it_tells_itself_in_a_zone_half_an_hour_off() {
    let mut counting = Counting::in_memory("2030-06-12T00:00:00Z[UTC]");
    (1..=5 * 24).for_each(|hour| counting.carry(3600, hour * hour, hour));
    for zone in ["Asia/Kolkata", "America/St_Johns", "Asia/Kathmandu", "Europe/Berlin"] {
        let mut on = |day| counting.usage(UsagePeriod::Day, Some(day), zone);
        assert_eq!(on(date(2030, 6, 15)).before, Some(on(date(2030, 6, 14)).total), "{zone}");
    }
}

#[test]
fn the_period_before_is_told_up_to_the_same_point() {
    let mut counting = Counting::in_memory("2030-05-01T00:00:00Z[UTC]");
    // May: 1 an hour; June: until the 10th at half past noon.
    counting.hours(31 * 24, 1000);
    counting.hours(9 * 24 + 12, 500);
    counting.carry(1800, 250, 0);

    let month = counting.usage(UsagePeriod::Month, None, "UTC");
    assert!(month.so_far);
    assert_eq!(month.total.received_bytes, (9 * 24 + 12) * 500 + 250);
    assert_eq!(month.before.unwrap().received_bytes, (9 * 24 + 12) * 1000 + 500);

    let may = counting.usage(UsagePeriod::Month, Some(date(2030, 5, 20)), "UTC");
    assert_eq!((may.so_far, may.before), (false, None), "April wasn't counted");
    assert_eq!(may.total.received_bytes, 31 * 24 * 1000);
    let today = counting.usage(UsagePeriod::Day, None, "UTC");
    assert_eq!(today.before.unwrap().received_bytes, 12 * 500 + 250);
}

#[test]
fn a_month_longer_than_the_one_before_is_compared_with_all_of_it() {
    let mut counting = Counting::in_memory("2030-02-01T00:00:00Z[UTC]");
    counting.hours(28 * 24, 10);
    counting.hours(29 * 24 + 5, 1);
    assert_eq!(counting.usage(UsagePeriod::Month, None, "UTC").before.unwrap().received_bytes, 28 * 24 * 10);
}

#[test]
fn a_usual_week_is_the_medians_of_the_whole_hours_and_days_counted() {
    // From a Monday's half past midnight: four weeks, 20 to 21 on Mondays with a film, one of them huge.
    let mut counting = Counting::in_memory("2030-06-03T00:30:00Z[UTC]");
    counting.carry(1800, 9_999, 0);
    for week in 0..4u64 {
        for hour in 0..7 * 24 {
            if week == 0 && hour == 0 {
                continue;
            }
            if week == 3 && hour >= 3 * 24 {
                break;
            }
            let film = [4_000, 1_000_000, 2_000, 3_000][week as usize];
            counting.carry(3600, if hour == 20 { film } else { 0 }, if hour == 20 { 10 * week } else { 0 });
        }
    }

    // It is a Thursday at midnight, 27 June.
    let week = counting.usage(UsagePeriod::Month, None, "UTC").usual_week;

    let monday = week.hours[0][20].unwrap();
    assert_eq!(monday, UsualAmount { received_bytes: 3_500, sent_bytes: 15, total_bytes: 3_515 });
    assert_eq!(week.hours[0][0], Some(UsualAmount::default()), "the first Monday's half hour takes no part");
    assert_eq!(week.by_hour[20], Some(UsualAmount::default()), "most evenings have none");
    // The first Monday isn't whole: the median of three.
    assert_eq!(week.by_weekday[0].unwrap().received_bytes, 3_000);
    assert_eq!(week.by_weekday[3], Some(UsualAmount::default()));
    let first_week = counting.usage(UsagePeriod::Day, Some(date(2030, 7, 1)), "UTC").usual_week;
    assert_eq!((first_week.from, first_week.hours[0][20]), (date(2030, 7, 1), None), "a month to come");
}

#[test]
fn a_groups_own_since_is_its_first_hour() {
    let mut counting = Counting::in_memory("2030-06-01T00:00:00Z[UTC]");
    counting.hours(9 * 24, 10);
    counting.counters = DeviceCounters { group: "1".into(), received_bytes: 0, ..counting.counters.clone() };
    counting.hours(24, 7);
    counting.tally.write();
    let now = Timestamp::from_millisecond(counting.clock.now).unwrap().to_zoned(TimeZone::UTC);
    let mut usage = |group| counting.tally.usage(&Whose::Group(group), UsagePeriod::Month, None, &now).unwrap();
    let own = usage(GroupId::own(1));
    assert_eq!((own.counted_since, own.total.received_bytes), (Some(date(2030, 6, 10)), 24 * 7));
    assert_eq!(own.usual_week.by_hour[5].unwrap().received_bytes, 7, "not the median of nine days before it was made");
    assert_eq!(usage(GroupId::visitors()).counted_since, Some(date(2030, 5, 31)));
    assert_eq!(usage(GroupId::own(2)).counted_since, None);
}

/// Run by hand, in a release build: `cargo test --release -p wrenway-core --lib a_busy -- --ignored
/// --nocapture`.
#[test]
#[ignore = "a measurement"]
fn a_busy_homes_year_is_told_quickly() {
    let dir = tempfile::tempdir().unwrap();
    let mut tally = Tally::kept_in(&dir.path().join(FILE));
    let mut clock = Clock { now: 1_893_456_000_000, since_boot: 0 };
    let groups = ["home", "visitors", "untrusted", "1", "2"];
    for hour in 1..=365 * 24u64 {
        clock.now += 3_600_000;
        clock.since_boot += 3_600_000;
        let devices: Vec<DeviceCounters> = (0..60u64)
            .map(|n| DeviceCounters {
                hardware_address: format!("02:00:00:00:00:{n:02x}"),
                group: groups[n as usize % 5].into(),
                sent_bytes: hour * 1000 * (n + 1),
                received_bytes: hour * 1_000_000 * (n + 1),
            })
            .collect();
        tally.told(clock, "");
        tally.count(clock, &devices, &[], &BTreeMap::new(), None);
        if hour % 24 == 0 {
            tally.write();
        }
    }
    let home = Whose::Home { groups: groups.map(|g| GroupId(g.into())).to_vec() };
    let now = Timestamp::from_millisecond(clock.now).unwrap().to_zoned(TimeZone::get("Europe/Berlin").unwrap());
    let started = std::time::Instant::now();
    let year = tally.usage(&home, UsagePeriod::Year, Some(date(2030, 5, 1)), &now).unwrap();
    println!("a year: {:?}, {} bytes", started.elapsed(), year.total.received_bytes);
    let started = std::time::Instant::now();
    let history = tally.history(&home, clock.now).unwrap();
    println!("a history: {:?}, {} slices", started.elapsed(), history.starts.len());
    let size = std::fs::metadata(dir.path().join(FILE)).unwrap().len();
    println!("the file: {} MB", size / 1_000_000);
}
