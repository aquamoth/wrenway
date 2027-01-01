//! What everything sent to and received from the internet, over time (#386, `…/traffic` and the live
//! topics `traffic` and `port_traffic`) and by the day, month and year (#387, `…/usage`).
//!
//! The mock HAL's clock stands still, so nothing is counted until a test moves it: [`carry`] says what
//! each device's counters are and moves the clock on, and answers once the core counted it.

use std::{collections::BTreeMap, path::Path, time::Duration};

use jiff::{SignedDuration, Timestamp, ToSpan};
use serde_json::{Value, json};
use wrenway_core::{
    configuration,
    factory_reset::Files,
    usage::{FILE, UNREADABLE},
};
use wrenway_hal::{DeviceCounters, mock::Call};

use crate::support::{PASSWORD, TestCore, eventually};

pub(crate) const TABLET: &str = "02:00:00:00:00:01";
const LAPTOP: &str = "02:00:00:00:00:02";
const SWITCH: &str = "02:00:00:00:00:21";

/// A Wednesday, an hour after the box booted: when each test's counting has begun.
const START: &str = "2030-06-12T10:00:00Z";

/// A device's counters in a group: its hardware address, the group, and the bytes it received and sent
/// since the box booted.
type Counters<'a> = (&'a str, &'a str, u64, u64);

/// The test's hand on the box's clock and counters.
pub(crate) struct Box {
    now: Timestamp,
    since_boot: SignedDuration,
}

