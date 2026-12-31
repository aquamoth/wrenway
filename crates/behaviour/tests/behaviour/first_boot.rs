//! First boot: a box with a port plugged into someone else's network, which has a DHCP server and
//! devices of its own, never answers a DHCP client there, while a device on another port still gets
//! its address within seconds.
//!
//! The suite plays the core's part as the core does it until Activate: it serves a port once the HAL
//! reports it `listened`, unless a lease was heard there, and the first port with a lease is the WAN.

use std::{
    cell::Cell,
    collections::BTreeMap,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Core, ISP_ROUTER, Testbed};
use wrenway_hal::{Dhcp, Hal, Networks, Observation, Upstream};

/// The LAN the core picked: the appliance's own address on it.
const LAN: &str = "192.168.37.1";

/// How long a device on another port may wait for its address, from when the core first hands the
/// HAL its areas: the HAL listens for six seconds, and the box's dnsmasq pings an address for three
/// before it first offers it, which a device that asks every three seconds waits up to nine for.
const WITHIN: Duration = Duration::from_secs(25);

fn networks(wan: Option<u32>) -> Networks {
    Networks { wan, lan_address: LAN.into(), lan_prefix: 24, groups: vec![], trunks: vec![], ..Networks::default() }
}

/// What the core hands the HAL from what each port reported, before Activate: the WAN is the port
/// that got a lease first, and a port is served once the HAL has listened there, unless a lease was
/// heard there.
fn derive(ports: &BTreeMap<u32, Upstream>) -> (Networks, Dhcp) {
    let leased = || ports.values().filter_map(|u| Some((u.lease.as_ref()?.obtained, u.port)));
    let wan = leased().min().map(|(_, port)| port);
    let served = ports.values().filter(|u| u.listened && u.lease.is_none()).map(|u| u.port).collect();
    (networks(wan), Dhcp { ports: served, ..Dhcp::default() })
}

/// Plays the core until `done`: follows what each port reports, and hands the networks area and the
/// DHCP area whenever they change. Gives every report it heard.
async fn play_the_core(core: &Core, done: &Cell<bool>) -> Vec<Upstream> {
    let mut ports = BTreeMap::new();
    let mut reports = vec![];
    let mut handed = derive(&ports);
    core.apply_networks(handed.0.clone()).await.unwrap();
    core.apply_dhcp(handed.1.clone()).await.unwrap();
    let mut heard = 0;
    while !done.get() {
        let new = core.heard_after(heard);
        heard += new.len();
        for upstream in new.into_iter().filter_map(|o| o.upstream) {
            ports.insert(upstream.port, upstream.clone());
            reports.push(upstream);
        }
        let now = derive(&ports);
        if now.0 != handed.0 {
            core.apply_networks(now.0.clone()).await.unwrap();
        }
        if now.1 != handed.1 {
            core.apply_dhcp(now.1.clone()).await.unwrap();
        }
        handed = now;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    reports
}

#[tokio::test]
async fn plugged_into_another_network_the_box_never_answers_dhcp_there_and_a_device_on_another_port_gets_its_address() {
    let bed = Testbed::start().await;
    // Someone else's network on port 1: a router handing out addresses (the ISP), and a device of
    // its own that keeps asking for its address.
    let household = bed.plug_switch(1).await;
    bed.record_dhcp_answers_from(1).await;
    bed.plug_isp_into(&household).await;
    let neighbour = bed.plug_dhcp_client_into(&household, "neighbour", "02:00:00:00:00:21").await;
    let laptop = bed.plug_dhcp_client(2, "laptop", "02:00:00:00:00:01").await;
    let core = bed.core();
    core.connect().await.unwrap();
    let start = Instant::now();
    let done = Cell::new(false);

    let laptop_got = async {
        let got = loop {
            match bed.ask_for_address(&laptop).await {
                Some(address) => break Some((address, start.elapsed())),
                None if start.elapsed() > WITHIN * 2 => break None,
                None => {}
            }
        };
        done.set(true);
        got
    };
    let neighbour_got = async {
        let mut got = vec![];
        while !done.get() {
            got.push(bed.ask_for_address(&neighbour).await);
        }
        got
    };
    let (reports, laptop_got, neighbour_got) = tokio::join!(play_the_core(&core, &done), laptop_got, neighbour_got);

    let (address, after) = laptop_got.expect("the laptop got no address");
    let wan = reports.iter().rev().find(|u| u.port == 1).and_then(|u| u.lease.clone()).expect("port 1 has a lease");
    let quiet_on_1 = reports.iter().find(|u| u.port == 1 && u.listened && u.lease.is_none());
    assert_eq!(bed.dhcp_answers_from(1).await, "", "the box answered DHCP on the household's network");
    assert!(address.starts_with("192.168.37."), "{address}");
    assert!(after < WITHIN, "the laptop got its address only after {after:?}");
    assert_eq!(wan.gateway.as_deref(), Some(ISP_ROUTER), "{wan:?}");
    assert_eq!(quiet_on_1, None, "port 1 was reported listened with no router heard");
    // Each time it asked, it got its own router's address, if any answered in time.
    let neighbour_got: Vec<_> = neighbour_got.into_iter().flatten().collect();
    assert!(!neighbour_got.is_empty(), "the household's device never got an address");
    for got in &neighbour_got {
        assert!(got.starts_with("198.51.100."), "the household's device got {got}, not its own router's address");
    }
    assert!(reports.iter().all(|u| u.port != 3 || !u.listened), "port 3 has no cable");
}

#[tokio::test]
async fn a_core_that_connects_again_hears_first_each_port_the_hal_has_listened_on() {
    let bed = Testbed::start().await;
    bed.plug_dhcp_client(2, "laptop", "02:00:00:00:00:01").await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(None)).await.unwrap();
    core.apply_dhcp(Dhcp::default()).await.unwrap();
    let listened_on_2 = |o: &Observation| o.upstream.as_ref().is_some_and(|u| u.port == 2 && u.listened);
    core.heard(0, Duration::from_secs(15), listened_on_2).await.expect("port 2 listened on");

    // The core restarted: it connects again, and hears what is so now first.
    let again = core.heard_so_far();
    core.connect().await.unwrap();
    let heard_again = core.heard(again, Duration::from_secs(5), listened_on_2).await;

    assert!(heard_again.is_ok(), "the core never heard again that port 2 was listened on");
}
