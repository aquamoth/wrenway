//! Contract and restarts: the HAL answers the handshake with its ports, and systemd restarts it
//! without anything on the box changing.

use wrenway_behaviour::Testbed;
use wrenway_hal::{CONTRACT_VERSION, Hal};

#[tokio::test]
async fn the_handshake_names_this_contract_and_the_ports_1_to_3() {
    let bed = Testbed::start().await;
    let core = bed.core();

    let handshake = core.connect().await.expect("the HAL answers the core's first connection");

    assert_eq!(handshake.contract_version, CONTRACT_VERSION);
    assert_eq!(handshake.ports, [1, 2, 3]);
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

// Until the HAL converges the networks area, the testbed stands in for its last convergence: the
// box's address on port 2, and the core's stand-in listening there.
#[tokio::test]
async fn the_hal_changes_nothing_when_it_starts_so_an_open_connection_lives_through_its_restarts() {
    let bed = Testbed::start().await;
    bed.converged_by_hand(2, "192.0.2.1/24").await;
    bed.serve_as_core("192.0.2.1").await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", "192.0.2.10/24").await;
    let mut open = bed.connect(&tablet, "192.0.2.1:80").await;
    assert_eq!(open.exchange("before the HAL").await, Ok("before the HAL".into()));
    let core = bed.core();

    core.connect().await.expect("the HAL starts on the core's first connection");
    let after_its_start = open.exchange("after its start").await;
    bed.restart_hal().await;
    core.connect().await.expect("the HAL is back");
    let after_a_restart = open.exchange("after a restart").await;
    let mut new = bed.connect(&tablet, "192.0.2.1:80").await;

    assert_eq!(after_its_start, Ok("after its start".into()));
    assert_eq!(after_a_restart, Ok("after a restart".into()));
    assert_eq!(new.exchange("a new connection").await, Ok("a new connection".into()));
    assert!(core.handshake().await.is_ok());
}