impl Box {
    /// The counting has begun at [`START`], the counters as `counters` says.
    async fn started(core: &TestCore, counters: &[Counters<'_>]) -> Box {
        let mut the_box = Box { now: START.parse().unwrap(), since_boot: SignedDuration::from_secs(3601) };
        the_box.now -= 10.seconds();
        the_box.carry(core, 10, counters).await;
        the_box
    }

    /// The clock of another box, an hour after [`START`].
    pub(crate) fn later() -> Box {
        Box { now: START.parse::<Timestamp>().unwrap() + 1.hour(), since_boot: SignedDuration::from_secs(60) }
    }

    /// `seconds` go by, after which the counters are `counters`, and the core has counted it.
    pub(crate) async fn carry(&mut self, core: &TestCore, seconds: i64, counters: &[Counters<'_>]) {
        self.now += seconds.seconds();
        self.since_boot += SignedDuration::from_secs(seconds);
        let told = |(address, group, received_bytes, sent_bytes): &Counters| DeviceCounters {
            hardware_address: address.to_string(),
            group: group.to_string(),
            sent_bytes: *sent_bytes,
            received_bytes: *received_bytes,
        };
        core.mock.set_device_counters(counters.iter().map(told).collect());
        core.mock.set_time(self.now);
        // The time since the box booted last: until it moves, the core reads no counters.
        let before = core.mock.calls().len();
        core.mock.set_since_boot(self.since_boot);
        assert_eq!(core.post("/api/v1/traffic/watch", json!({})).await.0, 204);
        eventually("the core to count it", || {
            let calls = core.mock.calls();
            let read = calls[before..].iter().position(|call| *call == Call::DeviceCounters);
            // And read the clock again: it is done with that reading.
            read.is_some_and(|at| calls[before + at..].contains(&Call::Now))
        })
        .await;
    }
}

fn path(device: &Value) -> String {
    format!("/api/v1/devices/{}", device["id"].as_str().unwrap())
}

/// An activated appliance with the tablet in Home and the laptop in Visitors, counting since
/// [`START`]. Gives their paths.
async fn a_household() -> (TestCore, Box, String, String) {
    let core = TestCore::activated().await;
    let the_box = Box::started(&core, &[]).await;
    let (tablet, laptop) = a_tablet_and_a_laptop(&core).await;
    (core, the_box, tablet, laptop)
}

async fn a_tablet_and_a_laptop(core: &TestCore) -> (String, String) {
    let mut paths = Vec::new();
    for (address, name, ip_address, group) in
        [(TABLET, "tablet", "192.0.2.10", "home"), (LAPTOP, "laptop", "192.0.2.11", "visitors")]
    {
        let path = path(&core.report_lease_at(address, name, ip_address).await);
        assert_eq!(core.patch(&path, json!({ "spec": { "group": group } })).await.0, 200);
        paths.push(path);
    }
    let laptop = paths.pop().unwrap();
    (paths.pop().unwrap(), laptop)
}

async fn answered(core: &TestCore, path: &str) -> Value {
    let (status, answer) = core.get(path).await;
    assert_eq!(status, 200, "{path}: {answer}");
    answer
}

/// The bytes received and sent in all of a history's slices, by each series' group.
fn sums(history: &Value) -> BTreeMap<String, (u64, u64)> {
    let sum = |list: &Value| list.as_array().unwrap().iter().map(|bytes| bytes.as_u64().unwrap()).sum::<u64>();
    let series = history["series"].as_array().unwrap().iter();
    let group = |s: &Value| s["group"].as_str().unwrap_or("none").to_string();
    series.map(|s| (group(s), (sum(&s["received_bytes"]), sum(&s["sent_bytes"])))).collect()
}

async fn sums_of(core: &TestCore, path: &str) -> BTreeMap<String, (u64, u64)> {
    let history = answered(core, &format!("{path}/traffic")).await;
    in_order(&history);
    sums(&history)
}

/// Every slice starts no earlier than the one before ended, and every list is as long as the slices.
fn in_order(history: &Value) {
    let numbers = |list: &Value| list.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect::<Vec<_>>();
    let (starts, seconds) = (numbers(&history["starts"]), numbers(&history["seconds"]));
    assert_eq!(starts.len(), seconds.len());
    for n in 1..starts.len() {
        assert!(starts[n - 1] + seconds[n - 1] <= starts[n] + 0.001, "slices {} and {n} overlap: {history}", n - 1);
    }
    for series in history["series"].as_array().unwrap() {
        for list in ["received_bytes", "sent_bytes", "peak_received_bps", "peak_sent_bps"] {
            assert_eq!(series[list].as_array().unwrap().len(), starts.len(), "{list}");
        }
    }
}

fn total(usage: &Value) -> (u64, u64) {
    (usage["total"]["received_bytes"].as_u64().unwrap(), usage["total"]["sent_bytes"].as_u64().unwrap())
}

/// The total of `path`'s usage today.
pub(crate) async fn used(core: &TestCore, path: &str) -> (u64, u64) {
    total(&answered(core, &format!("{path}/usage?period=day")).await)
}

fn one(received: u64, sent: u64) -> BTreeMap<String, (u64, u64)> {
    BTreeMap::from([("none".to_string(), (received, sent))])
}

#[tokio::test]
async fn a_reading_tells_what_each_device_and_group_carried_and_the_histories_go_on_from_it() {
    let (core, mut the_box, tablet, laptop) = a_household().await;
    let mut live = core.live().await;
    live.subscribe("traffic").await;
    assert_eq!(live.next().await["kind"], "snapshot");

    the_box.carry(&core, 10, &[(TABLET, "home", 1_250_000, 5_000), (LAPTOP, "visitors", 300, 0)]).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_250_000, 6_000), (LAPTOP, "visitors", 1_300, 7)]).await;

    let first = live.next().await;
    assert_eq!((first["topic"].as_str(), first["kind"].as_str()), (Some("traffic"), Some("snapshot")));
    let [reading] = first["items"].as_array().unwrap().as_slice() else { panic!("one item: {first}") };
    let start: Timestamp = START.parse().unwrap();
    assert_eq!(reading["at"].as_f64(), Some(start.as_second() as f64 + 10.0));
    assert_eq!(reading["seconds"], 10.0);
    assert_eq!(
        reading["groups"],
        json!([
            { "group": "home", "received_bytes": 1_250_000, "sent_bytes": 5_000 },
            { "group": "visitors", "received_bytes": 300, "sent_bytes": 0 }
        ])
    );
    let id = |path: &str| path.rsplit('/').next().unwrap().to_string();
    assert_eq!(
        reading["devices"],
        json!([
            { "device": id(&tablet), "received_bytes": 1_250_000, "sent_bytes": 5_000 },
            { "device": id(&laptop), "received_bytes": 300, "sent_bytes": 0 }
        ])
    );
    let second = live.next().await;
    assert_eq!(second["items"][0]["groups"][0], json!({ "group": "home", "received_bytes": 0, "sent_bytes": 1_000 }));

    let home = answered(&core, "/api/v1/traffic").await;
    in_order(&home);
    let groups: Vec<&Value> = home["series"].as_array().unwrap().iter().map(|s| &s["group"]).collect();
    assert_eq!(groups, [&json!("home"), &json!("visitors")], "in the order they are offered");
    let expected = BTreeMap::from([("home".into(), (1_250_000, 6_000)), ("visitors".into(), (1_300, 7))]);
    assert_eq!(sums(&home), expected);
    let slices = home["starts"].as_array().unwrap().len();
    assert_eq!(home["starts"][slices - 2].as_f64(), Some(start.as_second() as f64), "the readings themselves, last");
    assert_eq!(home["series"][0]["peak_received_bps"][slices - 2], 1_000_000);
    assert!(home["now"].as_f64().unwrap() >= start.as_second() as f64 + 20.0);
    assert_eq!(sums_of(&core, &tablet).await, one(1_250_000, 6_000));
    assert_eq!(sums_of(&core, &laptop).await, one(1_300, 7));
    assert_eq!(sums_of(&core, "/api/v1/groups/home").await, one(1_250_000, 6_000));
    assert_eq!(sums_of(&core, "/api/v1/groups/untrusted").await, one(0, 0), "one series, even when it is all naught");
}

