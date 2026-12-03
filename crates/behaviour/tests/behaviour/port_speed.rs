//! What each port runs at: the HAL reports every port's speed, and what it and the far end
//! advertise, as the NIC tells; a port with nothing plugged in has no link, and gets its speed once a
//! client is plugged in. The testbed's ports are veths, which run at 10 Gbit/s and advertise nothing.

use std::time::Duration;

use wrenway_behaviour::Testbed;
use wrenway_hal::{Hal, Networks, Observation, PortSpeed};

use crate::networks::LAN;

/// What a veth's NIC tells: 10 Gbit/s, and no link modes.
fn a_veth(port: u32) -> PortSpeed {
    PortSpeed { port, speed_mbps: Some(10000), advertised_mbps: vec![], partner_mbps: vec![] }
}

#[tokio::test]
async fn a_port_runs_at_its_speed_once_a_client_is_plugged_in_and_a_port_with_nothing_on_it_has_none() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks {
        wan: None,
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
    })
    .await
    .unwrap();
    let first = core.heard(0, Duration::from_secs(10), |o| o.port_speed.as_ref().is_some_and(|s| s.port == 3)).await;
    let since = core.heard_so_far();

    bed.plug_client(2, "laptop", "02:00:00:00:00:01", "192.168.37.10/24", LAN).await;

    let running = core
        .heard(since, Duration::from_secs(10), |o| {
            o.port_speed.as_ref().is_some_and(|s| s.port == 2 && s.speed_mbps.is_some())
        })
        .await
        .unwrap_or_else(|e| panic!("port 2 never ran at a speed: {e}; heard {:?}", core.heard_after(0)));
    assert_eq!(
        first.unwrap(),
        Observation::port_speed(PortSpeed { port: 3, ..PortSpeed::default() }),
        "nothing on port 3"
    );
    assert_eq!(running, Observation::port_speed(a_veth(2)));
}
