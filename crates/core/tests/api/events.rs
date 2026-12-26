use std::time::Duration;

use serde_json::json;

use wrenway_core::api::events::HEARTBEAT;
use wrenway_hal::{Observation, Presence};

use crate::support::{TestCore, in_real_time};

#[tokio::test]
async fn a_subscription_sends_the_current_state_first() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let mut live = core.live().await;

    live.subscribe("devices").await;

    assert_eq!(live.next().await, json!({ "topic": "devices", "kind": "snapshot", "items": [device] }));
}

#[tokio::test]
async fn a_new_device_arrives_on_an_open_subscription() {
    let core = TestCore::start().await;
    let mut live = core.live().await;
    live.subscribe("devices").await;
    assert_eq!(live.next().await["items"], json!([]));

    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;

    assert_eq!(live.next().await, json!({ "topic": "devices", "kind": "changed", "item": device }));
}

#[tokio::test]
async fn a_rename_reaches_every_open_subscription() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let (mut first, mut second) = (core.live().await, core.live().await);
    for live in [&mut first, &mut second] {
        live.subscribe("devices").await;
        live.next().await;
    }

    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    let (_, renamed) = core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;

    for live in [&mut first, &mut second] {
        assert_eq!(live.next().await, json!({ "topic": "devices", "kind": "changed", "item": renamed }));
    }
}

#[tokio::test]
async fn a_device_coming_onto_the_network_and_leaving_it_arrives_on_an_open_subscription() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let mut live = core.live().await;
    live.subscribe("devices").await;
    assert_eq!(live.next().await["items"][0]["status"]["online"], json!(false));

    for online in [true, false] {
        core.mock.report(Observation::presence(if online {
            Presence::online("02:00:00:00:00:01", None)
        } else {
            Presence::offline("02:00:00:00:00:01")
        }));

        let message = live.next().await;
        assert_eq!((&message["kind"], &message["item"]["id"]), (&json!("changed"), &device["id"]));
        assert_eq!(message["item"]["status"]["online"], json!(online));
    }
}

#[tokio::test]
async fn nothing_arrives_before_a_subscription() {
    let core = TestCore::start().await;
    let mut live = core.live().await;

    core.report_lease("02:00:00:00:00:01", "tablet").await;

    assert!(live.is_quiet().await);
}

#[tokio::test]
async fn a_subscription_from_a_device_marks_that_device_in_the_snapshot_and_in_each_change() {
    let core = TestCore::start().await;
    let (tablet, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let (mut from_the_tablet, mut from_elsewhere) = (on_the_tablet.live().await, core.live().await);
    for live in [&mut from_the_tablet, &mut from_elsewhere] {
        live.subscribe("devices").await;
    }
    assert_eq!(from_the_tablet.next().await["items"][0]["status"]["this_device"], true);
    assert_eq!(from_elsewhere.next().await["items"][0]["status"]["this_device"], false);

    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;

    assert_eq!(from_the_tablet.next().await["item"]["status"]["this_device"], true);
    assert_eq!(from_elsewhere.next().await["item"]["status"]["this_device"], false);
}

#[tokio::test]
async fn every_socket_hears_a_heartbeat_as_it_opens_and_every_two_seconds_whether_or_not_it_is_subscribed() {
    let core = TestCore::start().await;
    // The core's clock is the computer's own.
    in_real_time();
    let mut quiet = core.live().await;
    let first = quiet.next_message(Duration::from_millis(500)).await.expect("a heartbeat as the socket opens");
    assert_eq!(first["topic"], "heartbeat");
    let mut subscribed = core.live().await;
    subscribed.subscribe("devices").await;
    subscribed.next().await;

    for live in [&mut quiet, &mut subscribed] {
        let mut last = None;
        for _ in 0..2 {
            let message = live.next_message(HEARTBEAT + Duration::from_millis(500)).await.expect("a heartbeat");
            let now = message["now"].as_u64().expect("it says what the core's clock reads");
            assert_eq!(message, json!({ "topic": "heartbeat", "now": now }));
            assert!(
                last.is_none_or(|last| now >= last + 1_500),
                "two seconds apart, by the core's clock: {last:?}, {now}"
            );
            last = Some(now);
        }
    }
}
