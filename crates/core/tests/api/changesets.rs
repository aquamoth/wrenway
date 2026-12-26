//! Changesets at the HTTP level: rollback and the confirm window (`POST /revisions/{id}/rollback`, the
//! open window at `/changesets/pending`, its confirm, and the `confirm_window` topic), and several
//! operations at once (`POST /changesets`) and their preview (`POST /changesets/preview`). The mock
//! HAL's clock stands at 2030-01-01T00:00:00Z, so a risky change made then is pending until 00:01:30.

use serde_json::{Value, json};

use wrenway_hal::mock::Call;

use crate::support::{Client, Live, PASSWORD, TestCore};

const TABLET: &str = "02:00:00:00:00:01";

/// An activated appliance with the tablet moved to Home: revision 2.
async fn with_the_tablet_at_home(core: &TestCore) -> String {
    let tablet = core.report_lease(TABLET, "tablet").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "group": "home" } })).await.0, 200);
    path
}

/// A revision as clients see it, made by root through the web UI at `made_at`; `same_as_now` when the
/// appliance is as at it now, as at the newest.
fn by_root(id: &str, made_at: &str, summary: &str, same_as_now: bool) -> Value {
    let made_by = json!({ "account": "root", "via": "web" });
    json!({ "id": id, "status": { "made_at": made_at, "made_by": made_by, "summary": summary, "same_as_now": same_as_now } })
}

/// The newest revision the `revisions` topic sent among `heard`: it sends them all again with each new one.
fn newest_heard(heard: &[Value]) -> &Value {
    let sent =
        heard.iter().find(|m| m["topic"] == "revisions" && m["kind"] == "snapshot").expect("the revisions were sent");
    &sent["items"][0]
}

/// The window the rollback to revision 1 opens, as revision 3.
fn rollback_window() -> Value {
    json!({
        "id": "3",
        "status": {
            "revisions": [by_root("3", "2030-01-01T00:00:00Z", "Rolled back to revision 1", true)],
            "reverts_to": "2",
            "confirm_seconds": 90,
            "deadline": "2030-01-01T00:01:30+00:00"
        }
    })
}

/// The groups the HAL was last handed in its reachability area, each with its devices.
fn routed(core: &TestCore) -> Vec<(String, Vec<String>)> {
    core.mock.reachability().unwrap().groups.into_iter().map(|g| (g.id, g.devices)).collect()
}

fn in_group(group: &str) -> Vec<(String, Vec<String>)> {
    ["home", "visitors", "untrusted", "infrastructure"]
        .iter()
        .map(|id| (id.to_string(), if *id == group { vec![TABLET.to_string()] } else { vec![] }))
        .collect()
}

#[tokio::test]
async fn a_rollback_hands_the_hal_that_revisions_state_and_answers_the_window_every_subscriber_hears_open() {
    let core = TestCore::activated().await;
    let tablet = with_the_tablet_at_home(&core).await;
    let mut live = core.live().await;
    live.subscribe("confirm_window").await;
    assert_eq!(live.next().await, json!({ "topic": "confirm_window", "kind": "snapshot", "items": [] }));

    let answer = core.post("/api/v1/revisions/1/rollback", json!({})).await;

    assert_eq!(answer, (201, rollback_window()));
    assert_eq!(live.next().await, json!({ "topic": "confirm_window", "kind": "changed", "item": rollback_window() }));
    assert_eq!(core.get("/api/v1/changesets/pending").await, (200, rollback_window()));
    assert_eq!(routed(&core), in_group("untrusted"));
    assert_eq!(core.get(&tablet).await.1["spec"]["group"], "untrusted");
}

#[tokio::test]
async fn a_confirm_names_the_window_and_every_subscriber_hears_it_close() {
    let core = TestCore::activated().await;
    with_the_tablet_at_home(&core).await;
    core.post("/api/v1/revisions/1/rollback", json!({})).await;
    let mut live = core.live().await;
    live.subscribe("confirm_window").await;
    live.next().await;

    let confirmed = core.post("/api/v1/changesets/pending/confirm", json!({ "id": "3" })).await;

    assert_eq!(confirmed, (204, Value::Null));
    assert_eq!(live.next().await, json!({ "topic": "confirm_window", "kind": "snapshot", "items": [] }));
    let nothing = json!({ "code": "not_pending", "message": "No change is pending." });
    assert_eq!(core.get("/api/v1/changesets/pending").await, (404, nothing));
    let again = core.post("/api/v1/changesets/pending/confirm", json!({ "id": "3" })).await;
    let gone =
        json!({ "code": "not_pending", "message": "No change is pending in window 3: it was confirmed or reverted." });
    assert_eq!(again, (404, gone));
    core.mock.jump_to("2030-01-01T00:05:00Z".parse().unwrap());
    let (_, revisions) = core.get("/api/v1/revisions").await;
    assert_eq!(revisions["items"][0]["status"]["summary"], "Rolled back to revision 1", "nothing reverted");
    assert_eq!(routed(&core), in_group("untrusted"));
}