#[tokio::test]
async fn a_page_that_watches_has_the_counters_read_often_for_as_long_as_it_says_so() {
    let core = TestCore::activated().await;
    let reads = || core.mock.calls().iter().filter(|call| **call == Call::Now).count();
    let before = reads();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(reads(), before, "every 10 seconds while nobody watches");

    assert_eq!(core.post("/api/v1/traffic/watch", json!({})).await.0, 204);
    eventually("it is read at once, and again and again", || reads() > before + 5).await;

    let appliance = TestCore::activated().await;
    let reads = || appliance.mock.calls().iter().filter(|call| **call == Call::Now).count();
    let before = reads();
    assert_eq!(appliance.post("/api/v1/infrastructure/appliance/watch", json!({})).await.0, 204);
    eventually("one that shows the appliance's ports too", || reads() > before + 5).await;
}

#[tokio::test]
async fn the_usage_of_a_day_has_its_hours_by_group_its_highest_speed_and_the_day_before() {
    let (core, mut the_box, tablet, _) = a_household().await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_250_000, 5_000)]).await;
    // A day later, a quarter past ten: nothing meanwhile.
    the_box.carry(&core, 86_400 + 15 * 60 - 20, &[(TABLET, "home", 1_250_000, 5_000)]).await;
    the_box
        .carry(&core, 10, &[(TABLET, "home", 1_250_000 + 2_500_000, 5_000), (LAPTOP, "visitors", 1_250_000, 0)])
        .await;

    let day = answered(&core, "/api/v1/usage?period=day").await;

    assert_eq!((day["from"].as_str(), day["until"].as_str()), (Some("2030-06-13"), Some("2030-06-14")));
    assert_eq!((day["so_far"].as_bool(), day["counted_since"].as_str()), (Some(true), Some("2030-06-12")));
    assert_eq!(total(&day), (3_750_000, 0));
    assert_eq!(day["before"], Value::Null, "the counting began during the day before");
    let bars = day["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 11, "the hours that have started");
    assert_eq!(
        bars[10],
        json!({
            "from": "2030-06-13T10:00:00+00:00",
            "until": "2030-06-13T11:00:00+00:00",
            "parts": [
                { "group": "home", "received_bytes": 2_500_000, "sent_bytes": 0 },
                { "group": "visitors", "received_bytes": 1_250_000, "sent_bytes": 0 }
            ],
            "peak_received_bps": 3_000_000,
            "peak_sent_bps": 0
        })
    );
    assert_eq!(bars[9]["parts"], json!([]));
    let week = &day["usual_week"];
    assert_eq!((week["from"].as_str(), week["until"].as_str()), (Some("2030-06-01"), Some("2030-07-01")));
    assert_eq!(week["hours"][2][10]["received_bytes"], 1_250_000, "Wednesday at 10");
    assert_eq!(week["hours"][3][9], json!({ "received_bytes": 0, "sent_bytes": 0, "total_bytes": 0 }));
    assert_eq!(week["hours"][3][10], Value::Null, "Thursday at 10 isn't over");
    assert_eq!(week["by_weekday"], json!([null, null, null, null, null, null, null]), "no whole day yet");

    let yesterday = answered(&core, "/api/v1/usage?period=day&date=2030-06-12").await;
    assert_eq!((total(&yesterday), yesterday["so_far"].as_bool()), ((1_250_000, 5_000), Some(false)));
    let month = answered(&core, &format!("{tablet}/usage?period=month")).await;
    assert_eq!(total(&month), (3_750_000, 5_000));
    assert_eq!(month["bars"].as_array().unwrap().len(), 13);
    let part = json!([{ "group": null, "received_bytes": 2_500_000, "sent_bytes": 0 }]);
    assert_eq!(month["bars"][12]["parts"], part);
    let year = answered(&core, "/api/v1/groups/visitors/usage?period=year").await;
    assert_eq!((total(&year), year["bars"].as_array().unwrap().len()), ((1_250_000, 0), 6));
}

