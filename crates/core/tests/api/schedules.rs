// The mock HAL's clock stands at 2030-01-01T00:00:00Z, a Tuesday, and tells UTC.
use serde_json::{Value, json};
use wrenway_hal::{InternetOff, InternetOffGroup, Time};

use crate::support::{TestCore, eventually};

/// A schedule's spec, every day from `start` to `end`, as a client writes it.
fn every_day(name: &str, groups: &[&str], start: &str, end: &str) -> Value {
    let days = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    json!({ "name": name, "groups": groups, "blocks": [{ "days": days, "start": start, "end": end }] })
}

/// A block of schedule 1 as clients get it, starting as scheduled.
fn block(start: &str, end: &str) -> Value {
    json!({ "schedule": "1", "start": start, "end": end, "scheduled_start": start })
}

fn off(groups: &[(&str, &str)]) -> Option<InternetOff> {
    let until = |t: &str| Some(Time(t.parse().unwrap()));
    Some(InternetOff {
        groups: groups.iter().map(|(id, t)| InternetOffGroup { id: (*id).into(), until: until(t) }).collect(),
    })
}

#[tokio::test]
async fn a_schedule_is_created_listed_and_read_by_its_id_with_its_next_block() {
    let core = TestCore::activated().await;

    let (status, created) =
        core.post("/api/v1/schedules", json!({ "spec": every_day(" Homework ", &["home"], "16:00", "18:00") })).await;

    let mut spec = every_day("Homework", &["home"], "16:00", "18:00");
    spec["active"] = true.into();
    let expected = json!({
        "id": "1",
        "spec": spec,
        "status": {
            "running": null,
            "next": block("2030-01-01T16:00:00+00:00", "2030-01-01T18:00:00+00:00"),
            "overrides": [],
        },
    });
    assert_eq!((status, &created), (201, &expected));
    assert_eq!(core.get("/api/v1/schedules").await, (200, json!({ "items": [expected.clone()] })));
    assert_eq!(core.get("/api/v1/schedules/1").await, (200, expected));
    let missing = json!({ "code": "no_such_schedule", "message": "There is no schedule 2." });
    assert_eq!(core.get("/api/v1/schedules/2").await, (404, missing.clone()));
    assert_eq!(core.patch("/api/v1/schedules/2", json!({ "spec": { "active": false } })).await, (404, missing.clone()));
    assert_eq!(core.delete("/api/v1/schedules/2").await, (404, missing));
}

#[tokio::test]
async fn a_schedule_that_can_not_be_made_is_refused() {
    let core = TestCore::activated().await;
    let refused = |code: &str| (422, Some(code.to_string()));
    let core = &core;
    let post = |spec: Value| async move {
        let (status, answer) = core.post("/api/v1/schedules", json!({ "spec": spec })).await;
        (status, answer["code"].as_str().map(str::to_owned))
    };

    assert_eq!(post(every_day("Bedtime", &[], "21:00", "07:00")).await, refused("no_groups"));
    assert_eq!(post(every_day("Bedtime", &["garage"], "21:00", "07:00")).await, refused("no_such_group"));
    assert_eq!(post(every_day("", &["home"], "21:00", "07:00")).await, refused("invalid_name"));
    assert_eq!(post(every_day("Bedtime", &["home"], "24:00", "07:00")).await, refused("invalid_request"));
    let no_days =
        json!({ "name": "Bedtime", "groups": ["home"], "blocks": [{ "days": [], "start": "21:00", "end": "07:00" }] });
    assert_eq!(post(no_days).await, refused("no_days"));
    let no_blocks = json!({ "name": "Bedtime", "groups": ["home"], "blocks": [] });
    assert_eq!(post(no_blocks).await, refused("no_blocks"));
    let mut extra = every_day("Bedtime", &["home"], "21:00", "07:00");
    extra["paused"] = true.into();
    assert_eq!(post(extra).await, refused("invalid_request"));
    assert_eq!(core.get("/api/v1/schedules").await, (200, json!({ "items": [] })));
}