#[tokio::test]
async fn with_no_confirm_it_reverts_at_its_deadline_by_the_hals_clock_and_every_client_hears_it() {
    let core = TestCore::activated().await;
    with_the_tablet_at_home(&core).await;
    core.post("/api/v1/revisions/1/rollback", json!({})).await;
    let (mut first, mut second) = (core.live().await, core.live().await);
    for live in [&mut first, &mut second] {
        live.subscribe("confirm_window").await;
        live.next().await;
        live.subscribe("revisions").await;
        live.next().await;
    }

    core.mock.jump_to("2030-01-01T00:01:30Z".parse().unwrap());

    let revert = json!({
        "id": "4",
        "status": { "made_at": "2030-01-01T00:01:30Z", "made_by": null, "summary": "Reverted revision 3: nobody confirmed it", "same_as_now": true }
    });
    for live in [&mut first, &mut second] {
        let heard = [live.next().await, live.next().await];
        assert_eq!(newest_heard(&heard), &revert, "{heard:?}");
        assert!(heard.contains(&json!({ "topic": "confirm_window", "kind": "snapshot", "items": [] })), "{heard:?}");
    }
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
    assert_eq!(routed(&core), in_group("home"));
}

#[tokio::test]
async fn a_revert_leaves_a_notice_that_every_client_hears_until_one_dismisses_it_signed_in() {
    let core = TestCore::activated().await;
    with_the_tablet_at_home(&core).await;
    assert_eq!(core.get("/api/v1/changesets/reverted").await.0, 404, "nothing reverted yet");
    core.post("/api/v1/revisions/1/rollback", json!({})).await;
    let (mut first, mut second) = (core.live().await, core.live().await);
    for live in [&mut first, &mut second] {
        live.subscribe("revert_notice").await;
        assert_eq!(live.next().await, json!({ "topic": "revert_notice", "kind": "snapshot", "items": [] }));
    }

    core.mock.jump_to("2030-01-01T00:01:30Z".parse().unwrap());

    let notice = json!({ "status": { "summary": "Rolled back to revision 1", "confirm_seconds": 90, "reverted_at": "2030-01-01T00:01:30Z", "wifi_refused": null } });
    for live in [&mut first, &mut second] {
        assert_eq!(live.next().await, json!({ "topic": "revert_notice", "kind": "snapshot", "items": [notice] }));
    }
    assert_eq!(core.get("/api/v1/changesets/reverted").await, (200, notice));
    let (status, refused) = core.anonymous().delete("/api/v1/changesets/reverted").await;
    assert_eq!((status, refused["code"].as_str()), (401, Some("not_signed_in")), "only someone signed in");

    assert_eq!(core.delete("/api/v1/changesets/reverted").await.0, 204);

    for live in [&mut first, &mut second] {
        assert_eq!(live.next().await, json!({ "topic": "revert_notice", "kind": "snapshot", "items": [] }));
    }
    assert_eq!(core.get("/api/v1/changesets/reverted").await.0, 404);
    assert_eq!(core.delete("/api/v1/changesets/reverted").await.0, 204, "dismissed twice, as by two pages at once");
}

#[tokio::test]
async fn a_change_to_the_wan_or_to_a_groups_management_access_goes_through_the_window_too() {
    let core = TestCore::activated().await;

    assert_eq!(core.patch("/api/v1/wans/1", json!({ "spec": { "port": 4 } })).await.0, 200);

    let (status, window) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(
        (status, &window["status"]["revisions"][0]["status"]["summary"]),
        (200, &json!("Set the WAN to port 4"))
    );
    assert_eq!(core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await.0, 204);
    office_reaches_the_management(&core).await;

    let (status, home) = core.patch("/api/v1/groups/home", json!({ "spec": { "management": false } })).await;

    assert_eq!((status, &home["spec"]["management"]), (200, &json!(false)));
    assert!(!core.mock.reachability().unwrap().groups[0].management, "applied at once");
    let (_, window) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(
        window["status"]["revisions"][0]["status"]["summary"],
        "Turned off management access for access group \"Home\""
    );
    core.mock.jump_to("2030-01-01T00:01:30Z".parse().unwrap());
    let home = core.get_until("/api/v1/groups/home", |home| home["spec"]["management"] == true).await;
    assert_eq!(home["spec"]["management"], true, "reverted");
    assert!(core.mock.reachability().unwrap().groups[0].management);
    assert_eq!(core.get("/api/v1/wans/1").await.1["spec"]["port"], 4, "the confirmed WAN stays");
}

