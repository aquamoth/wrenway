//! A device's and an access group's icon (#223): set and taken away over `PATCH`, a revision once
//! activated, and a name of the wrong form refused.

use serde_json::{Value, json};

use crate::support::TestCore;

/// The summary of each revision, newest first.
async fn summaries(core: &TestCore) -> Vec<String> {
    let (_, revisions) = core.get("/api/v1/revisions").await;
    revisions["items"].as_array().unwrap().iter().map(|r| r["status"]["summary"].as_str().unwrap().into()).collect()
}

#[tokio::test]
async fn a_devices_icon_is_set_kept_and_taken_away_and_each_is_a_revision() {
    let core = TestCore::activated().await;
    let tablet = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());

    let (status, set) = core.patch(&path, json!({ "spec": { "icon": "tabler:device-tablet" } })).await;
    assert_eq!(
        (status, &set["spec"]),
        (200, &json!({ "name": "tablet", "group": "untrusted", "paused": false, "icon": "tabler:device-tablet" }))
    );
    assert_eq!(core.get(&path).await, (200, set));

    let (status, renamed) = core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await;
    assert_eq!((status, &renamed["spec"]["icon"]), (200, &json!("tabler:device-tablet")), "left out, it stays");

    let (status, cleared) = core.patch(&path, json!({ "spec": { "icon": null } })).await;
    assert_eq!(
        (status, &cleared["spec"]),
        (200, &json!({ "name": "Kitchen tablet", "group": "untrusted", "paused": false }))
    );

    assert_eq!(
        summaries(&core).await[..3],
        [
            "Gave device \"Kitchen tablet\" its default icon",
            "Renamed device \"tablet\" to \"Kitchen tablet\"",
            "Changed the icon of device \"tablet\"",
        ]
    );
}

#[tokio::test]
async fn a_groups_icon_is_set_and_taken_away_visitors_and_untrusted_included() {
    let core = TestCore::activated().await;

    for id in ["home", "visitors", "untrusted", "black_hole"] {
        let path = format!("/api/v1/groups/{id}");
        let (status, set) = core.patch(&path, json!({ "spec": { "icon": "tabler:users" } })).await;
        assert_eq!((status, &set["spec"]["icon"]), (200, &json!("tabler:users")), "{id}");
        assert_eq!(core.get(&path).await, (200, set));

        let (status, cleared) = core.patch(&path, json!({ "spec": { "icon": null } })).await;
        assert_eq!((status, cleared["spec"].get("icon")), (200, None), "{id}");
    }
    assert_eq!(
        summaries(&core).await[..2],
        ["Gave access group \"Black hole\" its default icon", "Changed the icon of access group \"Black hole\""]
    );
}

#[tokio::test]
async fn an_icon_named_in_another_form_is_refused_with_a_clear_message_and_changes_nothing() {
    let core = TestCore::start().await;
    let tablet = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let device = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    let refused = json!({
        "code": "invalid_icon",
        "message": "An icon is named tabler: and a Tabler icon's name, such as tabler:device-laptop, or upload: and an uploaded image's hash."
    });

    for (path, icon) in [(&device, json!("laptop")), (&"/api/v1/groups/home".to_string(), json!("tabler:Home"))] {
        let before = core.get(path).await;
        assert_eq!(core.patch(path, json!({ "spec": { "icon": icon } })).await, (422, refused.clone()), "{path}");
        assert_eq!(core.get(path).await, before);
    }
    let (status, error) = core.patch(&device, json!({ "spec": { "icon": 7 } })).await;
    assert_eq!((status, &error["code"]), (422, &json!("invalid_request")));
}

#[test]
fn the_openapi_document_says_what_a_valid_icon_is() {
    let document = serde_json::to_value(wrenway_core::api::openapi()).unwrap();
    let schemas = &document["components"]["schemas"];

    for patch in ["DeviceSpecPatch", "GroupSpecPatch"] {
        let icon: &Value = &schemas[patch]["properties"]["icon"];
        assert_eq!(icon["pattern"], "^(tabler:[a-z0-9]+(-[a-z0-9]+)*|upload:[0-9a-f]{64})$", "{patch}");
        assert_eq!(icon["maxLength"], 71, "{patch}");
        assert!(icon["description"].as_str().unwrap().contains("`null` takes the"), "{patch}");
    }
    for spec in ["DeviceSpec", "GroupSpec"] {
        assert!(schemas[spec]["properties"]["icon"].is_object(), "{spec}");
    }
}
