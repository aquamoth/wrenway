//! The addresses reserved for a device each (#496), over the API.

use serde_json::json;

use crate::support::TestCore;

const ALL: &str = "/api/v1/reserved-addresses";
const HUB: &str = "02:00:00:00:00:61";

/// Home's address with the host part `host`.
async fn in_home(core: &TestCore, host: u8) -> String {
    let (_, home) = core.get("/api/v1/groups/home").await;
    let subnet = home["spec"]["subnet"].as_str().unwrap();
    format!("{}.{host}", subnet.rsplit_once('.').unwrap().0)
}

#[tokio::test]
async fn an_address_is_reserved_for_a_device_nobody_has_seen_changed_and_released_and_clients_follow_it_live() {
    let core = TestCore::activated().await;
    let (first, second) = (in_home(&core, 20).await, in_home(&core, 21).await);
    let mut live = core.live().await;
    live.subscribe("reserved_addresses").await;
    let heard = |items| json!({ "topic": "reserved_addresses", "kind": "snapshot", "items": items });
    assert_eq!(live.next().await, heard(json!([])));
    let one = |ip: &str| {
        json!({
            "id": HUB,
            "spec": { "ip_address": ip, "name": "Smart-home hub" },
            "status": { "group": "home", "device": null, "in_use": true },
        })
    };

    // However it is written, it is the one hardware address.
    let made = json!({ "spec": { "ip_address": first, "name": " Smart-home hub " } });
    assert_eq!(core.put(&format!("{ALL}/02-00-00-00-00-61"), made).await, (200, one(&first)));
    assert_eq!(live.next().await, heard(json!([one(&first)])));
    // Left out, the name stays.
    let changed = json!({ "spec": { "ip_address": second } });
    assert_eq!(core.put(&format!("{ALL}/{HUB}"), changed).await, (200, one(&second)));
    assert_eq!(live.next().await, heard(json!([one(&second)])));
    assert_eq!(core.get(ALL).await, (200, json!({ "items": [one(&second)] })));
    assert_eq!(core.get(&format!("{ALL}/{HUB}")).await, (200, one(&second)));

    assert_eq!(core.delete(&format!("{ALL}/{HUB}")).await.0, 204);
    assert_eq!(live.next().await, heard(json!([])));
    for (status, refusal) in [core.get(&format!("{ALL}/{HUB}")).await, core.delete(&format!("{ALL}/{HUB}")).await] {
        assert_eq!((status, &refusal["code"]), (404, &json!("no_such_reserved_address")));
    }
}

#[tokio::test]
async fn what_cant_be_reserved_is_refused_and_so_is_everybody_signed_out() {
    let core = TestCore::activated().await;
    let own = format!("{ALL}/{HUB}");
    let spec = |ip: &str| json!({ "spec": { "ip_address": ip } });

    let (status, refusal) = core.put(&own, spec("203.0.113.7")).await;
    assert_eq!((status, &refusal["code"]), (422, &json!("no_such_subnet")));
    let (status, refusal) = core.put(&format!("{ALL}/hub"), spec(&in_home(&core, 20).await)).await;
    assert_eq!((status, &refusal["code"]), (422, &json!("invalid_hardware_address")));

    let anonymous = core.anonymous();
    assert_eq!(anonymous.get(ALL).await.0, 401);
    assert_eq!(anonymous.put(&own, spec(&in_home(&core, 20).await)).await.0, 401);
    assert_eq!(anonymous.delete(&own).await.0, 401);
    assert_eq!(core.get(ALL).await.1, json!({ "items": [] }));
}

#[tokio::test]
async fn it_waits_for_activate() {
    let core = TestCore::signed_in().await;

    let ip = in_home(&core, 20).await;
    let (status, refusal) = core.put(&format!("{ALL}/{HUB}"), json!({ "spec": { "ip_address": ip } })).await;

    assert_eq!((status, &refusal["code"]), (409, &json!("not_activated")));
}
