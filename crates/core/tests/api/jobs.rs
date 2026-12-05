//! `/api/v1/jobs`: the long actions the appliance runs. An install is the only kind so far.

use serde_json::json;

use crate::{
    install::{job_until, live_and_activated},
    support::{PASSWORD, TestCore},
};

#[tokio::test]
async fn the_jobs_since_the_appliance_started_are_listed_oldest_first_and_each_is_read_by_its_id() {
    let dir = tempfile::tempdir().unwrap();
    let core = live_and_activated(dir.path()).await;
    core.mock.set_failing(true);
    assert_eq!(core.get("/api/v1/jobs").await, (200, json!({ "items": [] })));

    let (_, first) = core.client.install("nvme0n1", PASSWORD).await;
    let first = job_until(&core, &first, |job| job["status"]["state"] != "running").await;
    let (_, second) = core.client.install("nvme0n1", PASSWORD).await;
    let second = job_until(&core, &second, |job| job["status"]["state"] != "running").await;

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
