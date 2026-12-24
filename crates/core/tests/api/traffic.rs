//! Each port's traffic (#340): `status.ports[].traffic`, the rate between a port's last two readings
//! of its byte counters, a switch's or, for the appliance's own ports, the HAL's (#344), and
//! `POST /api/v1/infrastructure/{id}/watch`, which has an item read every few seconds while a page
//! shows it. Here the watched item is read every 1.5 s and a watch lasts
//! 4 s (`WATCH_AGAIN`, `WATCH_FOR`); the schedule reads every 2 minutes, so it reads nothing more
//! during a test once the switch is found.

use std::time::Duration;

use serde_json::{Value, json};
use wrenway_snmp::Agent;

use crate::{
    links::{DESK_SWITCH, HALL_SWITCH, THE_APPLIANCE, heard, reported, switch_port},
    support::{Kind, TestCore, WATCH_AGAIN, WATCH_FOR},
};

/// The hall switch, on the box's port 4 by its port 4, answering SNMP with its byte counters (64-bit
/// where `high_capacity`), port 1 receiving 8 Mbit/s and sending 0.8 Mbit/s; found and trusted, and
/// read once. Gives its agent and its path.
async fn a_counting_switch(core: &mut TestCore, high_capacity: bool) -> (Agent, String) {
    counting(core, ("127.0.5.2", HALL_SWITCH, "hall-switch"), high_capacity, &[(HALL_SWITCH, 4)]).await
}

/// The switch `name` with hardware address `mac` at `ip_address`, as [`a_counting_switch`]; once it
/// is found, the box hears what `heard_now` says.
async fn counting(
    core: &mut TestCore,
    (ip_address, mac, name): (&str, &str, &str),
    high_capacity: bool,
    heard_now: &[(&str, u32)],
) -> (Agent, String) {
    let ports = [
        switch_port(Some(1000), &[], None),
        switch_port(None, &[], None),
        switch_port(None, &[], None),
        switch_port(Some(1000), &[THE_APPLIANCE], None),
    ];
    let agent = core.answering_wired(ip_address, Kind::Switch, mac, (name, "Example GS-5"), &ports).await;
    agent.counts_octets(high_capacity);
    agent.traffic(1, 8_000_000, 800_000);
    core.heard_answering().await;
    core.get_until("/api/v1/infrastructure", |list| {
        list["items"].as_array().unwrap().iter().any(|i| i["spec"]["name"] == name)
    })
    .await;
    let id = reported(core, name).await;
    core.mock.report(heard(heard_now));
    let path = format!("/api/v1/infrastructure/{id}");
    core.get_until(&path, |item| port_of(item, 1).is_object()).await;
    (agent, path)
}

/// Port `port` of the item `item` as the API shows it.
fn port_of(item: &Value, port: u32) -> Value {
    let ports = item["status"]["ports"].as_array().into_iter().flatten();
    ports.into_iter().find(|p| p["port"] == port).cloned().unwrap_or_default()
}

/// Whether `traffic` is `in_bps` in and `out_bps` out, within 5 %: the core times each reading by its
/// own clock.
fn about(traffic: &Value, in_bps: u64, out_bps: u64) -> bool {
    let near = |told: &Value, rate: u64| told.as_u64().is_some_and(|told| told.abs_diff(rate) <= rate / 20);
    near(&traffic["in_bps"], in_bps) && near(&traffic["out_bps"], out_bps)
}

#[tokio::test]
async fn a_ports_traffic_is_null_after_one_reading_and_its_rate_after_two_once_a_page_watches_it() {
    let mut core = TestCore::signed_in().await;
    let (_, path) = a_counting_switch(&mut core, true).await;
    let (_, item) = core.get(&path).await;
    assert_eq!(port_of(&item, 1)["traffic"], Value::Null, "one reading: {item}");

    let (status, body) = core.post(&format!("{path}/watch"), json!({})).await;
    assert_eq!((status, body), (204, Value::Null));
    let item = core.get_until(&path, |item| !port_of(item, 1)["traffic"].is_null()).await;
    assert!(about(&port_of(&item, 1)["traffic"], 8_000_000, 800_000), "{item}");
    assert_eq!(port_of(&item, 2)["traffic"], json!({ "in_bps": 0, "out_bps": 0 }), "a port that carries nothing");
}

