//! Observations: what the HAL sees on its own and reports. So far what each port sees upstream:
//! its lease, and whether the internet check passes over it. The check means that the check host
//! resolves and HTTPS opens to it with a certificate the box's trust store verifies, over that
//! port's own lease.

use std::time::Duration;

use wrenway_behaviour::{Core, Https, Testbed};
use wrenway_hal::{Dhcp, Hal, Networks, Observation, UpstreamLease};

/// The LAN the core picked: the appliance's own address on it.
const LAN: &str = "192.168.37.1";

fn networks(wan: Option<u32>) -> Networks {
    Networks { wan, lan_address: LAN.into(), lan_prefix: 24, groups: vec![], trunks: vec![], ..Networks::default() }
}

/// Whether `observation` is a report of a lease on `port` that `matches`.
fn lease_on(observation: &Observation, port: u32, matches: impl Fn(&UpstreamLease) -> bool) -> bool {
    observation.upstream.as_ref().is_some_and(|u| u.port == port && u.lease.as_ref().is_some_and(&matches))
}

/// The first lease reported on `port` after the first `since` observations that `matches`,
/// within `seconds`.
async fn heard_on(
    core: &Core,
    port: u32,
    since: usize,
    seconds: u64,
    matches: impl Fn(&UpstreamLease) -> bool,
) -> UpstreamLease {
    let heard = core
        .heard(since, Duration::from_secs(seconds), |o| lease_on(o, port, &matches))
        .await
        .unwrap_or_else(|e| panic!("port {port}: {e}"));
    heard.upstream.and_then(|u| u.lease).unwrap()
}

/// Whether `port` reports internet, after the first `since` observations, within `seconds`.
async fn internet_within(core: &Core, port: u32, since: usize, seconds: u64) -> bool {
    core.heard(since, Duration::from_secs(seconds), |o| lease_on(o, port, |l| l.internet)).await.is_ok()
}

#[tokio::test]
async fn the_wan_reports_internet_once_the_check_passes_and_none_while_https_is_down_beyond_its_modem() {
    let bed = Testbed::start().await;
    bed.internet_check_every(2, 1).await;
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();

    let up = heard_on(&core, 1, 0, 15, |l| l.internet).await;
    let stopped = core.heard_so_far();
    bed.stop_https().await;
    let down = heard_on(&core, 1, stopped, 15, |l| !l.internet).await;

    assert!(up.reached_internet.is_some(), "{up:?}");
    assert_eq!(down.reached_internet, up.reached_internet, "it first reached the internet then, and still did");
    assert_eq!(down.obtained, up.obtained, "the same lease");
}

#[tokio::test]
async fn a_certificate_the_trust_store_doesnt_know_is_no_internet() {
    let bed = Testbed::start().await;
    bed.internet_check_every(2, 1).await;
    bed.plug_isp(1).await;
    // A captive upstream: the check host resolves, and HTTPS opens with a certificate of its own.
    bed.serve_https(Https::Unknown).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    heard_on(&core, 1, 0, 10, |_| true).await;

    // Long enough for the first check and the next.
    let while_captive = internet_within(&core, 1, 0, 3).await;
    let trusted = core.heard_so_far();
    bed.serve_https(Https::Trusted).await;
    let once_trusted = internet_within(&core, 1, trusted, 15).await;

    assert!(!while_captive, "no internet while the certificate is unknown");
    assert!(once_trusted, "internet once the certificate is trusted");
}

#[tokio::test]
async fn each_port_is_checked_over_its_own_lease_never_through_the_default_route() {
    let bed = Testbed::start().await;
    bed.internet_check_every(2, 1).await;
    bed.plug_isp(1).await;
    bed.plug_dead_modem(3).await;
    let core = bed.core();
    core.connect().await.unwrap();

    // The WAN set by hand to the dead modem: the default route leads nowhere, and port 1's check
    // passes over its own lease only.
    core.apply_networks(networks(Some(3))).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    let isp = heard_on(&core, 1, 0, 15, |l| l.internet).await;
    heard_on(&core, 3, 0, 10, |_| true).await;
    // The WAN back on the ISP: the default route reaches the internet, and port 3's check still
    // goes over the dead modem's lease, again and again.
    let moved = core.heard_so_far();
    core.apply_networks(networks(Some(1))).await.unwrap();
    let modem_while_wan_elsewhere = internet_within(&core, 3, moved, 4).await;

    assert!(isp.reached_internet.is_some());
    assert!(!modem_while_wan_elsewhere, "port 3 reached the internet, but not through its own lease");
    assert!(!internet_within(&core, 3, 0, 0).await, "port 3 never reported internet");
}