/// Gives a group of the owner's own, Office, management access and confirms it, so that Home's may be
/// turned off: two revisions.
async fn office_reaches_the_management(core: &TestCore) {
    let office = json!({ "spec": { "name": "Office", "management": true } });
    assert_eq!(core.post("/api/v1/groups", office).await.0, 201);
    let (_, window) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await.0, 204);
}

#[tokio::test]
async fn the_last_group_that_reaches_the_management_keeps_it() {
    let core = TestCore::activated().await;

    let (status, refused) = core.patch("/api/v1/groups/home", json!({ "spec": { "management": false } })).await;

    assert_eq!(
        (status, refused),
        (422, json!({ "code": "last_management", "message": "One access group has to reach the router." }))
    );
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
}

/// Another browser, signed in with a session of its own.
async fn another_client(core: &TestCore) -> Client {
    let mut other = core.anonymous();
    assert_eq!(other.sign_in(PASSWORD).await.0, 204);
    other
}

/// Both clients' live sockets, each subscribed to every topic in `topics`, with its snapshot read.
async fn both_following(first: &Client, second: &Client, topics: &[&str]) -> [Live; 2] {
    let mut both = [first.live().await, second.live().await];
    for live in &mut both {
        for topic in topics {
            live.subscribe(topic).await;
            live.next().await;
        }
    }
    both
}

/// The window after the rollback to revision 1 (revision 3) was joined by Home renamed "Family"
/// (revision 4) at 00:01:00, from another client.
fn joined_window() -> Value {
    json!({
        "id": "3",
        "status": {
            "revisions": [
                by_root("3", "2030-01-01T00:00:00Z", "Rolled back to revision 1", false),
                by_root("4", "2030-01-01T00:01:00Z", "Renamed access group \"Home\" to \"Family\"", true)
            ],
            "reverts_to": "2",
            "confirm_seconds": 90,
            "deadline": "2030-01-01T00:02:30+00:00"
        }
    })
}

#[tokio::test]
async fn a_change_another_client_makes_while_one_is_pending_joins_the_window_and_a_confirm_keeps_both() {
    let core = TestCore::activated().await;
    let tablet = with_the_tablet_at_home(&core).await;
    let other = another_client(&core).await;
    assert_eq!(core.post("/api/v1/revisions/1/rollback", json!({})).await.0, 201);
    let mut live = both_following(&core.client, &other, &["confirm_window"]).await;
    core.mock.set_time("2030-01-01T00:01:00Z".parse().unwrap());

    let (status, home) = other.patch("/api/v1/groups/home", json!({ "spec": { "name": "Family" } })).await;

    assert_eq!((status, &home["spec"]["name"]), (200, &json!("Family")), "applied at once, not refused");
    for live in &mut live {
        assert_eq!(live.next().await, json!({ "topic": "confirm_window", "kind": "changed", "item": joined_window() }));
    }
    assert_eq!(other.get("/api/v1/changesets/pending").await, (200, joined_window()));

    // The client that made the rollback confirms the window it was answered, and every change in it stays.
    assert_eq!(core.post("/api/v1/changesets/pending/confirm", json!({ "id": "3", "revision": "4" })).await.0, 204);

    for live in &mut live {
        assert_eq!(live.next().await, json!({ "topic": "confirm_window", "kind": "snapshot", "items": [] }));
    }
    core.mock.jump_to("2030-01-01T00:05:00Z".parse().unwrap());
    let (_, revisions) = other.get("/api/v1/revisions").await;
    assert_eq!(
        revisions["items"][0]["status"]["summary"], "Renamed access group \"Home\" to \"Family\"",
        "nothing reverted"
    );
    assert_eq!(other.get("/api/v1/groups/home").await.1["spec"]["name"], "Family");
    assert_eq!(other.get(&tablet).await.1["spec"]["group"], "untrusted");
}

