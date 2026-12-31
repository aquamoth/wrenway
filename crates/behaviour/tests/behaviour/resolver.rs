//! The resolver and the appliance's names, standing rules: a client on the LAN resolves names
//! through the box, which forwards to the DNS servers the WAN lease names, and `router.home.arpa`
//! and `wrenway.home.arpa` to the appliance, with nothing in `home.arpa` asked upstream;
//! `router.local` and `wrenway.local` answer over mDNS on the LAN and never on the WAN, and whoever browses the
//! LAN finds the web UI; and the resolver keeps going through new DNS servers (with its
//! cache), its own crash and a HAL restart, and so does `router.local`.

use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Client, Core, EXAMPLE_AT, ISP_DNS, Listed, Testbed};
use wrenway_hal::{Dhcp, Hal, UpstreamLease};

use crate::networks::{LAN, lease_on, networks, no_lease_on};

fn ip(address: &str) -> Ipv4Addr {
    address.parse().unwrap()
}

/// The box with the ISP on port 1, the WAN, and a tablet on port 2, converged, with the WAN's lease.
async fn the_box() -> (Testbed, Core, Client, UpstreamLease) {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", "192.168.37.10/24", LAN).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.expect("the networks area converges, and the resolver with it");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.expect("the bridge follows the DHCP area");
    let lease = lease_on(&core, 1, 0).await;
    (bed, core, tablet, lease)
}

/// The box as a browser lists it, at its address `at`.
pub(crate) fn the_web_ui(at: &str, port: u16) -> Listed {
    Listed { name: "Wrenway".into(), host: "router.local".into(), address: at.into(), port }
}

