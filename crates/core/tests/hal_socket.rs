//! The core's link to a HAL program over the real socket: the HAL goes away and comes back.

use std::{sync::Arc, time::Duration};

use wrenway_core::{engine::Engine, hal_link, store::SqliteStore};
use wrenway_hal::{
    Lease, Observation, Reachability,
    mock::MockHal,
    varlink::{Endpoint, VarlinkHal},
};

async fn eventually(what: &str, f: impl Fn() -> bool) {
    for _ in 0..500 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_hal_that_comes_back_is_handed_every_area_again() {
    let dir = tempfile::tempdir().unwrap();
    comes_back_on(Endpoint::Unix(dir.path().join("hal.sock"))).await;
}

#[tokio::test]
async fn a_hal_on_loopback_tcp_that_comes_back_is_handed_every_area_again() {
    comes_back_on(Endpoint::loopback(0)).await;
}

/// A HAL served at `endpoint` (on a free port for TCP port 0) is handed every area, goes away, and
/// another comes back at the same place.
async fn comes_back_on(endpoint: Endpoint) {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    let first = MockHal::new();
    let mut served = first.serve(endpoint).unwrap();
    let endpoint = served.endpoint().clone();
    let link = tokio::spawn(hal_link::run(
        engine.clone(),
        Arc::new(VarlinkHal::new(endpoint.clone())),
        Duration::from_millis(20),
    ));
    first.report(Observation::lease(Lease {
        hardware_address: "02:00:00:00:00:01".into(),
        ip_address: "192.0.2.10".into(),
        hostname: Some("tablet".into()),
        granted: None,
        asked_again: false,
        client: None,
    }));
    let in_setup = |reachability: Option<Reachability>| {
        reachability.is_some_and(|r| r.groups.iter().any(|g| g.id == "setup" && g.devices == ["02:00:00:00:00:01"]))
    };
    eventually("the first HAL to get the device", || in_setup(first.reachability())).await;

    // The HAL program stops, and another starts on the same socket, knowing nothing.
    served.stop();
    let second = MockHal::new();
    let _served = second.serve(endpoint).unwrap();

    eventually("the second HAL to get every area", || in_setup(second.reachability())).await;
    link.abort();
}
