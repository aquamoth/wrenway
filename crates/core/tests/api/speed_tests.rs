//! The speed tests (#417): of the internet, by the mock HAL, and of a fake adopted OpenWrt router,
//! which its driver has serve them.

use serde_json::{Value, json};
use wrenway_fakes::openwrt::Fault;
use wrenway_hal::{Observation, PortSpeed, mock::Call};

use crate::{
    links::the_household,
    openwrt::{adopt, an_openwrt_made, until},
    support::{TestCore, eventually},
};

const RUN: &str = "/api/v1/speed-tests/run";

fn running_at(port: u32, speed: u32) -> Observation {
    Observation::port_speed(PortSpeed {
        port,
        speed_mbps: Some(speed),
        advertised_mbps: vec![speed],
        partner_mbps: vec![speed],
    })
}

fn test<'a>(list: &'a Value, id: &str) -> &'a Value {
    let of = |t: &&Value| t["id"] == id;
    &list["items"].as_array().unwrap().iter().find(of).unwrap_or_else(|| panic!("no {id} in {list}"))["status"]
}

/// A core with a lease on the WAN, port 1, at 1 Gbit/s.
async fn online() -> TestCore {
    let core = TestCore::signed_in().await;
    core.report_upstream(1, true);
    core.mock.report(running_at(1, 1000));
    core.get_until("/api/v1/speed-tests/internet", |t| t["status"]["port_mbps"] == 1000).await;
    core
}

/// An adopted OpenWrt Wi-Fi router on port 2, at 1 Gbit/s: the core, the router, and its id.
pub(crate) async fn a_node() -> (TestCore, wrenway_fakes::openwrt::OpenWrt, String) {
    let mut device = None;
    let core = an_openwrt_made(|made| {
        made.lay_out_as_wifi_router();
        device = Some(made.clone());
    })
    .await;
    let offered = |l: &Value| {
        let items = l["items"].as_array().unwrap();
        items
            .iter()
            .find(|i| i["status"]["adoption"]["state"] == "offered")
            .map(|i| i["id"].as_str().unwrap().to_string())
    };
    let list = until(&core, "/api/v1/infrastructure", |l| offered(l).is_some()).await;
    let id = offered(&list).unwrap();
    assert_eq!(test(&core.get("/api/v1/speed-tests").await.1, &id)["cannot"], "not_adopted");
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    core.mock.report(running_at(2, 1000));
    until(&core, &format!("/api/v1/speed-tests/{id}"), |t| {
        t["status"]["cannot"].is_null() && t["status"]["port_mbps"] == 1000
    })
    .await;
    (core, device.unwrap(), id)
}

#[tokio::test]
async fn the_internet_is_measured_when_asked_and_the_result_is_kept_across_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let db = folder.path().join("wrenway.db");
    let core = TestCore::start_on(&db).await;
    core.report_upstream(1, true);
    core.mock.report(running_at(1, 1000));
    let before = core.get_until("/api/v1/speed-tests/internet", |t| t["status"]["port_mbps"] == 1000).await;
    assert_eq!(
        before["status"],
        json!({
            "server": "speed.cloudflare.com",
            "port_mbps": 1000,
            "cannot": null,
            "run": null,
            "last": null,
            "failure": null
        })
    );
    assert!(!core.mock.calls().contains(&Call::InternetSpeed), "never by itself");

    core.mock.let_speed_tests_finish(false);
    let mut live = core.live().await;
    live.subscribe("speed_tests").await;
    let (status, answer) = core.post(RUN, json!({ "targets": ["internet"] })).await;
    assert_eq!(status, 202, "{answer}");
    assert!(!test(&answer, "internet")["run"].is_null(), "{answer}");
    let heard =
        live.next_where(|m| m["topic"] == "speed_tests" && test(m, "internet")["run"]["phase"] == "download").await;
    assert_eq!(
        test(&heard, "internet")["run"],
        json!({ "phase": "download", "bps": 200_000_000, "delay_us": 9_000, "download_bps": null })
    );
    let (status, refused) = core.post(RUN, json!({ "targets": ["internet"] })).await;
    assert_eq!((status, &refused["code"]), (409, &json!("testing")));

    core.mock.let_speed_tests_finish(true);
    let heard = live.next_where(|m| m["topic"] == "speed_tests" && !test(m, "internet")["last"].is_null()).await;
    let last = &test(&heard, "internet")["last"];
    assert_eq!(
        (&last["download_bps"], &last["upload_bps"], &last["delay_us"], &last["port_mbps"], &last["slow"]),
        (&json!(250_000_000), &json!(100_000_000), &json!(9_000), &json!(1000), &json!(false)),
        "a line slower than its port isn't slow: {last}"
    );
    assert!(last["measured_at"].is_string());
    assert!(test(&heard, "internet")["run"].is_null());
    let last = last.clone();
    core.stop();

    let core = TestCore::start_on(&db).await;
    assert_eq!(core.get("/api/v1/speed-tests/internet").await.1["status"]["last"], last);
}

