//! Which sites each device used, and for how long (#390, `…/sites`).
//!
//! The mock HAL's clock stands still: a [`minute`] goes by when a test says so, after which the core has
//! counted what the devices carried in it.

use jiff::{Timestamp, ToSpan};
use serde_json::{Value, json};
use wrenway_core::sites::FILE;
use wrenway_hal::{ServerCounters, mock::Call};

use crate::support::{PASSWORD, TestCore, eventually};

const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:02";

/// A Wednesday.
const START: &str = "2030-06-12T10:00:00Z";
const WEEK: &str = "sites?period=week&date=2030-06-12";

/// What a device in a group received from a server.
type Carried<'a> = (&'a str, &'a str, &'a str, u64);

/// The `n`th minute after [`START`] goes by, in which the devices carried `carried`, and the core counted
/// it.
async fn minute(core: &TestCore, n: i64, carried: &[Carried<'_>]) {
    core.mock.set_time(START.parse::<Timestamp>().unwrap() + n.minutes());
    for (address, group, server, received_bytes) in carried {
        core.mock.carry(ServerCounters {
            hardware_address: address.to_string(),
            group: group.to_string(),
            server: server.to_string(),
            sent_bytes: 1_000,
            received_bytes: *received_bytes,
        });
    }
    let before = core.mock.calls().len();
    // The one after it: what was carried is counted by then.
    let asked = || core.mock.calls()[before..].iter().filter(|call| **call == Call::ServerCounters).count();
    eventually("the core to count the sites", || asked() >= 2).await;
}

/// An activated appliance with a group whose sites are counted, and the tablet and the phone in it. Gives
/// the group's path, its id and the tablet's path.
async fn a_household() -> (TestCore, String, String, String) {
    let mut core = TestCore::activated().await;
    core.counts_sites();
    let (group, id) = a_group(&core).await;
    let tablet = in_the_group(&core, TABLET, "192.0.2.10", &id).await;
    in_the_group(&core, PHONE, "192.0.2.11", &id).await;
    (core, group, id, tablet)
}

async fn a_group(core: &TestCore) -> (String, String) {
    let new = json!({ "spec": { "name": "Children", "count_sites": true } });
    let (status, group) = core.post("/api/v1/groups", new).await;
    assert_eq!((status, &group["spec"]["count_sites"]), (201, &json!(true)), "{group}");
    let id = group["id"].as_str().unwrap();
    (format!("/api/v1/groups/{id}"), id.to_string())
}

async fn in_the_group(core: &TestCore, address: &str, ip_address: &str, group: &str) -> String {
    let device = core.report_lease_at(address, "a-device", ip_address).await;
    let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "group": group } })).await.0, 200);
    path
}

async fn told(core: &TestCore, path: &str, which: &str) -> Value {
    let (status, answer) = core.get(&format!("{path}/{which}")).await;
    assert_eq!(status, 200, "{path}/{which}: {answer}");
    answer
}

/// Each site's id and minutes.
fn minutes(told: &Value) -> Vec<(&str, u64)> {
    let sites = told["sites"].as_array().unwrap().iter();
    sites.map(|site| (site["site"].as_str().unwrap(), site["minutes"].as_u64().unwrap())).collect()
}

fn counted(core: &TestCore, group: &str) -> bool {
    core.mock.reachability().unwrap().groups.iter().any(|g| g.id == group && g.sites)
}

#[tokio::test]
async fn a_group_and_its_devices_tell_which_sites_were_used_and_for_how_long() {
    let (core, group, id, tablet) = a_household().await;
    eventually("the HAL to be asked for the group's sites", || counted(&core, &id)).await;
    assert!(!counted(&core, "home"));

    minute(&core, 0, &[(TABLET, &id, "rr1.googlevideo.com", 5_000_000), (TABLET, &id, "i.ytimg.com", 99_000)]).await;
    minute(&core, 1, &[(TABLET, &id, "www.example.com", 700_000), (TABLET, &id, "192.0.2.99", 29_000)]).await;
    minute(&core, 2, &[(PHONE, &id, "rr2.googlevideo.com", 200_000), (TABLET, &id, "rr1.googlevideo.com", 300_000)])
        .await;

    let week = told(&core, &group, WEEK).await;
    let device = tablet.rsplit('/').next().unwrap();
    let youtube = &week["sites"][0];
    assert_eq!((&week["from"], &week["until"]), (&json!("2030-06-10"), &json!("2030-06-17")));
    assert_eq!(week["kept_since"], "2030-06-12");
    assert_eq!(minutes(&week), [("youtube", 4), ("example.com", 1)], "three of the tablet's, one of the phone's");
    assert_eq!((&youtube["name"], &youtube["received_bytes"]), (&json!("YouTube"), &json!(5_599_000)));
    assert_eq!(
        youtube["domains"],
        json!([
            { "domain": "googlevideo.com", "received_bytes": 5_500_000, "sent_bytes": 3_000 },
            { "domain": "ytimg.com", "received_bytes": 99_000, "sent_bytes": 1_000 }
        ])
    );
    assert_eq!(
        youtube["devices"][0],
        json!({ "device": device, "minutes": 3, "received_bytes": 5_399_000, "sent_bytes": 3_000 })
    );
    assert_eq!(week["other"], json!({ "received_bytes": 29_000, "sent_bytes": 1_000 }));

    let its_own = told(&core, &tablet, "sites?period=day&date=2030-06-12").await;
    assert_eq!(minutes(&its_own), [("youtube", 3), ("example.com", 1)]);
    assert_eq!(its_own["sites"][0]["devices"], json!([]));
    let month = told(&core, &tablet, "sites?period=month&date=2030-05-31").await;
    assert_eq!((&month["from"], &month["until"]), (&json!("2030-05-01"), &json!("2030-06-01")));
    assert_eq!((minutes(&month), &month["kept_since"]), (vec![], &json!("2030-06-12")));
}

