//! Live or installed: a box whose `/var` is in memory, as one that runs from the install stick has
//! it, says so in its handshake, and works on that empty `/var` as an installed one does. A box
//! whose `/var` is on its disk (here, the container's own) isn't live.

use std::time::Duration;

use wrenway_behaviour::Testbed;
use wrenway_hal::{Dhcp, Hal, Networks};

#[tokio::test]
async fn a_box_whose_var_is_on_its_disk_doesnt_run_live() {
    let bed = Testbed::start().await;

    let handshake = bed.core().connect().await.expect("the HAL answers");

    assert!(!handshake.live);
}

#[tokio::test]
async fn a_box_whose_var_is_in_memory_runs_live_and_serves_dhcp_from_an_empty_var() {
    let bed = Testbed::start_live().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let core = bed.core();

    let handshake = core.connect().await.expect("the HAL answers");
    core.apply_networks(Networks { wan: Some(1), lan_address: "192.0.2.1".into(), lan_prefix: 24 }).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2] }).await.unwrap();
    let address = bed.ask_for_address(&tablet).await;
    let heard = core
        .heard(0, Duration::from_secs(10), |o| {
            o.lease.as_ref().is_some_and(|l| l.hardware_address == "02:00:00:00:00:01")
        })
        .await;

    assert!(handshake.live);
    assert!(address.is_some_and(|a| a.starts_with("192.0.2.")), "the tablet gets an address");
    assert!(heard.is_ok(), "the core hears its lease, which dnsmasq keeps in /var/lib/misc: {heard:?}");
}
