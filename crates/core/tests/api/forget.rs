//! Forgetting a device (#163): `DELETE /api/v1/devices/{id}`, the operation `forget_device`, and a
//! rollback that brings one back, even once it was heard again as a new one (#165). A switch or an
//! access point isn't forgotten: it is untrusted (#208).

use serde_json::{Value, json};

use wrenway_hal::{Observation, Presence};

use crate::{
    links::the_household,
    support::TestCore,
};

const TABLET: &str = "02:00:00:00:00:01";

/// An activated appliance with the tablet, named "Kitchen tablet" and moved to Home: revisions 2 and 3.
async fn with_a_kitchen_tablet() -> (TestCore, Value, String) {
    let core = TestCore::activated().await;
    let tablet = core.report_lease(TABLET, "tablet").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await.0, 200);
    let (status, tablet) = core.patch(&path, json!({ "spec": { "group": "home" } })).await;
    assert_eq!(status, 200);
    (core, tablet, path)
}

/// The hardware addresses the HAL was last handed in access group `group`.
fn handed_in(core: &TestCore, group: &str) -> Vec<String> {
    let reachability = core.mock.reachability().unwrap();
    reachability.groups.into_iter().find(|g| g.id == group).map(|g| g.devices).unwrap_or_default()
}

fn items(list: &Value) -> &Vec<Value> {
    list["items"].as_array().unwrap()
}

fn newest_summary(revisions: &Value) -> &str {
    revisions["items"][0]["status"]["summary"].as_str().unwrap()
}

#[tokio::test]
async fn a_forgotten_device_is_gone_everywhere_and_history_lists_it() {
    let (core, tablet, path) = with_a_kitchen_tablet().await;
    assert_eq!(handed_in(&core, "home"), [TABLET]);
    let mut live = core.live().await;
    live.subscribe("devices").await;
    assert_eq!(live.next().await["kind"], "snapshot");

    let (status, _) = core.delete(&path).await;

    assert_eq!(status, 204);
    assert_eq!(core.get("/api/v1/devices").await, (200, json!({ "items": [] })));
    let id = tablet["id"].as_str().unwrap();
    let gone = json!({ "code": "no_such_device", "message": format!("There is no device {id}.") });
    assert_eq!(core.get(&path).await, (404, gone.clone()));
    assert_eq!(core.patch(&path, json!({ "spec": { "name": "x" } })).await, (404, gone.clone()));
    assert_eq!(core.delete(&path).await, (404, gone));
    assert_eq!(live.next().await, json!({ "topic": "devices", "kind": "snapshot", "items": [] }));
    assert_eq!(newest_summary(&core.get("/api/v1/revisions").await.1), "Forgot device \"Kitchen tablet\"");
    assert!(handed_in(&core, "home").is_empty(), "the HAL no longer has it in Home");
}

#[tokio::test]
async fn a_forgotten_device_that_connects_again_is_a_new_device_in_untrusted_under_its_id() {
    let (core, tablet, path) = with_a_kitchen_tablet().await;
    core.delete(&path).await;

    let again = core.report_lease(TABLET, "tablet").await;

    assert_eq!(again["id"], tablet["id"]);
    assert_eq!(again["spec"], json!({ "name": "tablet", "group": "untrusted", "paused": false }));
    assert_eq!(items(&core.get("/api/v1/devices").await.1).len(), 1);
    assert_eq!(handed_in(&core, "untrusted"), [TABLET]);
}

#[tokio::test]
async fn a_rollback_brings_a_forgotten_device_back_with_its_name_and_group() {
    let (core, tablet, path) = with_a_kitchen_tablet().await;
    core.delete(&path).await;

    let (status, _) = core.post("/api/v1/revisions/3/rollback", json!({})).await;

    assert_eq!(status, 201);
    assert_eq!(core.get(&path).await, (200, tablet.clone()));
    assert_eq!(core.get("/api/v1/devices").await.1, json!({ "items": [tablet] }));
    assert_eq!(handed_in(&core, "home"), [TABLET]);
    // Heard again, it is the same device.
    let again = core.report_lease(TABLET, "tablet").await;
    assert_eq!((&again["id"], &again["spec"]["name"]), (&tablet["id"], &json!("Kitchen tablet")));
}