#[tokio::test]
async fn a_watched_item_is_read_every_few_seconds_and_no_longer_once_its_watch_lapses() {
    let mut core = TestCore::signed_in().await;
    let (agent, path) = a_counting_switch(&mut core, false).await;
    let watch = format!("{path}/watch");
    core.post(&watch, json!({})).await;
    core.get_until(&path, |item| about(&port_of(item, 1)["traffic"], 8_000_000, 800_000)).await;
    let mut live = core.live().await;
    live.subscribe("infrastructure").await;

    // It follows the traffic while the page says it watches.
    agent.traffic(1, 16_000_000, 0);
    core.post(&watch, json!({})).await;
    let item = core.get_until(&path, |item| about(&port_of(item, 1)["traffic"], 16_000_000, 0)).await;
    assert!(about(&port_of(&item, 1)["traffic"], 16_000_000, 0), "{item}");
    let mut heard = false;
    while let Some(message) = live.next_message(Duration::from_secs(5)).await {
        if about(&port_of(&message["item"], 1)["traffic"], 16_000_000, 0) {
            heard = true;
            break;
        }
    }
    assert!(heard, "clients hear the item as its traffic changes");

    // Once no page has said so for a while, it is read no faster.
    tokio::time::sleep(WATCH_FOR + WATCH_AGAIN).await;
    let (_, before) = core.get(&path).await;
    agent.traffic(1, 1_000_000, 0);
    tokio::time::sleep(WATCH_AGAIN * 3).await;
    let (_, after) = core.get(&path).await;
    assert_eq!(port_of(&after, 1)["traffic"], port_of(&before, 1)["traffic"], "not read again");

    // Watched again, it is read at once.
    core.post(&watch, json!({})).await;
    core.get_until(&path, |item| about(&port_of(item, 1)["traffic"], 1_000_000, 0)).await;
}

#[tokio::test]
async fn two_items_watched_at_once_are_each_read_every_few_seconds() {
    let mut core = TestCore::signed_in().await;
    let (hall, hall_path) = a_counting_switch(&mut core, true).await;
    let desk_switch = ("127.0.5.3", DESK_SWITCH, "desk-switch");
    let (desk, desk_path) = counting(&mut core, desk_switch, true, &[(HALL_SWITCH, 4), (DESK_SWITCH, 3)]).await;
    for path in [&hall_path, &desk_path] {
        core.post(&format!("{path}/watch"), json!({})).await;
    }
    core.get_until(&hall_path, |item| about(&port_of(item, 1)["traffic"], 8_000_000, 800_000)).await;
    core.get_until(&desk_path, |item| about(&port_of(item, 1)["traffic"], 8_000_000, 800_000)).await;

    // Each follows its own traffic.
    hall.traffic(1, 16_000_000, 0);
    desk.traffic(1, 4_000_000, 0);
    for path in [&hall_path, &desk_path] {
        core.post(&format!("{path}/watch"), json!({})).await;
    }
    core.get_until(&hall_path, |item| about(&port_of(item, 1)["traffic"], 16_000_000, 0)).await;
    core.get_until(&desk_path, |item| about(&port_of(item, 1)["traffic"], 4_000_000, 0)).await;
}

#[tokio::test]
async fn a_counter_that_went_backwards_tells_no_rate_until_the_next_two_readings() {
    let mut core = TestCore::signed_in().await;
    let (agent, path) = a_counting_switch(&mut core, true).await;
    let watch = format!("{path}/watch");
    core.post(&watch, json!({})).await;
    core.get_until(&path, |item| about(&port_of(item, 1)["traffic"], 8_000_000, 800_000)).await;

    // The switch restarted: its counters start again from 0.
    agent.restart_octets();
    core.get_until(&path, |item| port_of(item, 1)["traffic"].is_null()).await;
    core.post(&watch, json!({})).await;
    core.get_until(&path, |item| about(&port_of(item, 1)["traffic"], 8_000_000, 800_000)).await;
}

