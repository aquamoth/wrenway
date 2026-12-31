//! What each port runs at: the HAL reports every port's speed, and what it and the far end
//! advertise, as the NIC tells; a port with nothing plugged in has no link, and gets its speed once a
//! client is plugged in. The testbed's ports are veths, which run at 10 Gbit/s and advertise nothing.
//! And what each port carries: the HAL tells every port's byte counters when asked (#344).

use std::time::Duration;

use wrenway_behaviour::Testbed;
use wrenway_hal::{Hal, Networks, Observation, PortCounters, PortSpeed};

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
        ..Networks::default()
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

#[tokio::test]
async fn a_ports_byte_counters_rise_with_what_a_client_on_it_sends_and_is_sent() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(crate::networks::networks(None)).await.unwrap();
    let laptop = bed.plug_client(2, "laptop", "02:00:00:00:00:01", "192.168.37.10/24", LAN).await;
    let port = |counted: Vec<PortCounters>, port: u32| counted.into_iter().find(|c| c.port == port).unwrap();

    let counted = core.port_counters().await.unwrap();
    assert_eq!(counted.iter().map(|c| c.port).collect::<Vec<_>>(), [1, 2, 3], "every port, lowest first");
    let before = port(counted, 2);
    // A ping is 84 bytes, without the frame's header, which these interfaces don't count. It may first ask
    // who has the box's address, unless the box asked for the laptop's before and it knows already.
    bed.ping(&laptop, LAN).await;
    let after = port(core.port_counters().await.unwrap(), 2);

    assert!(after.received_bytes >= before.received_bytes + 84, "{before:?} then {after:?}");
    assert!(after.sent_bytes > before.sent_bytes, "{before:?} then {after:?}");
}