#[tokio::test]
async fn a_period_before_the_counting_and_one_to_come_are_empty_and_no_error() {
    let (core, mut the_box, ..) = a_household().await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 0)]).await;
    for date in ["2024-02-01", "2031-01-01", "-000100-01-01", "9999-12-31"] {
        for period in ["day", "month", "year"] {
            let usage = answered(&core, &format!("/api/v1/usage?period={period}&date={date}")).await;
            assert_eq!((total(&usage), usage["so_far"].as_bool()), ((0, 0), Some(false)), "{date} {period}");
        }
    }
    assert_eq!(core.get("/api/v1/usage?period=week").await.0, 400);
    assert_eq!(core.get("/api/v1/usage?period=day&date=today").await.0, 400);
    assert_eq!(core.get("/api/v1/usage").await.0, 400);
}

#[tokio::test]
async fn what_is_not_there_has_no_traffic_and_no_usage() {
    let core = TestCore::activated().await;
    for (of, code) in
        [("devices/99", "no_such_device"), ("groups/99", "no_such_group"), ("groups/setup", "no_such_group")]
    {
        for what in ["traffic", "usage?period=day"] {
            let (status, refusal) = core.get(&format!("/api/v1/{of}/{what}")).await;
            assert_eq!((status, refusal["code"].as_str()), (404, Some(code)), "{of} {what}");
        }
    }
    let port = core.get("/api/v1/infrastructure/appliance/ports/9/traffic").await;
    assert_eq!((port.0, port.1["code"].as_str()), (404, Some("no_such_port")));
    let item = core.get("/api/v1/infrastructure/99/ports/1/traffic").await;
    assert_eq!((item.0, item.1["code"].as_str()), (404, Some("no_such_infrastructure")));
}

#[tokio::test]
async fn a_device_that_moves_keeps_what_it_used_and_so_does_the_group_it_left() {
    let (core, mut the_box, tablet, _) = a_household().await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;
    assert_eq!(core.patch(&tablet, json!({ "spec": { "group": "visitors" } })).await.0, 200);
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10), (TABLET, "visitors", 500, 5)]).await;

    assert_eq!(sums_of(&core, &tablet).await, one(1_500, 15));
    assert_eq!(used(&core, &tablet).await, (1_500, 15));
    assert_eq!(used(&core, "/api/v1/groups/home").await, (1_000, 10));
    assert_eq!(used(&core, "/api/v1/groups/visitors").await, (500, 5));
    assert_eq!(used(&core, "/api/v1").await, (1_500, 15));
}

#[tokio::test]
async fn a_forgotten_device_heard_again_starts_anew_and_the_home_keeps_what_it_used() {
    let (core, mut the_box, tablet, _) = a_household().await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;
    assert_eq!(used(&core, &tablet).await, (1_000, 10));

    assert_eq!(core.delete(&tablet).await.0, 204);
    assert_eq!(core.get(&format!("{tablet}/usage?period=day")).await.0, 404);
    core.report_lease_at(TABLET, "tablet", "192.0.2.10").await;
    assert_eq!(used(&core, &tablet).await, (0, 0));
    assert_eq!(sums_of(&core, &tablet).await, one(0, 0));
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10), (TABLET, "untrusted", 30, 3)]).await;

    assert_eq!(sums_of(&core, &tablet).await, one(30, 3));
    assert_eq!(used(&core, &tablet).await, (30, 3));
    assert_eq!(used(&core, "/api/v1/groups/home").await, (1_000, 10));
    assert_eq!(used(&core, "/api/v1").await, (1_030, 13));
}

