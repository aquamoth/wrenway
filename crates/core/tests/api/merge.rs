//! Two devices that are one machine (#287): `POST /api/v1/devices/{id}/merge` and
//! `POST /api/v1/devices/{id}/split`, the operations `merge_devices` and `split_device`, and a
//! rollback of each.

use serde_json::{Value, json};

use crate::support::TestCore;

const CABLE: &str = "02:00:00:00:00:01";
const WIFI: &str = "02:00:00:00:00:05";

/// An activated appliance with a laptop's cable, named "Work laptop" and moved to Home, and its
/// Wi-Fi, in Untrusted: two devices. Gives both ids, the cable's first.
async fn a_laptop_as_two_devices() -> (TestCore, String, String) {
    let core = TestCore::activated().await;
    let cable = core.report_lease_at(CABLE, "laptop", "192.0.2.10").await;
    let cable = cable["id"].as_str().unwrap().to_string();
    let spec = json!({ "spec": { "name": "Work laptop", "group": "home" } });
    assert_eq!(core.patch(&format!("/api/v1/devices/{cable}"), spec).await.0, 200);
    let wifi = core.report_lease_at(WIFI, "laptop", "192.0.2.11").await;
    (core, cable, wifi["id"].as_str().unwrap().to_string())
}

/// The hardware addresses the HAL was last handed in access group `group`.
fn handed_in(core: &TestCore, group: &str) -> Vec<String> {
    let reachability = core.mock.reachability().unwrap();
    reachability.groups.into_iter().find(|g| g.id == group).map(|g| g.devices).unwrap_or_default()
}

fn newest_summary(revisions: &Value) -> &str {
    revisions["items"][0]["status"]["summary"].as_str().unwrap()
}

#[tokio::test]
async fn merged_from_the_newer_devices_sheet_the_one_known_first_keeps_its_name_and_group_and_takes_both_addresses() {
    let (core, cable, wifi) = a_laptop_as_two_devices().await;
    let mut live = core.live().await;
    live.subscribe("devices").await;
    assert_eq!(live.next().await["kind"], "snapshot");

    let (status, machine) = core.post(&format!("/api/v1/devices/{wifi}/merge"), json!({ "with": cable })).await;

    assert_eq!(status, 200, "{machine}");
    assert_eq!(machine["id"], cable.as_str());
    assert_eq!(machine["spec"]["name"], "Work laptop");
    assert_eq!(machine["spec"]["group"], "home");
    assert_eq!(machine["status"]["hardware_addresses"], json!([CABLE, WIFI]));
    let (_, list) = core.get("/api/v1/devices").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "{list}");
    let gone = json!({ "code": "no_such_device", "message": format!("There is no device {wifi}.") });
    assert_eq!(core.get(&format!("/api/v1/devices/{wifi}")).await, (404, gone));
    let heard = live.next().await;
    assert_eq!((heard["kind"].as_str(), heard["items"].as_array().map(Vec::len)), (Some("snapshot"), Some(1)));
    assert_eq!(handed_in(&core, "home"), [CABLE, WIFI]);
    assert!(handed_in(&core, "untrusted").is_empty());
    let (_, revisions) = core.get("/api/v1/revisions").await;
    assert_eq!(newest_summary(&revisions), "Merged device \"laptop\" into device \"Work laptop\"");
}

#[tokio::test]
async fn a_rollback_to_before_the_merge_has_both_devices_back() {
    let (core, cable, wifi) = a_laptop_as_two_devices().await;
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let before = revisions["items"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(core.post(&format!("/api/v1/devices/{cable}/merge"), json!({ "with": wifi })).await.0, 200);

    let (status, _) = core.post(&format!("/api/v1/revisions/{before}/rollback"), json!({})).await;

    assert_eq!(status, 201);
    let (_, list) = core.get("/api/v1/devices").await;
    let ids: Vec<&str> = list["items"].as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap()).collect();
    assert_eq!(ids, [cable.as_str(), wifi.as_str()]);
    assert_eq!(handed_in(&core, "home"), [CABLE]);
    assert_eq!(handed_in(&core, "untrusted"), [WIFI]);
}