#[tokio::test]
async fn while_its_block_runs_its_groups_are_limited_their_internet_is_off_and_the_management_stays_reachable() {
    let core = TestCore::activated().await;

    let spec = every_day("Late", &["home", "visitors"], "23:00", "01:00");
    let (_, created) = core.post("/api/v1/schedules", json!({ "spec": spec })).await;

    let running = block("2029-12-31T23:00:00+00:00", "2030-01-01T01:00:00+00:00");
    assert_eq!(created["status"]["running"], running);
    let (_, home) = core.get("/api/v1/groups/home").await;
    assert_eq!(home["status"]["access"], "limited");
    assert_eq!(home["status"]["limited_by"], running);
    assert_eq!(home["status"]["next_block"], block("2030-01-01T23:00:00+00:00", "2030-01-02T01:00:00+00:00"));
    let (_, untrusted) = core.get("/api/v1/groups/untrusted").await;
    assert_eq!(untrusted["status"]["access"], "free");
    assert_eq!(
        core.mock.internet_off(),
        off(&[("home", "2030-01-01T01:00:00Z"), ("visitors", "2030-01-01T01:00:00Z")])
    );
    let reachability = core.mock.reachability().unwrap();
    assert!(reachability.groups.iter().find(|g| g.id == "home").unwrap().management, "management stays reachable");
}

#[tokio::test]
async fn when_the_hals_clock_reaches_the_end_of_a_block_the_internet_is_back_on_and_clients_hear_it() {
    let core = TestCore::activated().await;
    core.post("/api/v1/schedules", json!({ "spec": every_day("Late", &["home"], "23:00", "01:00") })).await;
    let mut live = core.live().await;
    live.subscribe("groups").await;
    live.next().await;

    core.mock.jump_to("2030-01-01T01:00:00Z".parse().unwrap());

    let changed = live.next().await;
    assert_eq!((changed["kind"].as_str(), changed["item"]["id"].as_str()), (Some("changed"), Some("home")));
    assert_eq!(changed["item"]["status"]["access"], "free");
    eventually("the internet to be back on", || core.mock.internet_off() == off(&[])).await;
    let (_, schedule) = core.get("/api/v1/schedules/1").await;
    assert_eq!(schedule["status"]["running"], Value::Null);
}

#[tokio::test]
async fn deactivating_a_schedule_turns_its_internet_off_back_on_until_it_is_activated_again() {
    let core = TestCore::activated().await;
    core.post("/api/v1/schedules", json!({ "spec": every_day("Late", &["home"], "23:00", "01:00") })).await;

    let (status, deactivated) = core.patch("/api/v1/schedules/1", json!({ "spec": { "active": false } })).await;
    assert_eq!((status, &deactivated["spec"]["active"]), (200, &json!(false)));
    assert_eq!(deactivated["status"], json!({ "running": null, "next": null, "overrides": [] }));
    assert_eq!(core.mock.internet_off(), off(&[]));

    let (_, activated) = core.patch("/api/v1/schedules/1", json!({ "spec": { "active": true } })).await;
    assert_eq!(activated["status"]["running"], block("2029-12-31T23:00:00+00:00", "2030-01-01T01:00:00+00:00"));
    assert_eq!(core.mock.internet_off(), off(&[("home", "2030-01-01T01:00:00Z")]));
}

#[tokio::test]
async fn a_subscription_sends_every_schedule_first_then_each_change_and_all_of_them_again_once_one_is_deleted() {
    let core = TestCore::activated().await;
    let mut live = core.live().await;
    live.subscribe("schedules").await;
    assert_eq!(live.next().await, json!({ "topic": "schedules", "kind": "snapshot", "items": [] }));

    let (_, created) =
        core.post("/api/v1/schedules", json!({ "spec": every_day("Bedtime", &["home"], "21:00", "07:00") })).await;
    assert_eq!(live.next().await, json!({ "topic": "schedules", "kind": "changed", "item": created }));
    let (_, renamed) = core.patch("/api/v1/schedules/1", json!({ "spec": { "name": "Night" } })).await;
    assert_eq!(live.next().await, json!({ "topic": "schedules", "kind": "changed", "item": renamed }));

    assert_eq!(core.delete("/api/v1/schedules/1").await.0, 204);
    assert_eq!(live.next().await, json!({ "topic": "schedules", "kind": "snapshot", "items": [] }));
    assert_eq!(core.get("/api/v1/schedules/1").await.0, 404);
}