#[tokio::test]
async fn a_device_online_when_it_is_forgotten_comes_back_as_a_new_device_at_once_and_a_rollback_brings_back_the_old() {
    let (core, tablet, path) = with_a_kitchen_tablet().await;
    core.mock.report(Observation::presence(Presence::online(TABLET, None)));
    core.get_until(&path, |device| device["status"]["online"] == true).await;

    assert_eq!(core.delete(&path).await.0, 204);

    let (_, list) = core.get("/api/v1/devices").await;
    let [again] = items(&list).as_slice() else { panic!("one device: {list}") };
    assert_eq!(again["id"], tablet["id"]);
    assert_eq!(again["spec"], json!({ "name": "tablet", "group": "untrusted", "paused": false }));
    assert_eq!(again["status"]["online"], true);
    assert_eq!(again["status"]["ip_address"], tablet["status"]["ip_address"]);
    assert_eq!(handed_in(&core, "untrusted"), [TABLET]);
    assert!(handed_in(&core, "home").is_empty());

    // Rolled back to before the Forget, it is the Kitchen tablet in Home again: one device.
    assert_eq!(core.post("/api/v1/revisions/3/rollback", json!({})).await.0, 201);
    let (_, list) = core.get("/api/v1/devices").await;
    let [back] = items(&list).as_slice() else { panic!("one device: {list}") };
    assert_eq!((&back["id"], &back["spec"]), (&tablet["id"], &tablet["spec"]));
    assert_eq!(handed_in(&core, "home"), [TABLET]);
}

#[tokio::test]
async fn nobody_forgets_the_device_they_are_using() {
    let core = TestCore::activated().await;
    let (device, browser) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "group": "home" } })).await.0, 200);

    let (status, refusal) = browser.delete(&path).await;

    assert_eq!(status, 422);
    assert_eq!(
        refusal,
        json!({
            "code": "cuts_your_own_access",
            "message": "\"tablet\" is the device you are using: forgetting it could cut you off, so you can't forget it."
        })
    );
    assert_eq!(core.get(&path).await.0, 200, "it is still there");
}

#[tokio::test]
async fn a_changeset_forgets_a_device_and_its_preview_shows_it_gone() {
    let (core, tablet, path) = with_a_kitchen_tablet().await;
    let operations = json!([{ "op": "forget_device", "id": tablet["id"] }]);

    let (status, preview) =
        core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;

    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["status"]["summary"], "Forgot device \"Kitchen tablet\"");
    let diff = &preview["status"]["diff"];
    assert_eq!(diff[0], json!({ "resource": "devices", "id": tablet["id"], "before": tablet, "after": null }));
    let (status, _) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;
    assert_eq!(status, 201);
    assert_eq!(core.get(&path).await.0, 404);
    // Nothing more can be done to it in the same changeset.
    let later = json!([
        { "op": "forget_device", "id": tablet["id"] },
        { "op": "update_device", "id": tablet["id"], "spec": { "name": "x" } },
    ]);
    assert_eq!(core.post("/api/v1/changesets", json!({ "spec": { "operations": later } })).await.0, 404);
}

#[tokio::test]
async fn nobody_forgets_a_switch_or_an_access_point_since_untrust_does_what_forgetting_did() {
    // #208: forgotten while online, one is heard again at once; an offline one untrusted is hidden.
    let (core, _) = the_household().await;
    let (_, list) = core.get("/api/v1/infrastructure").await;
    let switch = items(&list).iter().find(|i| i["spec"]["name"] == "hall-switch").unwrap().clone();

    let (status, _) = core.delete(&format!("/api/v1/infrastructure/{}", switch["id"].as_str().unwrap())).await;

    assert_eq!(status, 405);
    let operations = json!([{ "op": "forget_infrastructure", "id": switch["id"] }]);
    let (status, _) = core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;
    assert_eq!(status, 422, "no such operation");
}
