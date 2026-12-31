use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{Client, TestCore};

#[tokio::test]
async fn with_no_devices_the_list_is_empty() {
    let core = TestCore::start().await;

    assert_eq!(core.get("/api/v1/devices").await, (200, json!({ "items": [] })));
}

#[tokio::test]
async fn a_device_reported_after_activate_is_listed_in_untrusted() {
    let core = TestCore::activated().await;
    core.mock.set_time("2030-05-06T07:08:09Z".parse().unwrap());

    core.report_lease("02:00:00:00:00:01", "tablet").await;

    let (status, list) = core.get("/api/v1/devices").await;
    assert_eq!(status, 200);
    let id = list["items"][0]["id"].clone();
    assert_eq!(
        list,
        json!({ "items": [{
            "id": id,
            "spec": { "name": "tablet", "group": "untrusted", "paused": false },
            "status": {
                "online": false,
                "dhcp_server": false,
                "old_ip": false,
                "hardware_addresses": ["02:00:00:00:00:01"],
                "ip_address": "192.0.2.10",
                "hostname": "tablet",
                "first_seen": "2030-05-06T07:08:09Z",
                "last_seen": "2030-05-06T07:08:09Z",
                "this_device": false,
                "shown": false,
                "lockout": null,
                "attachment_point": null,
                "attachment_points": [],
                "separation": null,
                "link_speed_mbps": null,
                "signal_dbm": null,
                "moving": null,
                "likely_os": null,
                "likely_kind": null,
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
    assert_eq!(renamed["spec"], json!({ "name": "Kitchen tablet", "group": "home", "paused": false }));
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

#[tokio::test]
async fn a_device_can_be_moved_to_each_built_in_access_group_and_stays_there() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    for group in ["home", "visitors", "black_hole", "untrusted"] {
        let (status, moved) = core.patch(&path, json!({ "spec": { "group": group } })).await;

        assert_eq!(status, 200, "moving to {group}");
        assert_eq!(moved["spec"], json!({ "name": "tablet", "group": group, "paused": false }));
        assert_eq!(core.get(&path).await, (200, moved));
    }
}

#[tokio::test]
async fn a_group_that_does_not_exist_is_refused_with_a_clear_message() {
    let core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let answer = core.patch(&path, json!({ "spec": { "group": "garage" } })).await;

    let expected = json!({ "code": "no_such_group", "message": "There is no access group garage." });
    assert_eq!(answer, (422, expected));
    assert_eq!(core.get(&path).await.1["spec"]["group"], "home");
}

#[tokio::test]
async fn names_and_groups_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let core = TestCore::start_on(&db).await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    let (_, moved) = core.patch(&path, json!({ "spec": { "name": "Hall speaker", "group": "visitors" } })).await;
    drop(core);

    let restarted = TestCore::start_on(&db).await;

    assert_eq!(restarted.get(&path).await, (200, moved));
}

#[tokio::test]
async fn once_activated_a_rename_and_a_move_by_the_signed_in_owner_are_made() {
    let core = TestCore::activated().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let (status, changed) = core.patch(&path, json!({ "spec": { "name": "Kitchen tablet", "group": "home" } })).await;

    assert_eq!(
        (status, &changed["spec"]),
        (200, &json!({ "name": "Kitchen tablet", "group": "home", "paused": false }))
    );
}

#[tokio::test]
async fn once_activated_a_device_is_paused_and_resumed_and_its_group_is_untouched() {
    let core = TestCore::activated().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());

    let (status, paused) = core.patch(&path, json!({ "spec": { "paused": true } })).await;

    assert_eq!((status, &paused["spec"]), (200, &json!({ "name": "tablet", "group": "untrusted", "paused": true })));
    assert_eq!(core.get(&path).await, (200, paused));
    assert_eq!(core.get("/api/v1/groups/untrusted").await.1["status"]["access"], "free");

    let (status, resumed) = core.patch(&path, json!({ "spec": { "paused": false } })).await;

    assert_eq!((status, &resumed["spec"]["paused"]), (200, &json!(false)));
}

/// Which devices the list marks as the caller's (`status.this_device`), by name.
async fn marked(browser: &Client) -> Vec<String> {
    let (_, list) = browser.get("/api/v1/devices").await;
    let items = list["items"].as_array().unwrap().iter();
    items.filter(|d| d["status"]["this_device"] == true).map(|d| d["spec"]["name"].as_str().unwrap().into()).collect()
}

#[tokio::test]
async fn each_browser_is_told_which_device_it_is_using_by_the_address_its_requests_come_from() {
    let core = TestCore::start().await;
    let (_, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let (_, on_the_laptop) = core.device_browser("02:00:00:00:00:02", "laptop", "127.0.2.2").await;

    assert_eq!(marked(&on_the_tablet).await, ["tablet"]);
    assert_eq!(marked(&on_the_laptop).await, ["laptop"]);
    // 127.0.0.1 is no device's address: the core can't tell which device this browser is on.
    assert_eq!(marked(&core.client).await, Vec::<String>::new());
}

#[tokio::test]
async fn a_device_read_or_changed_from_itself_says_so() {
    let core = TestCore::start().await;
    let (tablet, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());

    assert_eq!(on_the_tablet.get(&path).await.1["status"]["this_device"], true);
    let (_, renamed) = on_the_tablet.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;
    assert_eq!(renamed["status"]["this_device"], true);
    assert_eq!(core.get(&path).await.1["status"]["this_device"], false, "from 127.0.0.1");
}

#[tokio::test]
async fn only_the_source_address_tells_the_device_never_a_header_the_client_sends() {
    let core = TestCore::start().await;
    core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;

    // Each header a proxy might add to name the client behind it, naming the tablet's address.
    for (header, value) in
        [("forwarded", "for=127.0.2.1"), ("x-forwarded-for", "127.0.2.1"), ("x-real-ip", "127.0.2.1")]
    {
        let response = core.client.request(Method::GET, "/api/v1/devices").header(header, value).send().await.unwrap();
        let list: Value = response.json().await.unwrap();
        assert_eq!(list["items"][0]["status"]["this_device"], false, "{header}");
    }
}

#[tokio::test]
async fn an_address_that_moved_to_another_device_is_that_ones() {
    let core = TestCore::start().await;
    let (_, browser) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    assert_eq!(marked(&browser).await, ["tablet"]);

    // The tablet left, and the HAL leased its address to a phone.
    core.report_lease_at("02:00:00:00:00:03", "phone", "127.0.2.1").await;

    assert_eq!(marked(&browser).await, ["phone"]);
}

// ---- the lockout rules: nobody pauses or moves the device they are using ----

#[tokio::test]
async fn pausing_or_moving_the_device_the_request_comes_from_is_refused_with_a_message_and_changes_nothing() {
    let core = TestCore::activated().await;
    let (tablet, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "group": "home" } })).await.0, 200, "moved from 127.0.0.1");
    let revisions = core.get("/api/v1/revisions").await.1;

    assert_eq!(
        on_the_tablet.patch(&path, json!({ "spec": { "paused": true } })).await,
        (
            422,
            json!({
                "code": "cuts_your_own_access",
                "message": "\"tablet\" is the device you are using: pausing it would cut you off, so you can't pause it."
            })
        )
    );
    assert_eq!(
        on_the_tablet.patch(&path, json!({ "spec": { "group": "visitors" } })).await,
        (
            422,
            json!({
                "code": "cuts_your_own_access",
                "message": "\"tablet\" is the device you are using: moving it to access group \"Visitors\" could cut you off, so you \
                            can't move it."
            })
        )
    );

    assert_eq!(core.get(&path).await.1["spec"], json!({ "name": "tablet", "group": "home", "paused": false }));
    assert_eq!(core.get("/api/v1/revisions").await.1, revisions, "no revision");
    let (status, renamed) = on_the_tablet.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;
    assert_eq!((status, &renamed["spec"]["name"]), (200, &json!("Kitchen tablet")), "a rename is fine");
}

#[tokio::test]
async fn another_device_is_paused_and_moved_from_it_and_it_from_another_device() {
    let core = TestCore::activated().await;
    let (tablet, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let (laptop, on_the_laptop) = core.device_browser("02:00:00:00:00:02", "laptop", "127.0.2.2").await;
    let tablet = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    let laptop = format!("/api/v1/devices/{}", laptop["id"].as_str().unwrap());

    assert_eq!(on_the_tablet.patch(&laptop, json!({ "spec": { "paused": true } })).await.0, 200);
    assert_eq!(on_the_tablet.patch(&laptop, json!({ "spec": { "group": "visitors" } })).await.0, 200);
    assert_eq!(on_the_laptop.patch(&tablet, json!({ "spec": { "paused": true } })).await.0, 200);
    assert_eq!(core.patch(&tablet, json!({ "spec": { "group": "home" } })).await.0, 200, "from no device");
}

#[tokio::test]
async fn on_the_devices_step_the_device_driving_setup_can_not_move_itself() {
    // Until Activate it has Home's access whatever its group, but from Activate on it would be cut off.
    let core = TestCore::start().await;
    let (tablet, mut on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    assert_eq!(on_the_tablet.save_password(crate::support::PASSWORD).await.0, 201);
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());

    let (status, refusal) = on_the_tablet.patch(&path, json!({ "spec": { "group": "untrusted" } })).await;

    assert_eq!((status, &refusal["code"]), (422, &json!("cuts_your_own_access")));
    assert_eq!(on_the_tablet.get(&path).await.1["spec"]["group"], "home");
}

#[tokio::test]
async fn a_device_reported_before_activate_is_in_home_and_stays_there_through_activate() {
    let mut core = TestCore::start().await;
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    assert_eq!(device["spec"]["group"], "home", "every device found during setup is in Home (#203)");
    assert_eq!(core.client.save_password(crate::support::PASSWORD).await.0, 201);

    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);

    let (status, after) = core.get(&path).await;
    assert_eq!(status, 200);
    assert_eq!(after["spec"]["group"], "home");
    assert_eq!(after["status"]["moving"], Value::Null, "Home's subnet is the one it was served from");
}