#[tokio::test]
async fn watching_is_refused_for_an_item_that_isnt_there() {
    let core = TestCore::signed_in().await;

    let (status, body) = core.post("/api/v1/infrastructure/no-such-switch/watch", json!({})).await;
    assert_eq!((status, &body["code"]), (404, &json!("no_such_infrastructure")), "{body}");
}

#[tokio::test]
async fn the_appliances_own_ports_tell_their_traffic_from_the_hals_counters_once_a_page_watches_it() {
    let core = TestCore::signed_in().await;
    core.mock.set_traffic(2, 8_000_000, 800_000);
    let path = "/api/v1/infrastructure/appliance";

    let (status, body) = core.post(&format!("{path}/watch"), json!({})).await;
    assert_eq!((status, body), (204, Value::Null));
    let item = core.get_until(path, |item| about(&port_of(item, 2)["traffic"], 8_000_000, 800_000)).await;
    assert_eq!(port_of(&item, 3)["traffic"], json!({ "in_bps": 0, "out_bps": 0 }), "a port that carries nothing");

    // It follows the traffic while the page says it watches, and clients hear it.
    let mut live = core.live().await;
    live.subscribe("infrastructure").await;
    core.mock.set_traffic(2, 16_000_000, 0);
    core.post(&format!("{path}/watch"), json!({})).await;
    let mut heard = false;
    while let Some(message) = live.next_message(Duration::from_secs(5)).await {
        if message["item"]["id"] == "appliance" && about(&port_of(&message["item"], 2)["traffic"], 16_000_000, 0) {
            heard = true;
            break;
        }
    }
    assert!(heard, "clients hear the appliance as its traffic changes");
}

#[tokio::test]
async fn a_watched_switchs_ports_have_a_history_that_goes_on_live_reading_by_reading() {
    let mut core = TestCore::signed_in().await;
    let (_, path) = a_counting_switch(&mut core, true).await;
    let mut live = core.live().await;
    live.subscribe("port_traffic").await;
    let (_, before) = core.get(&format!("{path}/ports/1/traffic")).await;
    assert_eq!(before["starts"], json!([]), "one reading tells of no time: {before}");

    core.post(&format!("{path}/watch"), json!({})).await;

    let id = path.rsplit('/').next().unwrap();
    let mut heard = Value::Null;
    while let Some(message) = live.next_message(Duration::from_secs(5)).await {
        if message["item"]["id"] == id {
            heard = message["item"].clone();
            break;
        }
    }
    let seconds = heard["seconds"].as_f64().unwrap_or_default();
    let port = heard["ports"].as_array().unwrap().iter().find(|p| p["port"] == 1).unwrap();
    let per_second = |bytes: &Value| (bytes.as_f64().unwrap() * 8.0 / seconds) as u64;
    let rate = json!({ "in_bps": per_second(&port["received_bytes"]), "out_bps": per_second(&port["sent_bytes"]) });
    assert!(about(&rate, 8_000_000, 800_000), "{heard}");
    let (_, history) = core.get(&format!("{path}/ports/1/traffic")).await;
    assert_eq!(history["series"][0]["received_bytes"][0], port["received_bytes"], "{history}");
    assert_eq!(history["series"][0]["sent_bytes"][0], port["sent_bytes"]);
    assert_eq!(history["seconds"][0], heard["seconds"]);
    let (_, nothing) = core.get(&format!("{path}/ports/2/traffic")).await;
    assert_eq!(nothing["series"][0]["received_bytes"][0], 0);
    let (status, body) = core.get(&format!("{path}/ports/9/traffic")).await;
    assert_eq!((status, &body["code"]), (404, &json!("no_such_port")), "{body}");
}
