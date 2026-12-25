//! The open door (#451): a new device goes straight into the access group whose code is shown, while
//! it is shown.

use serde_json::{Value, json};
use wrenway_hal::{Lease, Observation, Time};

use crate::support::TestCore;

const DOOR: &str = "/api/v1/open-door";

fn to(group: &str) -> Value {
    json!({ "spec": { "group": group } })
}

/// The device with the hardware address `mac` joins: it asks for an address and gets it. Gives the
/// device once the core lists it in the access group `group`.
async fn joins(core: &TestCore, mac: &str, hostname: &str, group: &str) -> Value {
    core.mock.report(Observation::lease(Lease {
        hardware_address: mac.into(),
        ip_address: "192.0.2.10".into(),
        hostname: Some(hostname.into()),
        granted: Some(Time("2030-01-07T12:00:00Z".parse().unwrap())),
        asked_again: false,
        client: None,
    }));
    let is_it = |d: &Value| d["status"]["hardware_addresses"][0] == mac && d["spec"]["group"] == group;
    let list = core.get_until("/api/v1/devices", |list| list["items"].as_array().unwrap().iter().any(is_it)).await;
    list["items"].as_array().unwrap().iter().find(|d| is_it(d)).unwrap().clone()
}

#[tokio::test]
async fn a_new_device_goes_into_the_group_while_it_is_open_and_clients_follow_it_live() {
    let core = TestCore::activated().await;
    let mut live = core.live().await;
    live.subscribe("open_door").await;
    assert_eq!(live.next().await, json!({ "topic": "open_door", "kind": "snapshot", "items": [] }));
    assert_eq!(core.get(DOOR).await.0, 404);

    let (status, door) = core.post(DOOR, to("visitors")).await;

    assert_eq!((status, &door["spec"]), (201, &json!({ "group": "visitors" })));
    assert_eq!(door["status"]["seconds_left"], 300);
    assert_eq!(door["status"]["opened_by"], json!({ "account": "root", "via": "web" }));
    assert_eq!(live.next().await["items"], json!([door]));
    let phone = joins(&core, "02:00:00:00:00:51", "iPhone", "visitors").await;
    assert_eq!(live.next().await["items"][0]["status"]["let_in"], json!([phone["id"]]));
    assert_eq!(core.get(DOOR).await.1["status"]["let_in"], json!([phone["id"]]));
    let history = core.get("/api/v1/revisions").await.1;
    assert_eq!(history["items"][0]["status"]["summary"], "Let device \"iPhone\" into Visitors");

    let own = format!("{DOOR}/{}", door["id"].as_str().unwrap());
    assert_eq!(core.delete(&own).await.0, 204);

    assert_eq!(live.next().await["items"], json!([]));
    assert_eq!(core.get(DOOR).await.1["code"], "no_open_door");
    assert_eq!(core.delete(&own).await.0, 204, "closed already");
    joins(&core, "02:00:00:00:00:52", "Pixel", "untrusted").await;
}

#[tokio::test]
async fn it_opens_to_no_group_a_new_device_has_no_business_in_and_for_nobody_signed_out() {
    let core = TestCore::activated().await;
    for (group, code) in [("untrusted", "no_door_there"), ("black_hole", "no_door_there"), ("own-9", "no_such_group")] {
        let (status, refusal) = core.post(DOOR, to(group)).await;
        assert_eq!((status, &refusal["code"]), (422, &json!(code)), "{group}");
    }
    let anonymous = core.anonymous();
    assert_eq!(anonymous.post(DOOR, to("home")).await.0, 401);
    assert_eq!(anonymous.get(DOOR).await.0, 401);
    assert_eq!(core.get(DOOR).await.0, 404);
}

#[tokio::test]
async fn it_waits_for_activate() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.post(DOOR, to("home")).await;

    assert_eq!((status, &refusal["code"]), (409, &json!("not_activated")));
}
