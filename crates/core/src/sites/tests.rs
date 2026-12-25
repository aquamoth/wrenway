use jiff::Zoned;

use super::*;

const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:02";

/// Noon on a Wednesday, `minutes` later.
fn noon(minutes: i64) -> Zoned {
    let noon: Zoned = "2030-06-12T12:00:00+12:00[Pacific/Auckland]".parse().unwrap();
    noon + minutes.minutes()
}

fn on(day: &str) -> Date {
    day.parse().unwrap()
}

fn carried(address: &str, group: &str, server: &str, received_bytes: u64) -> ServerCounters {
    ServerCounters {
        hardware_address: address.into(),
        group: group.into(),
        server: server.into(),
        sent_bytes: 0,
        received_bytes,
    }
}

/// What the tablet, in group 1, carried from each server.
fn tablet(servers: &[(&str, u64)]) -> Vec<ServerCounters> {
    servers.iter().map(|(server, bytes)| carried(TABLET, "1", server, *bytes)).collect()
}

fn group(id: &str) -> Whose {
    Whose::Group(id.into())
}

/// The minutes and the bytes of each site `whose` devices used on the day of [`noon`], and those of the rest.
fn told(kept: &mut Kept, whose: &Whose) -> (Vec<(String, u32, u64)>, u64) {
    let Told { sites, other, .. } = kept.told(whose, on("2030-06-12"), on("2030-06-13")).unwrap();
    let sites = sites.into_iter().map(|(id, site)| (id, site.used.minutes, total(site.used.amount))).collect();
    (sites, total(other))
}

fn site(id: &str, minutes: u32, bytes: u64) -> (String, u32, u64) {
    (id.into(), minutes, bytes)
}

#[test]
fn a_site_is_used_in_a_minute_it_carried_a_hundred_kilobytes_in_and_a_tenth_of_everything() {
    let mut kept = Kept::default();

    kept.count(&noon(0), &tablet(&[("www.example.com", 100_000), ("www.example.org", 99_999)]));
    kept.count(&noon(1), &tablet(&[("a.example.net", 9_000_000), ("b.example.net", 1), ("www.example.info", 999_999)]));

    let (sites, other) = told(&mut kept, &group("1"));
    assert_eq!(sites, [site("example.com", 1, 100_000), site("example.net", 1, 9_000_001)]);
    assert_eq!(other, 99_999 + 999_999);
}

#[test]
fn a_services_domains_count_as_one_and_each_ones_bytes_are_told() {
    let mut kept = Kept::default();

    kept.count(
        &noon(0),
        &tablet(&[("rr1.googlevideo.com", 60_000), ("rr2.googlevideo.com", 20_000), ("i.ytimg.com", 20_000)]),
    );

    let told = kept.told(&group("1"), on("2030-06-12"), on("2030-06-13")).unwrap();
    let youtube = &told.sites["youtube"];
    assert_eq!(youtube.used.minutes, 1);
    let domains: Vec<_> = youtube.domains.iter().map(|(domain, amount)| (domain.as_str(), total(*amount))).collect();
    assert_eq!(domains, [("googlevideo.com", 80_000), ("ytimg.com", 20_000)]);
    assert_eq!(told.other, Amount::default());
}

#[test]
fn a_pause_of_five_minutes_at_most_is_part_of_the_visit() {
    let mut kept = Kept::default();
    let music = tablet(&[("music.example.com", 500_000)]);

    for minute in [0, 6, 13] {
        kept.count(&noon(minute), &music);
        // Read again within the same minute.
        kept.count(&noon(minute), &music);
        kept.count(&noon(minute + 1), &[]);
    }

    let (sites, _) = told(&mut kept, &group("1"));
    assert_eq!(sites, [site("example.com", 8, 3_000_000)], "minutes 0 to 6, and minute 13");
}

#[test]
fn what_a_site_carries_is_told_of_it_from_its_first_minute_of_the_day_on() {
    let mut kept = Kept::default();
    let (little, much) = (tablet(&[("www.example.com", 1_000)]), tablet(&[("www.example.com", 200_000)]));

    for (minute, what) in [(0, &little), (1, &much), (30, &little), (24 * 60, &little)] {
        kept.count(&noon(minute), what);
    }

    let both = kept.told(&group("1"), on("2030-06-12"), on("2030-06-14")).unwrap();
    assert_eq!(told(&mut kept, &group("1")), (vec![site("example.com", 1, 201_000)], 1_000));
    assert_eq!(total(both.other), 2_000, "the next day it starts over");
}

#[test]
fn a_device_is_told_in_every_group_and_a_group_of_what_was_done_in_it() {
    let mut kept = Kept::default();
    kept.count(
        &noon(0),
        &[
            carried(TABLET, "1", "www.example.com", 200_000),
            carried(PHONE, "1", "www.example.com", 300_000),
            carried(&PHONE.to_uppercase(), "2", "www.example.org", 400_000),
        ],
    );

    assert_eq!(told(&mut kept, &group("1")).0, [site("example.com", 2, 500_000)]);
    assert_eq!(told(&mut kept, &group("2")).0, [site("example.org", 1, 400_000)]);
    let phone = Whose::Addresses(vec![PHONE.into()]);
    assert_eq!(told(&mut kept, &phone).0, [site("example.com", 1, 300_000), site("example.org", 1, 400_000)]);
}

