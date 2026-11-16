use serde_json::{Value, json};

use crate::support::{PASSWORD, TestCore};

/// A revision as the list has it: when (the mock HAL's clock stands at 2030-01-01T00:00:00Z), who
/// (root, through the web UI) and what changed. Never the whole state it holds.
fn revision(id: &str, summary: &str) -> Value {
    json!({
        "id": id,
        "status": {
            "made_at": "2030-01-01T00:00:00Z",
            "made_by": { "account": "root", "via": "web" },
            "summary": summary
        }
    })
}

/// An activated appliance with a device, `tablet`, renamed, and Home renamed: three revisions.
async fn with_three_revisions(core: &TestCore) {
    let tablet = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "name": "Kitchen tablet" } })).await.0, 200);
    assert_eq!(core.patch("/api/v1/groups/home", json!({ "spec": { "name": "Family" } })).await.0, 200);
}

fn three_revisions_newest_first() -> Vec<Value> {
    vec![
        revision("3", "Renamed access group \"Home\" to \"Family\""),
        revision("2", "Renamed device \"tablet\" to \"Kitchen tablet\""),
        revision("1", "Activated"),
    ]
}

#[tokio::test]
async fn before_activate_there_are_no_revisions() {
    let core = TestCore::signed_in().await;

    assert_eq!(core.get("/api/v1/revisions").await, (200, json!({ "items": [] })));
}

#[tokio::test]
async fn the_revisions_are_listed_newest_first_with_when_who_and_what_changed() {
    let core = TestCore::activated().await;
    with_three_revisions(&core).await;

    let answer = core.get("/api/v1/revisions").await;

    assert_eq!(answer, (200, json!({ "items": three_revisions_newest_first() })));
}

#[tokio::test]
async fn before_a_revision_lists_the_ones_older_than_it() {
    let core = TestCore::activated().await;
    with_three_revisions(&core).await;

    let (status, older) = core.get("/api/v1/revisions?before=3").await;
    let (_, none) = core.get("/api/v1/revisions?before=1").await;

    assert_eq!((status, &older["items"]), (200, &json!(three_revisions_newest_first()[1..])));
    assert_eq!(none, json!({ "items": [] }));
}

#[tokio::test]
async fn a_revision_that_is_not_a_number_is_refused() {
    let core = TestCore::activated().await;

    let (status, error) = core.get("/api/v1/revisions?before=latest").await;

    assert_eq!((status, &error["code"]), (400, &json!("invalid_request")));
}

#[tokio::test]
async fn the_revisions_need_a_session() {
    let core = TestCore::activated().await;

    let (status, error) = core.anonymous().get("/api/v1/revisions").await;

    assert_eq!((status, &error["code"]), (401, &json!("not_signed_in")));
}

#[tokio::test]
async fn the_revisions_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    core.client.save_password(PASSWORD).await;
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    with_three_revisions(&core).await;
    let session = core.client.session.clone();
    drop(core);

    let mut restarted = TestCore::start_on(&db).await;
    restarted.client.session = session;

    assert_eq!(restarted.get("/api/v1/revisions").await, (200, json!({ "items": three_revisions_newest_first() })));
}

#[tokio::test]
async fn a_subscription_sends_the_revisions_newest_first_and_then_each_new_one() {
    let core = TestCore::activated().await;
    let tablet = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let mut live = core.live().await;

    live.subscribe("revisions").await;
    assert_eq!(
        live.next().await,
        json!({ "topic": "revisions", "kind": "snapshot", "items": [revision("1", "Activated")] })
    );

    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    core.patch(&path, json!({ "spec": { "group": "home" } })).await;

    let new = revision("2", "Moved device \"tablet\" to Home");
    assert_eq!(live.next().await, json!({ "topic": "revisions", "kind": "changed", "item": new }));
    assert!(live.is_quiet().await, "nothing else for this topic");
}