#[tokio::test]
async fn with_no_confirm_every_change_in_the_window_reverts_together_at_its_last_deadline_and_both_clients_hear_one_revert()
 {
    let core = TestCore::activated().await;
    let tablet = with_the_tablet_at_home(&core).await;
    let other = another_client(&core).await;
    core.post("/api/v1/revisions/1/rollback", json!({})).await;
    core.mock.set_time("2030-01-01T00:01:00Z".parse().unwrap());
    other.patch("/api/v1/groups/home", json!({ "spec": { "name": "Family" } })).await;
    let [mut first, mut second] = both_following(&core.client, &other, &["revisions", "confirm_window"]).await;

    // The rollback's own deadline passes: the rename restarted the 90 seconds.
    core.mock.jump_to("2030-01-01T00:01:30Z".parse().unwrap());
    assert!(first.is_quiet().await && second.is_quiet().await, "nothing reverts yet");
    assert_eq!(core.get("/api/v1/changesets/pending").await, (200, joined_window()));

    core.mock.jump_to("2030-01-01T00:02:30Z".parse().unwrap());

    let revert = json!({
        "id": "5",
        "status": {
            "made_at": "2030-01-01T00:02:30Z",
            "made_by": null,
            "summary": "Reverted revisions 3 and 4: nobody confirmed them",
            "same_as_now": true
        }
    });
    for live in [&mut first, &mut second] {
        let heard = [live.next().await, live.next().await];
        assert_eq!(newest_heard(&heard), &revert, "{heard:?}");
        assert!(heard.contains(&json!({ "topic": "confirm_window", "kind": "snapshot", "items": [] })), "{heard:?}");
        assert!(live.is_quiet().await, "one revert, for both changes");
    }
    assert_eq!(other.get("/api/v1/groups/home").await.1["spec"]["name"], "Home");
    assert_eq!(other.get(&tablet).await.1["spec"]["group"], "home");
    assert_eq!(routed(&core), in_group("home"));
}

#[tokio::test]
async fn a_rollback_to_a_revision_there_is_not_or_to_where_it_is_is_refused_and_so_is_one_from_nobody() {
    let core = TestCore::activated().await;
    with_the_tablet_at_home(&core).await;

    let (missing, missing_error) = core.post("/api/v1/revisions/9/rollback", json!({})).await;
    let (there, there_error) = core.post("/api/v1/revisions/2/rollback", json!({})).await;
    let (nobody, _) = core.anonymous().post("/api/v1/revisions/1/rollback", json!({})).await;
    let (unreadable, _) = core.post("/api/v1/revisions/latest/rollback", json!({})).await;

    assert_eq!((missing, missing_error["code"].as_str()), (404, Some("no_such_revision")));
    assert_eq!((there, there_error["code"].as_str()), (422, Some("already_there")));
    assert_eq!(nobody, 401);
    assert_eq!(unreadable, 400);
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
}

#[tokio::test]
async fn a_change_pending_when_the_core_stops_is_reverted_when_it_starts() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let tablet = {
        let mut core = TestCore::start_on(&db).await;
        core.client.save_password(PASSWORD).await;
        assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
        let tablet = with_the_tablet_at_home(&core).await;
        assert_eq!(core.post("/api/v1/revisions/1/rollback", json!({})).await.0, 201);
        tablet
    };

    let mut core = TestCore::start_on(&db).await;
    core.client.sign_in(PASSWORD).await;

    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
    assert_eq!(core.get(&tablet).await.1["spec"]["group"], "home");
    assert_eq!(routed(&core), in_group("home"));
    let (_, revisions) = core.get("/api/v1/revisions").await;
    assert_eq!(
        revisions["items"][0]["status"]["summary"],
        "Reverted revision 3: the appliance restarted before it was confirmed"
    );
    let (_, notice) = core.get("/api/v1/changesets/reverted").await;
    assert_eq!(notice["status"]["summary"], "Rolled back to revision 1", "{notice}");
}

// ---- changesets: several operations at once, and their preview ----

/// A changeset of these operations, as a client sends it.
fn changeset(operations: Value) -> Value {
    json!({ "spec": { "operations": operations } })
}