#[tokio::test]
async fn a_deleted_group_is_told_as_none_and_the_switches_as_the_infrastructure() {
    let (core, mut the_box, tablet, _) = a_household().await;
    let (status, own) = core.post("/api/v1/groups", json!({ "spec": { "name": "Workshop" } })).await;
    assert_eq!(status, 201, "{own}");
    let group = own["id"].as_str().unwrap();
    let own = format!("/api/v1/groups/{group}");
    assert_eq!(core.patch(&tablet, json!({ "spec": { "group": group } })).await.0, 200);
    the_box.carry(&core, 10, &[(TABLET, group, 1_000, 10), (SWITCH, "infrastructure", 70, 7)]).await;
    let traffic = sums(&answered(&core, "/api/v1/traffic").await);
    assert_eq!(traffic, BTreeMap::from([(group.to_string(), (1_000, 10)), ("infrastructure".into(), (70, 7))]));
    assert_eq!(used(&core, &own).await, (1_000, 10));
    let mut live = core.live().await;
    live.subscribe("traffic").await;
    live.next().await;

    assert_eq!(core.patch(&tablet, json!({ "spec": { "group": "home" } })).await.0, 200);
    assert_eq!(core.delete(&own).await.0, 204);

    assert_eq!(core.get(&format!("{own}/usage?period=day")).await.0, 404);
    let day = answered(&core, "/api/v1/usage?period=day").await;
    let parts = day["bars"][10]["parts"].as_array().unwrap();
    assert_eq!(
        parts.as_slice(),
        [
            json!({ "group": "infrastructure", "received_bytes": 70, "sent_bytes": 7 }),
            json!({ "group": null, "received_bytes": 1_000, "sent_bytes": 10 })
        ]
    );
    assert_eq!(used(&core, &tablet).await, (1_000, 10), "the device has what it used there");
    the_box.carry(&core, 10, &[(SWITCH, "infrastructure", 75, 7)]).await;
    let reading = live.next().await["items"][0].clone();
    assert_eq!(reading["groups"], json!([{ "group": "infrastructure", "received_bytes": 5, "sent_bytes": 0 }]));
    assert_eq!(reading["devices"], json!([]), "a switch is no device");
    assert_eq!(used(&core, "/api/v1/groups/infrastructure").await, (75, 7));
}

#[tokio::test]
async fn a_machine_with_two_addresses_is_one_device_summed_and_apart_again_once_split() {
    let (core, mut the_box, tablet, laptop) = a_household().await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10), (LAPTOP, "visitors", 200, 2)]).await;
    let (tablet_id, laptop_id) = (tablet.rsplit('/').next().unwrap(), laptop.rsplit('/').next().unwrap());
    assert_eq!(core.post(&format!("{tablet}/merge"), json!({ "with": laptop_id })).await.0, 200);
    let mut live = core.live().await;
    live.subscribe("traffic").await;
    live.next().await;

    the_box
        .carry(&core, 10, &[(TABLET, "home", 1_100, 10), (LAPTOP, "visitors", 200, 2), (LAPTOP, "home", 50, 5)])
        .await;

    let reading = live.next().await["items"][0].clone();
    assert_eq!(reading["devices"], json!([{ "device": tablet_id, "received_bytes": 150, "sent_bytes": 5 }]));
    assert_eq!(used(&core, &tablet).await, (1_350, 17));
    assert_eq!(sums_of(&core, &tablet).await, one(1_350, 17));
    assert_eq!(core.get(&format!("{laptop}/traffic")).await.0, 404);
    assert_eq!(core.post(&format!("{tablet}/split"), json!({ "hardware_address": LAPTOP })).await.0, 201);
    assert_eq!(used(&core, &tablet).await, (1_100, 10));
    assert_eq!(used(&core, &laptop).await, (250, 7));
}