#[tokio::test]
async fn not_this_machine_splits_an_address_off_as_a_new_device_in_untrusted_and_a_rollback_merges_it_again() {
    let (core, cable, wifi) = a_laptop_as_two_devices().await;
    assert_eq!(core.post(&format!("/api/v1/devices/{cable}/merge"), json!({ "with": wifi })).await.0, 200);
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let merged = revisions["items"][0]["id"].as_str().unwrap().to_string();
    let split = format!("/api/v1/devices/{cable}/split");

    let (status, device) = core.post(&split, json!({ "hardware_address": WIFI })).await;

    assert_eq!(status, 201, "{device}");
    assert_eq!(device["id"], wifi.as_str());
    assert_eq!(device["spec"]["group"], "untrusted");
    assert_eq!(device["status"]["hardware_addresses"], json!([WIFI]));
    let (_, laptop) = core.get(&format!("/api/v1/devices/{cable}")).await;
    assert_eq!(laptop["status"]["hardware_addresses"], json!([CABLE]));
    assert_eq!(handed_in(&core, "untrusted"), [WIFI]);
    let (_, revisions) = core.get("/api/v1/revisions").await;
    assert_eq!(newest_summary(&revisions), "Split 02:00:00:00:00:05 off device \"Work laptop\"");

    assert_eq!(core.post(&format!("/api/v1/revisions/{merged}/rollback"), json!({})).await.0, 201);
    let (_, list) = core.get("/api/v1/devices").await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1, "one machine again: {list}");
}

#[tokio::test]
async fn what_cant_be_merged_or_split_is_refused() {
    let (core, cable, wifi) = a_laptop_as_two_devices().await;
    let merge = |id: &str| format!("/api/v1/devices/{id}/merge");
    let split = format!("/api/v1/devices/{cable}/split");

    assert_eq!(core.post(&merge(&cable), json!({ "with": cable })).await.1["code"], "same_device");
    assert_eq!(core.post(&merge(&cable), json!({ "with": "99" })).await.0, 404);
    assert_eq!(core.post(&merge("99"), json!({ "with": cable })).await.0, 404);
    assert_eq!(core.post(&split, json!({ "hardware_address": WIFI })).await.1["code"], "no_such_hardware_address");
    assert_eq!(core.post(&merge(&cable), json!({ "with": wifi })).await.0, 200);
    assert_eq!(core.post(&split, json!({ "hardware_address": CABLE })).await.1["code"], "own_hardware_address");
    assert_eq!(core.post(&merge(&wifi), json!({ "with": cable })).await.0, 404, "part of the laptop now");
    assert_eq!(core.post(&merge(&cable), json!({ "other": wifi })).await.0, 422, "an unknown field");
}

#[tokio::test]
async fn a_changeset_merges_and_splits_as_the_single_writes_do() {
    let (core, cable, wifi) = a_laptop_as_two_devices().await;
    let operations = json!([{ "op": "merge_devices", "id": wifi, "with": cable }]);

    let (status, preview) =
        core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;

    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["status"]["summary"], "Merged device \"laptop\" into device \"Work laptop\"");
    let diff = preview["status"]["diff"].as_array().unwrap();
    let gone = diff.iter().find(|d| d["id"] == wifi.as_str()).unwrap();
    assert_eq!(gone["after"], Value::Null);
    let machine = diff.iter().find(|d| d["id"] == cable.as_str()).unwrap();
    assert_eq!(machine["after"]["status"]["hardware_addresses"], json!([CABLE, WIFI]));
    assert_eq!(core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await.0, 201);

    let operations = json!([{ "op": "split_device", "id": cable, "hardware_address": WIFI }]);
    let (status, _) = core.post("/api/v1/changesets", json!({ "spec": { "operations": operations } })).await;
    assert_eq!(status, 201);
    assert_eq!(core.get("/api/v1/devices").await.1["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_browser_on_either_address_is_on_the_machine_and_cant_split_its_own_address_off_into_untrusted() {
    let (core, cable, wifi) = a_laptop_as_two_devices().await;
    let (_, on_wifi) = core.device_browser(WIFI, "laptop", "127.0.2.11").await;
    assert_eq!(core.post(&format!("/api/v1/devices/{cable}/merge"), json!({ "with": wifi })).await.0, 200);

    let (_, laptop) = on_wifi.get(&format!("/api/v1/devices/{cable}")).await;
    assert_eq!(laptop["status"]["this_device"], true, "{laptop}");

    let (status, refusal) =
        on_wifi.post(&format!("/api/v1/devices/{cable}/split"), json!({ "hardware_address": WIFI })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("cuts_your_own_access")), "{refusal}");
}
