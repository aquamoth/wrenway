//! `/api/v1/jobs`: the long actions the appliance runs. A scan is the only kind so far.

use serde_json::json;

use crate::support::TestCore;

#[tokio::test]
async fn the_jobs_since_the_appliance_started_are_listed_oldest_first_and_each_is_read_by_its_id() {
    let core = TestCore::signed_in().await;
    assert_eq!(core.get("/api/v1/jobs").await, (200, json!({ "items": [] })));

    let first = core.scanned().await;
    let second = core.scanned().await;

    assert_eq!(core.get("/api/v1/jobs").await, (200, json!({ "items": [first, second] })));
    let path = format!("/api/v1/jobs/{}", first["id"].as_str().unwrap());
    assert_eq!(core.get(&path).await, (200, first));
}

#[tokio::test]
async fn a_job_that_does_not_exist_is_not_found() {
    let core = TestCore::signed_in().await;

    let (status, refusal) = core.get("/api/v1/jobs/9").await;

    assert_eq!((status, refusal["code"].as_str()), (404, Some("no_such_job")));
}
