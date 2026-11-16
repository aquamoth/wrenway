use serde_json::json;

use crate::support::TestCore;

#[tokio::test]
async fn with_no_lease_on_any_port_the_one_wan_is_on_no_port() {
    let core = TestCore::start().await;

    assert_eq!(
        core.get("/api/v1/wans").await,
        (
            200,
            json!({ "items": [{ "id": "1", "spec": { "port": null }, "status": { "checking": false, "lease": null, "internet": false } }] })
        )
    );
}

#[tokio::test]
async fn the_port_with_a_lease_is_the_wan_with_its_lease_and_internet_in_status() {
    let core = TestCore::start().await;

    core.report_upstream(2, true);

    let wans = core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["internet"] == true).await;
    assert_eq!(
        wans,
        json!({ "items": [{
            "id": "1",
            "spec": { "port": 2 },
            "status": {
                "checking": false,
                "lease": { "address": "198.51.100.102", "gateway": "198.51.100.1" },
                "internet": true,
            },
        }]})
    );
}

#[tokio::test]
async fn the_wan_is_read_by_its_id() {
    let core = TestCore::start().await;
    let (_, wans) = core.get("/api/v1/wans").await;

    assert_eq!(core.get("/api/v1/wans/1").await, (200, wans["items"][0].clone()));
    assert_eq!(
        core.get("/api/v1/wans/2").await,
        (404, json!({ "code": "no_such_wan", "message": "There is no WAN 2." }))
    );
}

#[tokio::test]
async fn a_subscription_to_the_wans_sends_them_first_then_each_change() {
    let core = TestCore::start().await;
    let mut live = core.live().await;
    live.subscribe("wans").await;
    let (_, wans) = core.get("/api/v1/wans").await;
    assert_eq!(live.next().await, json!({ "topic": "wans", "kind": "snapshot", "items": wans["items"] }));

    core.report_upstream(2, false);
    let leased = live.next().await;
    assert_eq!(leased["kind"], "changed");
    assert_eq!(leased["item"]["spec"]["port"], 2);
    assert_eq!(leased["item"]["status"]["internet"], false);

    core.report_upstream(2, true);
    let online = live.next().await;
    assert_eq!(online["item"]["status"]["internet"], true);
}
