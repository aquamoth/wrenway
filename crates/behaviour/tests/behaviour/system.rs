//! The system calls: the OS's part of a factory reset erases the DHCP server's leases and the
//! logs, a power off turns the box off, and a reboot restarts it.

use std::time::Duration;

use wrenway_behaviour::{Down, Testbed};
use wrenway_hal::{Dhcp, Hal, Networks};

#[tokio::test]
async fn a_factory_reset_erases_the_leases_so_a_hal_started_again_reports_none() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks {
        wan: Some(1),
        lan_address: "192.168.37.1".into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    })
    .await
    .unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    bed.ask_for_address(&tablet).await.expect("the tablet gets an address");
    core.heard(0, Duration::from_secs(10), |o| o.lease.is_some()).await.expect("the core hears its lease");

    core.factory_reset().await.expect("the factory reset");
    // A HAL that starts again reads the leases the box keeps first, as after the box's next start.
    let restarted = core.heard_so_far();
    bed.restart_hal().await;
    core.connect().await.unwrap();
    // What the HAL knows ends with what each port sees upstream: by then every lease was told.
    core.heard(restarted, Duration::from_secs(10), |o| o.upstream.is_some()).await.expect("what the HAL knows");

    let leases: Vec<_> = core.heard_after(restarted).into_iter().filter_map(|o| o.lease).collect();
    assert_eq!(leases, vec![], "no lease is left");
}

#[tokio::test]
async fn a_factory_reset_erases_the_logs() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    bed.log_on_the_box("the tablet asked for an address").await;
    let before = bed.logs_hold("the tablet asked for an address").await;

    core.factory_reset().await.expect("the factory reset");

    assert!(before, "the box logged it");
    assert!(!bed.logs_hold("the tablet asked for an address").await, "the logs from before are gone");
}

#[tokio::test]
async fn power_off_turns_the_box_off() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();

    core.power_off().await.expect("the HAL answers before the box goes down");

    assert_eq!(bed.went_down().await, Down::PoweredOff);
}

#[tokio::test]
async fn reboot_restarts_the_box() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();

    core.reboot().await.expect("the HAL answers before the box goes down");

    assert_eq!(bed.went_down().await, Down::Rebooted);
}
