//! Networks: the served ports form the LAN bridge holding the LAN address, every other port takes
//! a lease from upstream and reports it, and the LAN reaches the internet through NAT out of the
//! WAN port, wherever the WAN is set. Another router on a served port is reported too, from the
//! offers that answer the HAL's probe, and the box takes nothing from it.

use std::time::{Duration, Instant};

use wrenway_behaviour::{Client, Core, FOREIGN_ROUTER, INTERNET, ISP_ROUTER, Testbed, everyone_at_home};
use wrenway_hal::{Dhcp, Hal, Networks, UpstreamLease};

use super::drift::SOON;

/// The LAN the core picked: the appliance's own address on it.
pub(crate) const LAN: &str = "192.168.37.1";

pub(crate) fn networks(wan: Option<u32>) -> Networks {
    Networks { wan, lan_address: LAN.into(), lan_prefix: 24, groups: vec![], trunks: vec![], ..Networks::default() }
}

/// The lease `port` reports, among the observations after the first `since`, within seconds.
pub(crate) async fn lease_on(core: &Core, port: u32, since: usize) -> UpstreamLease {
    let heard = core
        .heard(since, Duration::from_secs(10), |o| {
            o.upstream.as_ref().is_some_and(|u| u.port == port && u.lease.is_some())
        })
        .await
        .unwrap_or_else(|e| panic!("port {port} reported no lease: {e}"));
    heard.upstream.and_then(|u| u.lease).unwrap()
}

/// `port` reports that it has no lease any more, among the observations after the first `since`.
pub(crate) async fn no_lease_on(core: &Core, port: u32, since: usize) {
    core.heard(since, Duration::from_secs(10), |o| {
        o.upstream.as_ref().is_some_and(|u| u.port == port && u.lease.is_none())
    })
    .await
    .unwrap_or_else(|e| panic!("port {port} still reports a lease: {e}"));
}

#[tokio::test]
async fn the_wans_lease_is_reported_and_a_client_on_the_lan_reaches_the_internet_through_nat() {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", "192.168.37.10/24", LAN).await;
    let core = bed.core();
    core.connect().await.unwrap();

    core.apply_networks(networks(Some(1))).await.expect("the networks area converges");
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.expect("the bridge follows the DHCP area");
    let lease = lease_on(&core, 1, 0).await;
    let mut flow = bed.connect(&tablet, &format!("{INTERNET}:7")).await;

    assert!(lease.address.starts_with("198.51.100."), "{lease:?}");
    assert_eq!(lease.gateway.as_deref(), Some(ISP_ROUTER));
    assert_eq!(flow.exchange("hello").await, Ok(format!("hello from {}", lease.address)));
}

#[tokio::test]
async fn setting_the_wan_by_hand_moves_nat_and_the_default_route_without_a_reboot() {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", "192.168.37.10/24", LAN).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    let first = lease_on(&core, 1, 0).await;
    let mut before = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    assert_eq!(before.exchange("before").await, Ok(format!("before from {}", first.address)));

    // The modem goes into port 3, which is outside the bridge, so it takes a lease of its own.
    let moved = core.heard_so_far();
    bed.move_isp(3).await;
    let second = lease_on(&core, 3, moved).await;
    no_lease_on(&core, 1, moved).await;
    core.apply_networks(networks(Some(3))).await.expect("the WAN moves");
    core.apply_dhcp(Dhcp { ports: vec![1, 2], ..Dhcp::default() }).await.expect("port 1 joins the bridge");
    let mut after = bed.connect(&tablet, &format!("{INTERNET}:7")).await;

    assert_eq!(after.exchange("after").await, Ok(format!("after from {}", second.address)));
}

#[tokio::test]
async fn a_reapply_of_the_same_state_changes_nothing_and_keeps_open_connections_leases_and_links() {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", "192.168.37.10/24", LAN).await;
    let laptop = bed.plug_dhcp_client_that_follows_its_link(3, "laptop", "02:00:00:00:00:02").await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let lease = lease_on(&core, 1, 0).await;
    bed.serve_as_core().await;
    let laptops = address_in(&bed, &laptop, LAN, Duration::from_secs(15)).await;
    assert!(laptops.is_some(), "the laptop gets an address");
    let mut to_the_box = bed.connect(&tablet, &format!("{LAN}:80")).await;
    let mut to_the_internet = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    assert_eq!(to_the_box.exchange("first").await, Ok("first".into()));
    assert_eq!(to_the_internet.exchange("first").await, Ok(format!("first from {}", lease.address)));

    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let after_a_reapply = (to_the_box.exchange("again").await, to_the_internet.exchange("again").await);
    // After a restart the HAL remembers nothing, and the core hands every area over again.
    let restarted = core.heard_so_far();
    bed.restart_hal().await;
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let after_a_restart = (to_the_box.exchange("still").await, to_the_internet.exchange("still").await);
    let heard_again = lease_on(&core, 1, restarted).await;

    assert_eq!(after_a_reapply, (Ok("again".into()), Ok(format!("again from {}", lease.address))));
    assert_eq!(after_a_restart, (Ok("still".into()), Ok(format!("still from {}", lease.address))));
    // Its internet may have been checked meanwhile; the lease is the same.
    assert_eq!((heard_again.address, heard_again.obtained), (lease.address, lease.obtained), "obtained when it was");
    assert_eq!(bed.link_drops(&laptop).await, 0, "the LAN didn't move: no link dropped");
    assert_eq!(bed.address(&laptop).await, laptops, "the laptop keeps its address");
}