#[tokio::test]
async fn once_activated_nobody_signed_in_can_see_or_change_a_schedule() {
    let core = TestCore::activated().await;
    let anonymous = core.anonymous();

    let spec = json!({ "spec": every_day("Bedtime", &["home"], "21:00", "07:00") });
    assert_eq!(anonymous.post("/api/v1/schedules", spec).await.0, 401);
    assert_eq!(anonymous.get("/api/v1/schedules").await.0, 401);
}

#[tokio::test]
async fn schedules_survive_a_restart_of_the_core_and_a_block_that_runs_is_handed_to_the_hal_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    {
        let mut core = TestCore::start_on(&db).await;
        core.client.save_password(crate::support::PASSWORD).await;
        core.post("/api/v1/setup/activate", json!({})).await;
        let (status, _) =
            core.post("/api/v1/schedules", json!({ "spec": every_day("Late", &["home"], "23:00", "01:00") })).await;
        assert_eq!(status, 201);
    }

    let mut core = TestCore::start_on(&db).await;
    core.client.sign_in(crate::support::PASSWORD).await;

    let handed = || core.mock.internet_off() == off(&[("home", "2030-01-01T01:00:00Z")]);
    eventually("the restarted core to hand the HAL the running block", handed).await;
    let (_, schedule) = core.get("/api/v1/schedules/1").await;
    assert_eq!(schedule["spec"]["name"], "Late");
    assert_eq!(schedule["status"]["running"], block("2029-12-31T23:00:00+00:00", "2030-01-01T01:00:00+00:00"));
}

#[tokio::test]
async fn a_paused_group_says_paused_while_a_block_of_its_schedule_runs_and_limited_once_resumed() {
    let core = TestCore::activated().await;
    core.post("/api/v1/schedules", json!({ "spec": every_day("Late", &["home"], "23:00", "01:00") })).await;

    let (_, paused) = core.patch("/api/v1/groups/home", json!({ "spec": { "paused": true } })).await;
    assert_eq!(paused["status"]["access"], "paused");
    assert_eq!(paused["status"]["limited_by"], block("2029-12-31T23:00:00+00:00", "2030-01-01T01:00:00+00:00"));

    let (_, resumed) = core.patch("/api/v1/groups/home", json!({ "spec": { "paused": false } })).await;
    assert_eq!(resumed["status"]["access"], "limited");
}

// ---- overrides ----

/// `POST /api/v1/schedules/1/overrides`: an override of `kind` on the block that starts at `block`
/// as scheduled.
async fn override_one(core: &TestCore, kind: &str, block: &str) -> (u16, Value) {
    core.post("/api/v1/schedules/1/overrides", json!({ "kind": kind, "block": block })).await
}