#[tokio::test]
async fn the_appliances_ports_are_counted_too_and_have_a_history() {
    let core = TestCore::activated().await;
    let mut the_box = Box::started(&core, &[]).await;
    let mut live = core.live().await;
    live.subscribe("port_traffic").await;
    assert_eq!(live.next().await["kind"], "snapshot");
    core.mock.set_traffic(2, 80_000_000, 8_000_000);
    tokio::time::sleep(Duration::from_millis(50)).await;

    the_box.carry(&core, 10, &[]).await;

    let heard = live.next().await;
    assert_eq!((heard["kind"].as_str(), heard["item"]["id"].as_str()), (Some("changed"), Some("appliance")));
    let ports = heard["item"]["ports"].as_array().unwrap();
    assert_eq!(ports.len(), 4);
    assert_eq!(ports[0], json!({ "port": 1, "received_bytes": 0, "sent_bytes": 0 }));
    let carried = (ports[1]["received_bytes"].as_u64().unwrap(), ports[1]["sent_bytes"].as_u64().unwrap());
    assert!(carried.0 >= 500_000 && carried.1 >= 50_000, "{heard}");
    assert_eq!(sums_of(&core, "/api/v1/infrastructure/appliance/ports/2").await, one(carried.0, carried.1));
    assert_eq!(sums_of(&core, "/api/v1/infrastructure/appliance/ports/1").await, one(0, 0));
    assert_eq!(used(&core, "/api/v1").await, (0, 0), "a port isn't the internet");
    let (_, wan) = core.get("/api/v1/wans/1/usage?period=day").await;
    assert_eq!(wan["lines"], json!([]), "nor the cable's");

    // The internet cable goes into it.
    let (status, wan) = core.patch("/api/v1/wans/1", json!({ "spec": { "port": 2 } })).await;
    assert_eq!(status, 200, "{wan}");
    the_box.carry(&core, 10, &[]).await;
    let through = |wan: &Value| wan["lines"][0]["usage"]["total"]["received_bytes"].as_u64() > Some(0);
    let wan = core.get_until("/api/v1/wans/1/usage?period=day", through).await;
    assert_eq!((&wan["lines"][0]["id"], &wan["lines"][0]["name"]), (&json!("cable"), &Value::Null));
}

/// A household whose store and usage are files in `dir`, as [`a_household`].
pub(crate) async fn a_household_on(dir: &Path) -> (TestCore, Box, String, String) {
    let mut core = TestCore::start_on(&dir.join("store.sqlite")).await;
    assert_eq!(core.client.save_password(PASSWORD).await.0, 201);
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    let the_box = Box::started(&core, &[]).await;
    let (tablet, laptop) = a_tablet_and_a_laptop(&core).await;
    (core, the_box, tablet, laptop)
}

/// The core started again on the files in `dir`, on `the_box` as it is.
pub(crate) async fn started_again(dir: &Path, the_box: &Box) -> TestCore {
    let mut core = TestCore::start_on_with(&dir.join("store.sqlite"), |hal| {
        hal.set_time(the_box.now);
        hal.set_since_boot(the_box.since_boot);
    })
    .await;
    assert_eq!(core.client.sign_in(PASSWORD).await.0, 204);
    core
}

#[tokio::test]
async fn a_core_started_again_goes_on_to_the_byte_and_a_box_started_again_counts_from_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (core, mut the_box, tablet, _) = a_household_on(dir.path()).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000_003, 17)]).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000_103, 18)]).await;
    core.stop();

    // The core was away for a minute, while the tablet went on.
    let core = started_again(dir.path(), &the_box).await;
    the_box.carry(&core, 60, &[(TABLET, "home", 1_000_203, 18)]).await;
    assert_eq!(used(&core, &tablet).await, (1_000_203, 18));
    assert_eq!(used(&core, "/api/v1").await, (1_000_203, 18));
    assert_eq!(sums_of(&core, "/api/v1").await, BTreeMap::from([("home".into(), (1_000_203, 18))]));
    core.stop();

    // The box restarted: its counters started from nothing, and rose past where they were.
    the_box.now += 300.seconds();
    the_box.since_boot = SignedDuration::from_secs(110);
    let core = started_again(dir.path(), &the_box).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 2_000_000, 1)]).await;
    assert_eq!(used(&core, &tablet).await, (3_000_203, 19));
    let day = answered(&core, "/api/v1/usage?period=day").await;
    assert_eq!(day["counted_since"], "2030-06-12");
}