#[tokio::test]
async fn another_router_on_a_served_port_is_reported_and_the_box_takes_nothing_from_it() {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", "192.168.37.10/24", LAN).await;
    let old_router = bed.plug_foreign_router(3).await;
    let core = bed.core();
    core.connect().await.unwrap();

    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let wan = lease_on(&core, 1, 0).await;
    let offered = lease_on(&core, 3, 0).await;
    let mut flow = bed.connect(&tablet, &format!("{INTERNET}:7")).await;

    assert!(offered.address.starts_with("192.0.2."), "{offered:?}");
    assert_eq!(offered.gateway.as_deref(), Some(FOREIGN_ROUTER));
    assert!(!offered.internet, "{offered:?}");
    assert_eq!(flow.exchange("hello").await, Ok(format!("hello from {}", wan.address)), "the route is still the WAN's");
    assert!(bed.answers_arp(&old_router, LAN).await, "the box answers for its own address");
    assert!(!bed.answers_arp(&old_router, &offered.address).await, "the box took the address offered");
    assert_eq!(bed.foreign_router_leases().await, "", "the box asked for the lease");
}

#[tokio::test]
async fn the_boxs_own_dhcp_server_is_no_other_router() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let phone = bed.plug_dhcp_client(3, "phone", "02:00:00:00:00:02").await;
    let core = bed.core();
    core.connect().await.unwrap();

    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let (tablets, phones) = tokio::join!(bed.ask_for_address(&tablet), bed.ask_for_address(&phone));
    let reported =
        core.heard(0, Duration::from_secs(2), |o| o.upstream.as_ref().is_some_and(|u| u.lease.is_some())).await;

    assert!(tablets.is_some() && phones.is_some(), "the box's DHCP server answers");
    assert!(reported.is_err(), "a served port reported a lease: {reported:?}");
}

/// Where the core moves the LAN to: a restore, say.
const MOVED: &str = "192.168.38.1";

/// Where it moves it to next.
const MOVED_AGAIN: &str = "192.168.39.1";

fn networks_at(lan_address: &str) -> Networks {
    Networks {
        wan: None,
        lan_address: lan_address.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    }
}

/// The address `client` holds in the /24 of `lan`, once it holds one, within `within`.
async fn address_in(bed: &Testbed, client: &Client, lan: &str, within: Duration) -> Option<String> {
    let deadline = Instant::now() + within;
    let subnet = |address: &str| address.rsplit_once('.').map(|(subnet, _)| subnet.to_string());
    loop {
        let held = bed.address(client).await;
        if held.as_deref().and_then(subnet) == subnet(lan) {
            return held;
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The areas, handed as the core hands them, with the LAN at `lan_address` and ports 2 and 3 served.
async fn hand_over_at(core: &Core, lan_address: &str) {
    core.apply_networks(networks_at(lan_address)).await.expect("the networks area converges");
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.expect("the DHCP area converges");
}

#[tokio::test]
async fn a_new_lan_subnet_drops_the_served_ports_links_so_a_laptop_there_gets_an_address_in_it_within_seconds() {
    let bed = Testbed::start().await;
    bed.read_back_every(SOON).await;
    let laptop = bed.plug_dhcp_client_that_follows_its_link(2, "laptop", "02:00:00:00:00:02").await;
    let core = bed.core();
    core.connect().await.unwrap();
    hand_over_at(&core, LAN).await;
    let first = address_in(&bed, &laptop, LAN, Duration::from_secs(15)).await;
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 2 && u.listened))
        .await
        .expect("port 2 is listened on");

    let since = core.heard_so_far();
    core.apply_networks(networks_at(MOVED)).await.expect("the LAN moves");
    let moved = address_in(&bed, &laptop, MOVED, Duration::from_secs(10)).await;
    // A few readbacks, in which nothing drifts.
    tokio::time::sleep(Duration::from_secs(3 * SOON)).await;
    let heard = core.heard_after(since);
    // After a restart, the HAL knows the LAN moved once dnsmasq serves it.
    bed.restart_hal().await;
    core.connect().await.unwrap();
    hand_over_at(&core, MOVED_AGAIN).await;
    let moved_again = address_in(&bed, &laptop, MOVED_AGAIN, Duration::from_secs(10)).await;

    assert!(first.is_some(), "the laptop gets an address in the LAN");
    assert!(moved.is_some(), "the laptop has an address in the new subnet within seconds");
    assert!(moved_again.is_some(), "and again after a restart of the HAL");
    assert_eq!(bed.link_drops(&laptop).await, 2, "its link dropped once per move, and never at the first");
    let drifts: Vec<_> = heard.iter().filter_map(|o| o.drift.as_ref()).collect();
    assert!(drifts.is_empty(), "a link the HAL drops is no drift: {drifts:?}");
    let unheard = heard.iter().filter_map(|o| o.upstream.as_ref()).find(|u| u.port == 2 && !u.listened);
    assert_eq!(unheard, None, "port 2 stays listened on: nobody touched its cable");
}