#[tokio::test]
async fn a_changeset_applies_all_its_operations_as_one_revision_and_every_subscriber_hears_them() {
    let core = TestCore::activated().await;
    let tablet = core.report_lease(TABLET, "tablet").await;
    let id = tablet["id"].as_str().unwrap();
    let mut live = core.live().await;
    live.subscribe("devices").await;
    live.next().await;

    let (status, applied) = core
        .post(
            "/api/v1/changesets",
            changeset(json!([
                { "op": "update_device", "id": id, "spec": { "name": "Kitchen tablet", "group": "home" } },
                { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
                { "op": "create_schedule", "spec": {
                    "name": "Lunch", "groups": ["home"], "blocks": [{ "days": ["monday"], "start": "11:00", "end": "13:00" }]
                } },
            ])),
        )
        .await;

    let summary = "Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home; \
                   Paused access group \"Visitors\"; Created schedule \"Lunch\"";
    let revision = by_root("2", "2030-01-01T00:00:00Z", summary, true);
    assert_eq!((status, &applied["status"]), (201, &json!({ "revision": revision, "pending": null })));
    let (_, revisions) = core.get("/api/v1/revisions").await;
    assert_eq!(revisions["items"].as_array().unwrap().len(), 2, "one revision for them all");
    assert_eq!(revisions["items"][0], revision);
    let heard = live.next().await;
    assert_eq!((&heard["kind"], &heard["item"]["spec"]["name"]), (&json!("changed"), &json!("Kitchen tablet")));
    assert_eq!(core.get("/api/v1/groups/visitors").await.1["spec"]["paused"], true);
    assert_eq!(core.get("/api/v1/schedules/1").await.1["spec"]["name"], "Lunch");
    assert_eq!(routed(&core), in_group("home"));
}

#[tokio::test]
async fn a_changeset_with_one_operation_that_can_not_be_made_changes_nothing_and_names_it() {
    let core = TestCore::activated().await;
    let tablet = core.report_lease(TABLET, "tablet").await;
    let id = tablet["id"].as_str().unwrap();
    let operations = json!([
        { "op": "update_device", "id": id, "spec": { "group": "home" } },
        { "op": "update_device", "id": "9", "spec": { "name": "Phone" } },
    ]);

    let applied = core.post("/api/v1/changesets", changeset(operations.clone())).await;
    let previewed = core.post("/api/v1/changesets/preview", changeset(operations.clone())).await;
    let unreadable = core.post("/api/v1/changesets", changeset(json!([{ "op": "reboot" }]))).await;
    let (nobody, _) = core.anonymous().post("/api/v1/changesets", changeset(operations)).await;

    let missing = json!({ "code": "no_such_device", "message": "Operation 2: There is no device 9." });
    assert_eq!(applied, (404, missing.clone()));
    assert_eq!(previewed, (404, missing));
    assert_eq!((unreadable.0, unreadable.1["code"].as_str()), (422, Some("invalid_request")));
    assert_eq!(nobody, 401);
    assert_eq!(core.get(&format!("/api/v1/devices/{id}")).await.1["spec"]["group"], "untrusted");
    assert_eq!(core.get("/api/v1/revisions").await.1["items"].as_array().unwrap().len(), 1);
    assert_eq!(routed(&core), in_group("untrusted"));
}

#[tokio::test]
async fn a_preview_answers_the_diff_and_the_revision_it_was_made_against_and_changes_nothing() {
    let core = TestCore::activated().await;
    let tablet = core.report_lease(TABLET, "tablet").await;
    let id = tablet["id"].as_str().unwrap();
    let operations =
        json!([{ "op": "update_device", "id": id, "spec": { "name": "Kitchen tablet", "group": "home" } }]);
    let calls = core.mock.calls().len();

    let (status, preview) = core.post("/api/v1/changesets/preview", changeset(operations.clone())).await;

    let mut after = tablet.clone();
    after["spec"] = json!({ "name": "Kitchen tablet", "group": "home", "paused": false });
    after["status"]["shown"] = json!(true);
    assert_eq!(status, 200);
    assert_eq!(
        preview,
        json!({
            "spec": { "operations": operations, "base": "1" },
            "status": {
                "summary": "Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home",
                "diff": [{ "resource": "devices", "id": id, "before": tablet, "after": after }],
                "warnings": [],
                "risky": false,
                "joins": null
            }
        })
    );
    assert_eq!(core.get(&format!("/api/v1/devices/{id}")).await.1, tablet, "nothing changed");
    assert_eq!(core.get("/api/v1/revisions").await.1["items"].as_array().unwrap().len(), 1);
    assert!(core.mock.calls()[calls..].iter().all(|call| *call == Call::Now), "the HAL was handed nothing");

    let (status, applied) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;

    assert_eq!((status, &applied["spec"]["base"]), (201, &json!("1")));
    assert_eq!(core.get(&format!("/api/v1/devices/{id}")).await.1, after);
}

#[tokio::test]
async fn applying_a_previewed_changeset_is_refused_when_something_it_touches_changed_in_between() {
    let core = TestCore::activated().await;
    let tablet = with_the_tablet_at_home(&core).await;
    let rename =
        json!([{ "op": "update_device", "id": tablet.rsplit('/').next(), "spec": { "name": "Kitchen tablet" } }]);
    let pause_visitors = json!([{ "op": "update_group", "id": "visitors", "spec": { "paused": true } }]);
    let (_, renaming) = core.post("/api/v1/changesets/preview", changeset(rename)).await;
    let (_, pausing) = core.post("/api/v1/changesets/preview", changeset(pause_visitors)).await;

    // Another client pauses the tablet in between: the rename touches it, pausing Visitors doesn't.
    assert_eq!(core.patch(&tablet, json!({ "spec": { "paused": true } })).await.0, 200);

    let stale = core.post("/api/v1/changesets", json!({ "spec": renaming["spec"] })).await;
    let applied = core.post("/api/v1/changesets", json!({ "spec": pausing["spec"] })).await;

    let refused = json!({
        "code": "changed_since_preview",
        "message": format!("Device {} changed since this changeset was previewed at revision 2: preview it again.", tablet.rsplit('/').next().unwrap())
    });
    assert_eq!(stale, (409, refused));
    assert_eq!(core.get(&tablet).await.1["spec"]["name"], "tablet");
    assert_eq!(applied.0, 201);
    assert_eq!(core.get("/api/v1/groups/visitors").await.1["spec"]["paused"], true);
    let gone = json!({ "spec": { "operations": [], "base": "9" } });
    assert_eq!(core.post("/api/v1/changesets", gone).await.1["code"], "no_such_revision");
}

/// An activated appliance with the tablet in Home, and a browser on it.
async fn on_the_tablet_at_home(core: &TestCore) -> Client {
    let (tablet, on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    let id = tablet["id"].as_str().unwrap();
    assert_eq!(core.patch(&format!("/api/v1/devices/{id}"), json!({ "spec": { "group": "home" } })).await.0, 200);
    on_the_tablet
}

#[tokio::test]
async fn a_changeset_that_cuts_the_callers_own_management_access_says_so_to_that_caller_alone() {
    let core = TestCore::activated().await;
    office_reaches_the_management(&core).await;
    let on_the_tablet = on_the_tablet_at_home(&core).await;
    let off = changeset(json!([{ "op": "update_group", "id": "home", "spec": { "management": false } }]));

    let (_, from_the_tablet) = on_the_tablet.post("/api/v1/changesets/preview", off.clone()).await;
    let (_, from_elsewhere) = core.post("/api/v1/changesets/preview", off).await;

    let codes = |preview: &Value| {
        preview["status"]["warnings"].as_array().unwrap().iter().map(|w| w["code"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(from_the_tablet["status"]["risky"], true);
    assert_eq!(codes(&from_the_tablet), ["cuts_your_management_access", "management_access"]);
    assert_eq!(codes(&from_elsewhere), ["management_access"]);

    let (status, applied) = on_the_tablet.post("/api/v1/changesets", json!({ "spec": from_the_tablet["spec"] })).await;
    assert_eq!((status, &applied["status"]["pending"]["id"]), (201, &json!("4")), "it opens the window");
}

#[tokio::test]
async fn a_changeset_that_pauses_or_moves_the_callers_device_is_refused_for_that_caller_alone() {
    let core = TestCore::activated().await;
    let on_the_tablet = on_the_tablet_at_home(&core).await;
    let pause_home = changeset(json!([
        { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
        { "op": "update_group", "id": "home", "spec": { "paused": true } },
    ]));
    let refusal = json!({
        "code": "cuts_your_own_access",
        "message": "The device you are using, \"tablet\", is in access group \"Home\": pausing the group would cut \
                    you off, so you can't pause it."
    });

    assert_eq!(on_the_tablet.post("/api/v1/changesets/preview", pause_home.clone()).await, (422, refusal.clone()));
    assert_eq!(on_the_tablet.post("/api/v1/changesets", pause_home.clone()).await, (422, refusal));
    assert_eq!(core.get("/api/v1/groups/visitors").await.1["spec"]["paused"], false, "all or none");

    assert_eq!(core.post("/api/v1/changesets", pause_home).await.0, 201, "from no device");
}

/// A rollback returns to a setup that worked once, so it may move or pause the caller's own device:
/// it goes through the confirm window, as every rollback does, and reverts unless confirmed.
#[tokio::test]
async fn a_rollback_that_moves_the_callers_device_is_made_and_pending() {
    let core = TestCore::activated().await;
    let on_the_tablet = on_the_tablet_at_home(&core).await;

    // At revision 1 nobody had moved the tablet yet: it was in Untrusted.
    let (status, window) = on_the_tablet.post("/api/v1/revisions/1/rollback", json!({})).await;

    assert_eq!((status, &window["status"]["reverts_to"]), (201, &json!("2")), "{window}");
    assert_eq!(routed(&core), in_group("untrusted"));
}

#[tokio::test]
async fn a_preview_from_a_device_marks_it_in_the_diff() {
    let core = TestCore::start().await;
    let (tablet, on_the_tablet) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    let rename =
        changeset(json!([{ "op": "update_device", "id": tablet["id"], "spec": { "name": "Kitchen tablet" } }]));

    let (_, preview) = on_the_tablet.post("/api/v1/changesets/preview", rename).await;

    let difference = &preview["status"]["diff"][0];
    assert_eq!(
        (&difference["before"]["status"]["this_device"], &difference["after"]["status"]["this_device"]),
        (&json!(true), &json!(true))
    );
}

/// Over HTTP, a changeset is risky too for what may cut off others, such as turning off Home's
/// management access.
#[tokio::test]
async fn a_changeset_that_may_cut_management_access_is_risky_in_its_preview_and_opens_the_window_when_applied() {
    let core = TestCore::activated().await;
    office_reaches_the_management(&core).await;
    let off = changeset(json!([
        { "op": "update_group", "id": "home", "spec": { "name": "Family", "management": false } },
    ]));

    let (_, preview) = core.post("/api/v1/changesets/preview", off).await;

    assert_eq!(preview["status"]["risky"], true);
    assert_eq!(
        preview["status"]["warnings"],
        json!([{
            "code": "management_access",
            "message": "Turns off management access for access group \"Home\": its devices would no longer reach this \
                        appliance's web UI and API."
        }])
    );
    let mut live = core.live().await;
    live.subscribe("confirm_window").await;
    live.next().await;

    let (status, applied) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;

    let summary = "Renamed access group \"Home\" to \"Family\" and turned off its management access";
    let window = json!({
        "id": "3",
        "status": {
            "revisions": [by_root("3", "2030-01-01T00:00:00Z", summary, true)],
            "reverts_to": "2",
            "confirm_seconds": 90,
            "deadline": "2030-01-01T00:01:30+00:00"
        }
    });
    assert_eq!((status, &applied["status"]["pending"]), (201, &window));
    assert!(!core.mock.reachability().unwrap().groups[0].management, "applied at once");
    assert_eq!(live.next().await, json!({ "topic": "confirm_window", "kind": "changed", "item": window }));
    assert_eq!(core.post("/api/v1/changesets/pending/confirm", json!({ "id": "3" })).await.0, 204);
    core.mock.jump_to("2030-01-01T00:05:00Z".parse().unwrap());
    assert_eq!(core.get("/api/v1/groups/home").await.1["spec"]["management"], false, "confirmed: it stays");
}

#[tokio::test]
async fn a_change_that_comes_after_the_deadline_before_the_hal_said_so_is_refused_and_the_window_reverts() {
    let core = TestCore::activated().await;
    let tablet = with_the_tablet_at_home(&core).await;
    core.post("/api/v1/revisions/1/rollback", json!({})).await;
    // The deadline passes by the HAL's clock, and its reading hasn't reached the core yet.
    core.mock.set_time("2030-01-01T00:01:31Z".parse().unwrap());

    let (status, refused) = core.patch("/api/v1/groups/home", json!({ "spec": { "name": "Family" } })).await;

    assert_eq!((status, refused["code"].as_str()), (409, Some("reverted")));
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 404);
    let (_, revisions) = core.get("/api/v1/revisions").await;
    assert_eq!(revisions["items"][0]["status"]["summary"], "Reverted revision 3: nobody confirmed it");
    assert_eq!(core.get("/api/v1/groups/home").await.1["spec"]["name"], "Home");
    assert_eq!(core.get(&tablet).await.1["spec"]["group"], "home");
    assert_eq!(routed(&core), in_group("home"));
}

#[tokio::test]
async fn a_changeset_applied_while_a_change_is_pending_joins_its_window_and_one_that_comes_too_late_is_refused() {
    let core = TestCore::activated().await;
    with_the_tablet_at_home(&core).await;
    core.post("/api/v1/revisions/1/rollback", json!({})).await;
    let rename_home = changeset(json!([{ "op": "update_group", "id": "home", "spec": { "name": "Family" } }]));

    let (_, preview) = core.post("/api/v1/changesets/preview", rename_home).await;
    let (status, applied) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;

    assert_eq!((&preview["status"]["risky"], &preview["status"]["joins"]["id"]), (&json!(false), &json!("3")));
    assert_eq!(status, 201);
    let window = &applied["status"]["pending"];
    let summaries: Vec<&Value> =
        window["status"]["revisions"].as_array().unwrap().iter().map(|r| &r["status"]["summary"]).collect();
    assert_eq!(window["id"], "3");
    assert_eq!(summaries, [&json!("Rolled back to revision 1"), &json!("Renamed access group \"Home\" to \"Family\"")]);
    assert_eq!(core.get("/api/v1/changesets/pending").await.1, *window);

    // The deadline passes by the HAL's clock, and its reading hasn't reached the core yet.
    core.mock.set_time("2030-01-01T00:01:31Z".parse().unwrap());
    let pause = changeset(json!([{ "op": "update_group", "id": "visitors", "spec": { "paused": true } }]));
    let (status, refused) = core.post("/api/v1/changesets", pause).await;

    assert_eq!((status, refused["code"].as_str()), (409, Some("reverted")));
    assert_eq!(core.get("/api/v1/groups/home").await.1["spec"]["name"], "Home", "reverted with the window");
    assert_eq!(core.get("/api/v1/groups/visitors").await.1["spec"]["paused"], false);
}

#[tokio::test]
async fn only_the_callers_device_lists_the_exact_lockout_refusals_and_follows_group_changes() {
    let core = TestCore::activated().await;
    let (tablet, browser) = core.device_browser(TABLET, "tablet", "127.0.2.1").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    core.patch(&path, json!({"spec":{"group":"home"}})).await;
    assert!(core.get(&path).await.1["status"]["lockout"].is_null());
    let mut live = browser.live().await;
    live.subscribe("devices").await;
    let snapshot = live.next().await;
    let why = &snapshot["items"][0]["status"]["lockout"];
    assert_eq!(why, &browser.get(&path).await.1["status"]["lockout"]);
    assert!(why["move_to"]["home"].is_null());
    assert!(why["pause_group"]["visitors"].is_null());
    let pause = json!({"spec":{"paused":true}});
    for (reason, (status, refusal)) in [
        (&why["pause"], browser.patch(&path, pause.clone()).await),
        (&why["pause_group"]["home"], browser.patch("/api/v1/groups/home", pause.clone()).await),
        (&why["move_to"]["visitors"], browser.patch(&path, json!({"spec":{"group":"visitors"}})).await),
        (&why["forget"], browser.delete(&path).await),
    ] {
        assert_eq!(status, 422);
        assert_eq!(reason, &refusal["message"]);
    }
    core.patch("/api/v1/groups/home", pause).await;
    let changed = live.next().await;
    assert_eq!(changed["item"]["status"]["lockout"]["pause_group"], json!({}), "resuming is allowed");
}

#[tokio::test]
async fn a_confirm_cannot_keep_a_revision_the_hal_has_not_taken() {
    let core = TestCore::activated().await;
    with_the_tablet_at_home(&core).await;
    core.mock.set_failing(true);
    let (status, window) = core.post("/api/v1/revisions/1/rollback", json!({})).await;
    assert_eq!(status, 201);
    assert_eq!(routed(&core), in_group("home"));
    let (status, refusal) = core.post("/api/v1/changesets/pending/confirm", json!({"id":window["id"]})).await;
    assert_eq!(status, 409);
    assert_eq!(refusal["code"], "applying");
    assert_eq!(core.get("/api/v1/changesets/pending").await.1, window);
}

#[tokio::test]
async fn a_probe_before_a_join_cannot_confirm_it_even_with_an_unchanged_deadline() {
    let core = TestCore::activated().await;
    let tablet = with_the_tablet_at_home(&core).await;
    let (_, window) = core.post("/api/v1/revisions/1/rollback", json!({})).await;
    assert_eq!(core.patch(&tablet, json!({"spec":{"name":"desk"}})).await.0, 200);
    let (_, joined) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(window["id"], joined["id"]);
    assert_eq!(window["status"]["deadline"], joined["status"]["deadline"]);
    assert_eq!(joined["status"]["revisions"][1]["id"], "4");
    let (status, refusal) = core.post("/api/v1/changesets/pending/confirm", json!({"id":window["id"]})).await;
    assert_eq!(status, 409);
    assert_eq!(refusal["code"], "stale_revision");
    assert_eq!(core.get("/api/v1/changesets/pending").await.1, joined);
}

#[tokio::test]
async fn the_browser_can_wait_for_handover_before_opening_its_probe() {
    let core = TestCore::activated().await;
    with_the_tablet_at_home(&core).await;
    core.mock.set_failing(true);
    core.post("/api/v1/revisions/1/rollback", json!({})).await;
    assert_eq!(core.get("/api/v1/changesets/pending?for_probe=true").await.0, 409);
}