#[test]
fn a_core_that_starts_goes_on_with_the_day() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut kept = Kept::at(&file);
    assert_eq!(told(&mut kept, &group("1")), (vec![], 0));
    assert!(!file.exists(), "nothing makes a file of nothing");
    kept.count(&noon(0), &tablet(&[("www.example.com", 200_000)]));
    kept.write().unwrap();
    drop(kept);

    let mut kept = Kept::at(&file);
    kept.count(&noon(9), &tablet(&[("www.example.com", 5_000)]));

    assert_eq!(told(&mut kept, &group("1")), (vec![site("example.com", 1, 205_000)], 0));
}

/// Every day kept of group 1, whatever the year.
fn days(kept: &mut Kept) -> Vec<String> {
    kept.write().unwrap();
    let read = |db: &Connection| {
        let mut days = db.prepare("SELECT DISTINCT day FROM used ORDER BY day")?;
        days.query_map([], |r| r.get(0))?.collect()
    };
    kept.reading(read).unwrap().unwrap()
}

#[test]
fn a_day_is_kept_for_a_year_whether_anything_is_counted_or_not() {
    let mut kept = Kept::default();
    let start = Instant::now();
    kept.count(&noon(0), &tablet(&[("www.example.com", 200_000)]));
    kept.count(&noon(24 * 60), &tablet(&[("www.example.com", 200_000)]));

    kept.let_go(on("2031-06-12"), start).unwrap();
    kept.let_go(on("2031-06-12"), start + SURE_AFTER).unwrap();
    assert_eq!(days(&mut kept), ["2030-06-12", "2030-06-13"]);

    kept.let_go(on("2031-06-13"), start + SURE_AFTER).unwrap();
    kept.let_go(on("2031-06-13"), start + 2 * SURE_AFTER).unwrap();
    assert_eq!(days(&mut kept), ["2030-06-13"]);
}

#[test]
fn a_clock_that_is_years_ahead_for_a_while_takes_nothing_and_what_it_counted_goes() {
    let mut kept = Kept::default();
    let start = Instant::now();
    let site = tablet(&[("www.example.com", 200_000)]);
    kept.count(&noon(0), &site);

    kept.count(&(noon(0) + 50.years()), &site);
    kept.let_go(on("2080-06-12"), start).unwrap();
    kept.let_go(on("2080-06-12"), start + SURE_AFTER / 2).unwrap();
    kept.let_go(on("2030-06-12"), start + SURE_AFTER).unwrap();
    assert_eq!(days(&mut kept), ["2030-06-12", "2080-06-12"]);

    kept.let_go(on("2030-06-12"), start + 2 * SURE_AFTER).unwrap();
    assert_eq!(days(&mut kept), ["2030-06-12"]);
}

#[test]
fn what_is_erased_is_nowhere_in_the_files_and_the_rest_stays() {
    let dir = tempfile::tempdir().unwrap();
    let mut kept = Kept::at(&dir.path().join(FILE));
    let on_disk = |name: &str| {
        let files = std::fs::read_dir(dir.path()).unwrap().map(|file| std::fs::read(file.unwrap().path()).unwrap());
        files.into_iter().any(|bytes| bytes.windows(name.len()).any(|part| part == name.as_bytes()))
    };
    let both = [carried(TABLET, "1", "erased.example", 200_000), carried(PHONE, "2", "stays.example", 200_000)];
    kept.count(&noon(0), &both);
    kept.write().unwrap();
    assert!(on_disk("erased.example") && on_disk("stays.example"));
    kept.count(&noon(1), &both);

    kept.erase(&Whose::Addresses(vec![TABLET.into()])).unwrap();

    assert_eq!(told(&mut kept, &group("1")), (vec![], 0));
    assert_eq!(told(&mut kept, &group("2")).0, [site("stays.example", 2, 400_000)]);
    assert!(!on_disk("erased.example") && on_disk("stays.example"));
}

#[test]
fn a_damaged_file_is_deleted_and_a_new_one_goes_on_with_what_waited() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    std::fs::write(&file, "this is no database, but it is long enough to look like one".repeat(20)).unwrap();
    let mut kept = Kept::at(&file);

    kept.count(&noon(0), &tablet(&[("www.example.com", 200_000)]));

    assert_eq!(told(&mut kept, &group("1")).0, [site("example.com", 1, 200_000)]);
    assert!(!files().any(|name| name.contains(own_file::UNREADABLE) && dir.path().join(name).exists()));
}

#[test]
fn a_forgotten_devices_rows_that_cant_be_erased_now_are_erased_before_anything_is_told_or_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(FILE);
    let mut kept = Kept::at(&file);
    kept.count(&noon(0), &tablet(&[("www.example.com", 200_000)]));
    kept.write().unwrap();
    let another = Connection::open(&file).unwrap();
    another.execute_batch("BEGIN IMMEDIATE").unwrap();
    kept.db.as_ref().unwrap().busy_timeout(Duration::ZERO).unwrap();

    kept.forget(vec![TABLET.into()]).unwrap_err();
    kept.told(&group("1"), on("2030-06-12"), on("2030-06-13")).unwrap_err();
    another.execute_batch("ROLLBACK").unwrap();

    assert_eq!(told(&mut kept, &group("1")), (vec![], 0));
}
