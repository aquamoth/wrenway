//! A write's deadline: a client that gives a request up after a while states, in `Wrenway-Deadline`,
//! by when the core must have it, by the core's own clock, which every heartbeat reads out. A write
//! that arrives later is refused and does nothing, so a request the client gave up never acts later.
//! A write without one is taken as before.

use reqwest::Method;
use serde_json::json;

use crate::support::TestCore;

/// A rename of a device the core knows, and the path to read it back.
async fn tablet(core: &TestCore) -> String {
    let device = core.report_lease("02:00:00:00:00:01", "tablet").await;
    format!("/api/v1/devices/{}", device["id"].as_str().unwrap())
}

async fn rename(core: &TestCore, path: &str, deadline: Option<String>) -> (u16, serde_json::Value) {
    let mut request = core.client.write(Method::PATCH, path).json(&json!({ "spec": { "name": "Kitchen tablet" } }));
    if let Some(deadline) = deadline {
        request = request.header("Wrenway-Deadline", deadline);
    }
    let response = request.send().await.unwrap();
    (response.status().as_u16(), response.json().await.unwrap_or_default())
}

#[tokio::test]
async fn a_write_that_arrives_after_its_deadline_is_refused_and_does_nothing() {
    let core = TestCore::signed_in().await;
    let path = tablet(&core).await;
    // The core's clock only moves on: by the time the write arrives it reads more than this.
    crate::support::in_real_time();
    let deadline = core.live().await.clock().await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;

    let answer = rename(&core, &path, Some(deadline.to_string())).await;

    let refused = json!({
        "code": "too_late",
        "message": "This request reached the router after its deadline, so nothing was done.",
    });
    assert_eq!(answer, (412, refused));
    assert_eq!(core.get(&path).await.1["spec"]["name"], "tablet", "nothing was renamed");
}

#[tokio::test]
async fn a_write_that_arrives_before_its_deadline_is_taken() {
    let core = TestCore::signed_in().await;
    let path = tablet(&core).await;
    let now = core.live().await.clock().await;

    let (status, device) = rename(&core, &path, Some((now + 60_000).to_string())).await;

    assert_eq!(status, 200);
    assert_eq!(device["spec"]["name"], "Kitchen tablet");
}

#[tokio::test]
async fn a_write_without_a_deadline_is_taken_as_before() {
    let core = TestCore::signed_in().await;
    let path = tablet(&core).await;

    assert_eq!(rename(&core, &path, None).await.0, 200);
    assert_eq!(core.get(&path).await.1["spec"]["name"], "Kitchen tablet");
}

#[tokio::test]
async fn a_deadline_that_is_no_number_is_refused() {
    let core = TestCore::signed_in().await;
    let path = tablet(&core).await;

    let (status, error) = rename(&core, &path, Some("tomorrow".into())).await;

    assert_eq!((status, error["code"].as_str()), (400, Some("invalid_deadline")));
    assert_eq!(core.get(&path).await.1["spec"]["name"], "tablet");
}

#[tokio::test]
async fn a_read_with_a_deadline_long_past_is_answered() {
    let core = TestCore::signed_in().await;
    let path = tablet(&core).await;

    let response = core.client.request(Method::GET, &path).header("Wrenway-Deadline", "0").send().await.unwrap();

    assert_eq!(response.status(), 200);
}
