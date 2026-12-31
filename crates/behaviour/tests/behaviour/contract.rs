//! Contract and restarts: the HAL answers the handshake with its ports, and systemd restarts it
//! without anything on the box changing.

use wrenway_behaviour::{Testbed, everyone_at_home};
use wrenway_hal::{CONTRACT_VERSION, Dhcp, Hal, Networks};

#[tokio::test]
async fn the_handshake_names_this_contract_the_ports_1_to_3_and_the_box() {
    let bed = Testbed::start().await;
    let core = bed.core();

    let handshake = core.connect().await.expect("the HAL answers the core's first connection");

    assert_eq!(handshake.contract_version, CONTRACT_VERSION);
    assert_eq!(handshake.ports, [1, 2, 3]);
    assert_eq!(
        handshake.box_id.len(),
        32,
        "an id of 128 bits, from the firmware UUID, the board's serial number, port 1 or the container's machine ID"
    );
}

#[tokio::test]
async fn a_hal_that_crashes_is_started_again_by_systemd_and_the_core_reaches_it_again() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let before = core.connect().await.unwrap();

    bed.crash_hal().await;
    // Within the core's time limit on each call, which covers the HAL's start.
    let after = core.connect().await.expect("the HAL is back");

    assert_eq!(after, before);
}

// The core hands nothing again after the HAL's restarts, so whatever still works was left alone.
#[tokio::test]
async fn the_hal_changes_nothing_when_it_starts_so_an_open_connection_lives_through_its_restarts() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.expect("the HAL starts on the core's first connection");
    core.apply_networks(Networks {
        wan: None,
        lan_address: "192.0.2.1".into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    })
    .await
    .unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    bed.serve_as_core().await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", "192.0.2.10/24", "192.0.2.1").await;
    let mut open = bed.connect(&tablet, "192.0.2.1:80").await;
    assert_eq!(open.exchange("before its restarts").await, Ok("before its restarts".into()));

    bed.restart_hal().await;
    core.connect().await.expect("the HAL is back");
    let after_a_restart = open.exchange("after a restart").await;
    bed.crash_hal().await;
    core.connect().await.expect("the HAL is back");
    let after_a_crash = open.exchange("after a crash").await;
    let mut new = bed.connect(&tablet, "192.0.2.1:80").await;

    assert_eq!(after_a_restart, Ok("after a restart".into()));
    assert_eq!(after_a_crash, Ok("after a crash".into()));
    assert_eq!(new.exchange("a new connection").await, Ok("a new connection".into()));
}