#[tokio::test]
async fn a_counter_that_started_over_counts_whole() {
    let (core, mut the_box, tablet, _) = a_household().await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 400, 12)]).await;
    assert_eq!(used(&core, &tablet).await, (1_400, 12));
    // One not told for a while goes on where it was.
    the_box.carry(&core, 10, &[]).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 500, 12)]).await;
    assert_eq!(used(&core, &tablet).await, (1_500, 12));
}

#[tokio::test]
async fn a_usage_that_cant_be_read_is_set_aside_and_the_appliance_works_on() {
    let dir = tempfile::tempdir().unwrap();
    let (core, mut the_box, tablet, _) = a_household_on(dir.path()).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;
    core.stop();
    let file = dir.path().join(FILE);
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.path().join(format!("{FILE}{suffix}")));
    }
    std::fs::write(&file, "no database at all, though as long as one's header would be, and then some more").unwrap();

    let core = started_again(dir.path(), &the_box).await;

    assert!(std::fs::read_to_string(dir.path().join(UNREADABLE)).unwrap().starts_with("no database"));
    the_box.carry(&core, 10, &[(TABLET, "home", 1_200, 10)]).await;
    assert_eq!(used(&core, &tablet).await, (1_200, 10), "from the counters since the box booted");
    core.stop();
    // Nor can one be kept where a directory is.
    let other = tempfile::tempdir().unwrap();
    for name in [FILE, UNREADABLE] {
        std::fs::create_dir(other.path().join(name)).unwrap();
        std::fs::write(other.path().join(name).join("full"), "").unwrap();
    }
    let (core, mut the_box, tablet, _) = a_household_on(other.path()).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;
    assert_eq!(used(&core, &tablet).await, (1_000, 10), "in memory alone");
}

#[tokio::test]
async fn a_factory_reset_erases_the_usage_and_the_configuration_file_never_has_it() {
    let dir = tempfile::tempdir().unwrap();
    let (core, mut the_box, ..) = a_household_on(dir.path()).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;
    assert_eq!(used(&core, "/api/v1").await, (1_000, 10));
    let has_slots = |bytes: &[u8]| bytes.windows(9).any(|word| word == b"peak_sent");
    let (_, file, _) = core.client.download(PASSWORD).await;
    let store = configuration::import(&file, PASSWORD).unwrap().store;
    assert!(!has_slots(&store));
    core.stop();
    let usage = |dir: &Path| -> Vec<Vec<u8>> {
        let files = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path());
        files
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(FILE))
            .map(|p| std::fs::read(p).unwrap())
            .collect()
    };
    assert!(usage(dir.path()).iter().any(|file| has_slots(file)));

    Files::beside(&dir.path().join("store.sqlite")).erase().unwrap();

    assert_eq!(usage(dir.path()), Vec::<Vec<u8>>::new());
}

#[tokio::test]
async fn usage_is_told_in_the_appliances_time_zone_by_its_own_days() {
    let mut core = TestCore::start().await;
    let spec = json!({ "spec": { "password": PASSWORD, "time_zone": "America/New_York" } });
    let saved = core.client.write(reqwest::Method::POST, "/api/v1/accounts").json(&spec).send().await.unwrap();
    assert_eq!(saved.status().as_u16(), 201);
    core.client.session = crate::support::session_cookie(&saved);
    let mut the_box = Box::started(&core, &[]).await;
    // Half past one in the night in UTC is the evening before in New York.
    the_box.carry(&core, 15 * 3600 + 1800 - 10, &[]).await;
    the_box.carry(&core, 10, &[(TABLET, "home", 1_000, 10)]).await;

    let day = answered(&core, "/api/v1/usage?period=day").await;

    assert_eq!((day["from"].as_str(), total(&day)), (Some("2030-06-12"), (1_000, 10)));
    let bars = day["bars"].as_array().unwrap();
    assert_eq!((bars.len(), bars[21]["from"].as_str()), (22, Some("2030-06-12T21:00:00-04:00")));
    assert_eq!(bars[21]["parts"][0]["received_bytes"], 1_000);
}
