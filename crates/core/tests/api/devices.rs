use serde_json::json;

use crate::support::TestCore;

#[tokio::test]
async fn with_no_devices_the_list_is_empty() {
    let core = TestCore::start().await;

    assert_eq!(core.get("/api/v1/devices").await, (200, json!({ "items": [] })));
}

#[tokio::test]
async fn a_reported_device_is_listed_in_untrusted() {
    let core = TestCore::start().await;
    core.mock.set_time("2030-05-06T07:08:09Z".parse().unwrap());

    core.report_lease("02:00:00:00:00:01", "tablet").await;

    let (status, list) = core.get("/api/v1/devices").await;
    assert_eq!(status, 200);
    let id = list["items"][0]["id"].clone();
    assert_eq!(
        list,
        json!({ "items": [{
            "id": id,
            "spec": { "name": "tablet", "group": "untrusted" },
            "status": {
                "hardware_addresses": ["02:00:00:00:00:01"],
                "ip_address": "192.0.2.10",
                "hostname": "tablet",
                "first_seen": "2030-05-06T07:08:09Z",
                "last_seen": "2030-05-06T07:08:09Z",
            },
        }]})
    );
}

#[tokio::test]
async fn one_device_is_read_by_its_id() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;

    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    assert_eq!(core.get(&path).await, (200, device));
}

#[tokio::test]
async fn a_rename_answers_with_the_device_as_it_is_now_and_stays() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let (status, renamed) = core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;

    assert_eq!(status, 200);
    assert_eq!(renamed["spec"], json!({ "name": "Kitchen tablet", "group": "untrusted" }));
    assert_eq!(core.get(&path).await, (200, renamed));
}

#[tokio::test]
async fn a_device_that_does_not_exist_is_not_found() {
    let core = TestCore::start().await;

    let expected = json!({ "code": "no_such_device", "message": "There is no device 42." });
    assert_eq!(core.get("/api/v1/devices/42").await, (404, expected.clone()));
    assert_eq!(core.patch("/api/v1/devices/42", json!({ "spec": { "name": "x" } })).await, (404, expected));
}

#[tokio::test]
async fn an_empty_name_is_refused_with_a_clear_message() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let (status, error) = core.patch(&path, json!({ "spec": { "name": "  " } })).await;

    assert_eq!(status, 422);
    assert_eq!(error, json!({ "code": "invalid_name", "message": "A device's name needs 1 to 64 characters." }));
}

#[tokio::test]
async fn a_field_that_clients_do_not_write_is_refused() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let (status, error) = core.patch(&path, json!({ "status": { "hostname": "x" } })).await;

    assert_eq!(status, 422);
    assert_eq!(error["code"], "invalid_request");
}