#[tokio::test]
async fn a_test_is_stopped_with_those_that_wait_and_the_last_result_stands() {
    let (core, _, id) = a_node().await;
    core.report_upstream(1, true);
    core.get_until("/api/v1/speed-tests/internet", |t| t["status"]["cannot"].is_null()).await;
    core.post(RUN, json!({ "targets": ["internet"] })).await;
    let measured = core.get_until("/api/v1/speed-tests/internet", |t| !t["status"]["last"].is_null()).await;

    core.mock.let_speed_tests_finish(false);
    let (status, answer) = core.post(RUN, json!({ "targets": ["internet", id] })).await;
    assert_eq!(status, 202);
    assert_eq!(test(&answer, &id)["run"]["phase"], "waiting");
    eventually("the test to run", || core.mock.speed_tests_running() == 1).await;
    assert_eq!(core.delete(RUN).await.0, 204);

    let (_, list) = core.get("/api/v1/speed-tests").await;
    assert_eq!(test(&list, "internet"), &measured["status"], "as before, and no failure");
    assert!(test(&list, &id)["run"].is_null());
    eventually("the HAL to stop", || core.mock.speed_tests_running() == 0).await;
    assert_eq!(core.delete(RUN).await.0, 204, "nothing to stop is no error");
}

#[tokio::test]
async fn a_test_that_fails_says_why_until_the_next_one() {
    let core = online().await;
    core.mock.set_internet_speed(Err("busy: the test server takes no more tests for 57 minutes"));
    core.post(RUN, json!({ "targets": ["internet"] })).await;
    let failed = core.get_until("/api/v1/speed-tests/internet", |t| !t["status"]["failure"].is_null()).await;
    assert_eq!(failed["status"]["failure"], "The test server takes no more tests for 57 minutes.");
    assert!(failed["status"]["run"].is_null() && failed["status"]["last"].is_null());

    core.mock.set_internet_speed(Ok((5_000, 1, 1)));
    let (_, answer) = core.post(RUN, json!({ "targets": ["internet"] })).await;
    assert!(test(&answer, "internet")["failure"].is_null());
}

#[tokio::test]
async fn a_node_is_measured_both_ways_against_the_server_its_driver_starts_there() {
    let (core, node, id) = a_node().await;
    assert!(!node.packages().contains("iperf3"), "installed at the first test, not before");
    core.mock.set_node_speed("127.0.5.42", Ok((941_000_000, 402_000_000)));

    assert_eq!(core.post(RUN, json!({ "targets": [id] })).await.0, 202);

    let measured = until(&core, &format!("/api/v1/speed-tests/{id}"), |t| t["status"]["run"].is_null()).await;
    let last = &measured["status"]["last"];
    assert_eq!(
        (&last["download_bps"], &last["upload_bps"], &last["delay_us"]),
        (&json!(941_000_000), &json!(402_000_000), &Value::Null),
        "{measured}"
    );
    assert_eq!(last["slow"], true, "one way is under half of the gigabit its port runs at");
    assert_eq!(measured["status"]["server"], Value::Null);
    let asked: Vec<_> = core.mock.calls().into_iter().filter(|c| matches!(c, Call::NodeSpeed { .. })).collect();
    let call = |upload| Call::NodeSpeed { address: "127.0.5.42".into(), port: 5201, upload };
    assert_eq!(asked, [call(false), call(true)]);
    assert!(node.packages().contains("iperf3"));
    let served = node.log().iter().filter(|l| *l == "luci command wrenway_speed").count();
    assert_eq!(served, 2, "one server for each direction");
}

#[tokio::test]
async fn a_node_that_cant_install_what_it_needs_says_so_and_the_next_is_measured() {
    let (core, node, id) = a_node().await;
    core.report_upstream(1, true);
    core.get_until("/api/v1/speed-tests/internet", |t| t["status"]["cannot"].is_null()).await;
    node.fail_at(Fault::NoFeed);

    core.post(RUN, json!({ "targets": [id, "internet"] })).await;

    let failed = until(&core, &format!("/api/v1/speed-tests/{id}"), |t| !t["status"]["failure"].is_null()).await;
    let why = failed["status"]["failure"].as_str().unwrap();
    assert!(why.starts_with("It couldn't start the test: "), "{why}");
    core.get_until("/api/v1/speed-tests/internet", |t| !t["status"]["last"].is_null()).await;
}

#[tokio::test]
async fn what_cant_be_measured_says_why_and_still_shows_its_ports_speed() {
    let (core, _) = the_household().await;
    core.mock.report(running_at(4, 1000));
    let list = core.get_until("/api/v1/speed-tests", |l| l["items"][1]["status"]["port_mbps"] == 1000).await;
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "the internet and the hall switch, not the router or the inferred switch: {list}");
    assert_eq!(items[1]["status"]["cannot"], "model");

    let refused = async |targets: Value| core.post(RUN, json!({ "targets": targets })).await;
    let (status, answer) = refused(json!(["internet", items[1]["id"]])).await;
    assert_eq!((status, &answer["code"]), (422, &json!("cant_measure")));
    let (status, answer) = refused(json!(["nothing"])).await;
    assert_eq!((status, &answer["code"]), (404, &json!("no_speed_test")));
    let (status, answer) = refused(json!([])).await;
    assert_eq!((status, &answer["code"]), (422, &json!("no_targets")));
    assert!(!core.mock.calls().contains(&Call::InternetSpeed), "a refusal measures nothing");
}

#[tokio::test]
async fn without_a_lease_on_the_wan_there_is_no_internet_to_measure() {
    let core = TestCore::signed_in().await;
    let (_, list) = core.get("/api/v1/speed-tests").await;
    assert_eq!(test(&list, "internet")["cannot"], "no_internet");
    assert_eq!(core.post(RUN, json!({ "targets": ["internet"] })).await.0, 422);
    assert_eq!(core.anonymous().get("/api/v1/speed-tests").await.0, 401);
}