/// Waits until the box answers names under `example.com` from the ISP's DNS server `n`, asking
/// for a new name each time, so no cache answers.
pub(crate) async fn resolves_through(bed: &Testbed, client: &Client, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(15);
    for attempt in 0.. {
        let answer = bed.look_up(client, LAN, &format!("try{attempt}.wait.example.com")).await;
        if answer == Ok(vec![ip(EXAMPLE_AT[n])]) {
            return;
        }
        assert!(Instant::now() < deadline, "the box never answered from {} within 15 s: {answer:?}", ISP_DNS[n]);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn a_client_on_the_lan_resolves_names_through_the_box_and_router_home_arpa_to_the_appliance() {
    let (bed, _core, tablet, _) = the_box().await;

    resolves_through(&bed, &tablet, 0).await;
    let name = bed.look_up(&tablet, LAN, "www.example.com").await;
    let appliance = bed.look_up(&tablet, LAN, "router.home.arpa").await;
    let by_the_projects_name = bed.look_up(&tablet, LAN, "wrenway.home.arpa").await;
    let elsewhere = bed.look_up(&tablet, LAN, "printer.home.arpa").await;

    assert_eq!(name, Ok(vec![ip(EXAMPLE_AT[0])]));
    assert_eq!(appliance, Ok(vec![ip(LAN)]));
    assert_eq!(by_the_projects_name, Ok(vec![ip(LAN)]), "wrenway.home.arpa is the appliance too");
    assert_eq!(elsewhere, Err("NXDOMAIN".into()), "the box answers for home.arpa itself");
}

#[tokio::test]
async fn nothing_in_home_arpa_is_asked_upstream() {
    let (bed, _core, tablet, _) = the_box().await;
    resolves_through(&bed, &tablet, 0).await;

    let appliance = bed.look_up(&tablet, LAN, "router.home.arpa").await;
    let elsewhere = bed.look_up(&tablet, LAN, "printer.home.arpa").await;
    // A name the box does forward, asked last: the ISP's log has caught up once it has this one.
    let forwarded = bed.look_up(&tablet, LAN, "last.example.com").await;
    let asked = bed.asked_upstream().await;

    assert_eq!(appliance, Ok(vec![ip(LAN)]));
    assert_eq!(elsewhere, Err("NXDOMAIN".into()));
    assert_eq!(forwarded, Ok(vec![ip(EXAMPLE_AT[0])]));
    assert!(asked.iter().any(|name| name == "last.example.com"), "the ISP logs what the box forwards: {asked:?}");
    assert!(!asked.iter().any(|name| name.ends_with("home.arpa")), "home.arpa stays in the box: {asked:?}");
}

#[tokio::test]
async fn router_local_and_wrenway_local_answer_over_mdns_on_the_lan_and_nothing_answers_on_the_wan() {
    let (bed, _core, tablet, lease) = the_box().await;
    let isp = bed.isp();

    let deadline = Instant::now() + Duration::from_secs(10);
    let on_the_lan = loop {
        let answer = bed.look_up_mdns(&tablet, "router.local").await;
        if answer.is_ok() || Instant::now() > deadline {
            break answer;
        }
    };
    let wrenway_local = bed.look_up_mdns(&tablet, "wrenway.local").await;
    let mdns_on_the_wan = bed.look_up_mdns(&isp, "router.local").await;
    let wrenway_local_on_the_wan = bed.look_up_mdns(&isp, "wrenway.local").await;
    let dns_on_the_wan = bed.look_up(&isp, &lease.address, "router.home.arpa").await;

    assert_eq!(on_the_lan, Ok(vec![ip(LAN)]));
    assert_eq!(wrenway_local, Ok(vec![ip(LAN)]));
    assert_eq!(mdns_on_the_wan, Err("no answer from 224.0.0.251:5353 within 1 s".into()));
    assert_eq!(wrenway_local_on_the_wan, Err("no answer from 224.0.0.251:5353 within 1 s".into()));
    assert_eq!(dns_on_the_wan, Err(format!("no answer from {}:53 within 1 s", lease.address)));
}

#[tokio::test]
async fn whoever_browses_the_lan_finds_the_web_ui_and_whoever_browses_the_wan_finds_nothing() {
    let (bed, _core, tablet, _) = the_box().await;
    let isp = bed.isp();
    bed.record_searches(&isp).await;

    for (kind, port) in [("_https._tcp", 443), ("_http._tcp", 80)] {
        assert_eq!(bed.browse(&tablet, kind).await, [the_web_ui(LAN, port)], "{kind}");
        assert_eq!(bed.browse(&isp, kind).await, [], "{kind} on the WAN");
    }
    let sent = bed.what_reached(&isp).await;
    assert!(!sent.contains("Wrenway") && !sent.contains("router.local"), "{sent}");
}

#[tokio::test]
async fn new_dns_servers_from_the_wan_lease_are_used_and_the_cache_survives() {
    let (bed, core, tablet, _) = the_box().await;
    resolves_through(&bed, &tablet, 0).await;
    let before = bed.look_up(&tablet, LAN, "www.example.com").await;

    // The ISP moves to its other DNS server, and its modem restarts: the box takes a new lease.
    bed.isp_names_dns(ISP_DNS[1]).await;
    let since = core.heard_so_far();
    bed.unplug_isp().await;
    no_lease_on(&core, 1, since).await;
    bed.replug_isp(1).await;
    lease_on(&core, 1, since).await;
    resolves_through(&bed, &tablet, 1).await;
    let after = bed.look_up(&tablet, LAN, "www.example.com").await;

    assert_eq!(before, Ok(vec![ip(EXAMPLE_AT[0])]));
    assert_eq!(after, Ok(vec![ip(EXAMPLE_AT[0])]), "the first server's answer, from the cache: no restart");
}

#[tokio::test]
async fn the_resolver_comes_back_by_itself_after_a_crash_and_it_and_router_local_keep_answering_while_the_hal_restarts()
{
    let (bed, _core, tablet, _) = the_box().await;
    resolves_through(&bed, &tablet, 0).await;

    bed.crash_resolver().await;
    // Its unit starts it again, from the file the HAL wrote, forwarders and all.
    resolves_through(&bed, &tablet, 0).await;
    let after_the_crash = bed.look_up(&tablet, LAN, "router.home.arpa").await;
    // Its lifetime isn't the HAL's: with the HAL restarted and handed nothing yet, it still answers.
    bed.restart_hal().await;
    let while_the_hal_restarts = bed.look_up(&tablet, LAN, "www.example.com").await;
    let router_local_meanwhile = bed.look_up_mdns(&tablet, "router.local").await;

    assert_eq!(after_the_crash, Ok(vec![ip(LAN)]));
    assert_eq!(while_the_hal_restarts, Ok(vec![ip(EXAMPLE_AT[0])]));
    assert_eq!(router_local_meanwhile, Ok(vec![ip(LAN)]), "nor is the mDNS responder's");
}