#[tokio::test]
async fn the_hal_is_asked_only_while_a_group_wants_its_sites_counted_and_what_was_counted_stays() {
    let (core, group, id, _) = a_household().await;
    minute(&core, 0, &[(TABLET, &id, "www.example.com", 700_000)]).await;

    let (status, off) = core.patch(&group, json!({ "spec": { "count_sites": false } })).await;

    assert_eq!((status, &off["spec"]["count_sites"]), (200, &json!(false)));
    eventually("the HAL to count them no more", || !counted(&core, &id)).await;
    let asked = || core.mock.calls().iter().filter(|call| **call == Call::ServerCounters).count();
    // One may have been under way.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let before = asked();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(asked(), before);
    assert_eq!(minutes(&told(&core, &group, WEEK).await), [("example.com", 1)]);
}

#[tokio::test]
async fn erasing_a_device_or_a_group_leaves_nothing_of_it() {
    let (core, group, id, tablet) = a_household().await;
    let both = [(TABLET, id.as_str(), "www.example.com", 700_000), (PHONE, &id, "www.example.org", 700_000)];
    minute(&core, 0, &both).await;

    assert_eq!(core.delete(&format!("{tablet}/sites")).await.0, 204);

    assert_eq!(minutes(&told(&core, &tablet, WEEK).await), []);
    assert_eq!(minutes(&told(&core, &group, WEEK).await), [("example.org", 1)]);
    assert_eq!(core.delete(&format!("{group}/sites")).await.0, 204);
    let erased = told(&core, &group, WEEK).await;
    assert_eq!((minutes(&erased), &erased["kept_since"]), (vec![], &Value::Null));
}

#[tokio::test]
async fn a_forgotten_device_heard_again_starts_anew() {
    let (core, _, id, tablet) = a_household().await;
    minute(&core, 0, &[(TABLET, &id, "www.example.com", 700_000)]).await;

    assert_eq!(core.delete(&tablet).await.0, 204);
    assert_eq!(core.get(&format!("{tablet}/{WEEK}")).await.0, 404);
    core.report_lease_at(TABLET, "tablet", "192.0.2.10").await;

    assert_eq!(minutes(&told(&core, &tablet, WEEK).await), []);
}

#[tokio::test]
async fn only_someone_signed_in_sees_or_erases_the_sites_and_only_of_what_there_is() {
    let (core, group, _, tablet) = a_household().await;
    let nobody = core.anonymous();

    for path in [&group, &tablet] {
        assert_eq!(nobody.get(&format!("{path}/{WEEK}")).await.0, 401, "{path}");
        assert_eq!(nobody.delete(&format!("{path}/sites")).await.0, 401, "{path}");
        assert_eq!(core.get(&format!("{path}/sites?period=year")).await.0, 400, "{path}");
    }
    assert_eq!(core.get(&format!("/api/v1/groups/77/{WEEK}")).await.0, 404);
    assert_eq!(core.delete("/api/v1/devices/77/sites").await.0, 404);
}

#[tokio::test]
async fn a_core_that_stops_and_starts_goes_on_from_the_same_file_and_a_factory_reset_erases_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("wrenway.db");
    let mut core = TestCore::start_on(&db).await;
    assert_eq!(core.client.save_password(PASSWORD).await.0, 201);
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    core.counts_sites();
    let (group, id) = a_group(&core).await;
    in_the_group(&core, TABLET, "192.0.2.10", &id).await;
    minute(&core, 0, &[(TABLET, &id, "www.example.com", 700_000)]).await;
    core.stop();

    let mut core = TestCore::start_on(&db).await;
    assert_eq!(core.client.sign_in(PASSWORD).await.0, 204);

    core.mock.set_time(START.parse().unwrap());
    assert_eq!(minutes(&told(&core, &group, WEEK).await), [("example.com", 1)]);
    core.stop();
    assert!(dir.path().join(FILE).exists());
    wrenway_core::factory_reset::Files::beside(&db).erase().unwrap();
    assert!(!dir.path().join(FILE).exists());
}
