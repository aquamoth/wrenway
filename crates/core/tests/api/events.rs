use serde_json::json;

use wrenway_hal::{Observation, Presence};

use crate::support::TestCore;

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
        core.mock.report(Observation::presence(Presence { hardware_address: "02:00:00:00:00:01".into(), online }));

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