#[tokio::test]
async fn an_override_names_a_block_by_its_scheduled_start_and_the_schedule_and_its_groups_follow_it() {
    let core = TestCore::activated().await;
    core.post("/api/v1/schedules", json!({ "spec": every_day("Late", &["home"], "23:00", "01:00") })).await;

    let (status, ended) = override_one(&core, "end", "2029-12-31T23:00:00+00:00").await;
    assert_eq!(status, 200, "{ended}");
    assert_eq!(ended["status"]["running"], Value::Null);
    let tonight = block("2030-01-01T23:00:00+00:00", "2030-01-02T01:00:00+00:00");
    assert_eq!(ended["status"]["next"], tonight);
    assert_eq!(core.mock.internet_off(), off(&[]), "the internet is back on at once");
    let (_, home) = core.get("/api/v1/groups/home").await;
    assert_eq!((&home["status"]["access"], &home["status"]["next_block"]), (&json!("free"), &tonight));

    let (_, delayed) = override_one(&core, "delay", "2030-01-01T23:00:00+00:00").await;
    let later = json!({
        "schedule": "1",
        "start": "2030-01-01T23:30:00+00:00",
        "end": "2030-01-02T01:00:00+00:00",
        "scheduled_start": "2030-01-01T23:00:00+00:00",
    });
    assert_eq!(delayed["status"]["next"], later);

    let (_, skipped) = override_one(&core, "skip", "2030-01-01T23:00:00+00:00").await;
    assert_eq!(skipped["status"]["next"], block("2030-01-02T23:00:00+00:00", "2030-01-03T01:00:00+00:00"));
    // Each override a client made can be read back until its block has ended.
    assert_eq!(
        skipped["status"]["overrides"],
        json!([
            { "kind": "end", "block": "2029-12-31T23:00:00+00:00", "end": "2030-01-01T00:00:00+00:00" },
            { "kind": "delay", "block": "2030-01-01T23:00:00+00:00", "start": "2030-01-01T23:30:00+00:00" },
            { "kind": "skip", "block": "2030-01-01T23:00:00+00:00" },
        ])
    );
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let summaries: Vec<&str> =
        revisions["items"].as_array().unwrap().iter().map(|r| r["status"]["summary"].as_str().unwrap()).collect();
    assert_eq!(
        summaries[..3],
        [
            "Skipped schedule \"Late\" on Tue 1 Jan at 23:30",
            "Delayed schedule \"Late\" to Tue 1 Jan at 23:30",
            "Ended schedule \"Late\" early, on Tue 1 Jan at 00:00",
        ]
    );
}

#[tokio::test]
async fn an_override_that_can_not_be_made_is_refused() {
    let core = TestCore::activated().await;
    core.post("/api/v1/schedules", json!({ "spec": every_day("Late", &["home"], "23:00", "01:00") })).await;
    let core = &core;
    let refused = |kind: &'static str, block: &'static str| async move {
        let (status, answer) = override_one(core, kind, block).await;
        (status, answer["code"].as_str().map(str::to_owned))
    };
    let code = |status: u16, code: &str| (status, Some(code.to_string()));

    assert_eq!(refused("skip", "2029-12-31T23:00:00+00:00").await, code(422, "block_running"));
    assert_eq!(refused("end", "2030-01-01T23:00:00+00:00").await, code(422, "block_not_running"));
    assert_eq!(refused("delay", "2030-01-01T22:00:00+00:00").await, code(422, "no_such_block"));
    assert_eq!(refused("pause", "2030-01-01T23:00:00+00:00").await, code(422, "invalid_request"));
    assert_eq!(refused("skip", "tonight").await, code(422, "invalid_request"));
    let (status, missing) =
        core.post("/api/v1/schedules/2/overrides", json!({ "kind": "skip", "block": "2030-01-01T23:00:00Z" })).await;
    assert_eq!((status, &missing["code"]), (404, &json!("no_such_schedule")));
    let anonymous = core.anonymous();
    let body = json!({ "kind": "skip", "block": "2030-01-01T23:00:00Z" });
    assert_eq!(anonymous.post("/api/v1/schedules/1/overrides", body).await.0, 401);
    let (_, schedule) = core.get("/api/v1/schedules/1").await;
    assert_eq!(schedule["status"]["next"], block("2030-01-01T23:00:00+00:00", "2030-01-02T01:00:00+00:00"));
}

#[tokio::test]
async fn subscribers_to_schedules_hear_an_override_as_the_schedule_it_changed() {
    let core = TestCore::activated().await;
    core.post("/api/v1/schedules", json!({ "spec": every_day("Late", &["home"], "23:00", "01:00") })).await;
    let mut live = core.live().await;
    live.subscribe("schedules").await;
    live.next().await;

    let (_, skipped) = override_one(&core, "skip", "2030-01-01T23:00:00Z").await;

    assert_eq!(live.next().await, json!({ "topic": "schedules", "kind": "changed", "item": skipped }));
}
