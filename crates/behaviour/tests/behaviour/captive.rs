//! Captive access before Activate, part of reachability: the setup group is captive, and the
//! default group, so a device the core hasn't heard of yet is in it from its first DHCP request.
//! Every name it looks up, at any DNS server, is the appliance at a TTL of 0; its plain HTTP to any
//! address lands on the doorway (the core's stand-in); it reaches no other client and no internet.
//! The device driving setup is in Home, with the internet and real answers. Activate hands a state
//! without the setup group, and it routes at once, in the same call.
//!
//! What the setup group drops is logged by the kernel, which a container's network namespace
//! doesn't let through to the journal (`nf_log_all_netns`), so it is checked by hand in the lab.

use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Client, Core, EXAMPLE_AT, INTERNET, Probe, Testbed};
use wrenway_hal::{AccessGroup, Dhcp, Hal, Reachability};

use crate::{
    networks::{LAN, lease_on, networks},
    reachability::{expect, tcp},
    resolver::resolves_through,
};

/// The device driving setup.
const LAPTOP: &str = "02:00:00:00:00:01";
/// A device the core already put in the setup group.
const PHONE: &str = "02:00:00:00:00:02";
/// A device in no list: the core hasn't heard of it yet.
const STRANGER: &str = "02:00:00:00:00:99";

fn group(id: &str, devices: &[&str], reaches: &[&str], internet: bool, management: bool) -> AccessGroup {
    AccessGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
        reaches: reaches.iter().map(|r| r.to_string()).collect(),
        internet,
        management,
        captive: false,
        sites: false,
    }
}

/// The groups that route from Activate on, as the core lists them.
fn built_in(home: &[&str], untrusted: &[&str]) -> Vec<AccessGroup> {
    vec![
        group("home", home, &["home"], true, true),
        group("visitors", &[], &[], true, false),
        group("untrusted", untrusted, &[], true, false),
    ]
}

/// Before Activate: the device driving setup in Home, the others in the setup group (captive, with
/// management, no internet, reaching no group), which is the default group.
fn before_activate(driving: &[&str], setup: &[&str]) -> Reachability {
    let mut groups = built_in(driving, &[]);
    groups.push(AccessGroup { captive: true, sites: false, ..group("setup", setup, &[], false, true) });
    Reachability {
        groups,
        default_group: "setup".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
    }
}

/// From Activate on: no setup group, and Untrusted is the default group.
fn activated(home: &[&str], untrusted: &[&str]) -> Reachability {
    Reachability {
        groups: built_in(home, untrusted),
        default_group: "untrusted".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
    }
}

fn at(host: u8) -> String {
    format!("192.168.37.{host}")
}

fn ip(address: &str) -> Ipv4Addr {
    address.parse().unwrap()
}

/// The box before Activate, with the ISP on port 1 as the WAN, the core's stand-in on 80 and 443,
/// and the resolver forwarding to the ISP's DNS. On port 3, behind a switch, the laptop driving
/// setup (`192.168.37.11`) and a phone in the setup group (`192.168.37.12`); on port 2 a stranger,
/// which asks for its address by DHCP. Gives the core, the laptop, the phone, the stranger and the
/// stranger's address.
async fn before_activate_box(bed: &Testbed) -> (Core, Client, Client, Client, String) {
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_reachability(before_activate(&[LAPTOP], &[PHONE])).await.expect("the setup state converges");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    bed.serve_as_core().await;
    lease_on(&core, 1, 0).await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_client_into(&switch, "laptop", LAPTOP, &format!("{}/24", at(11)), LAN).await;
    let phone = bed.plug_client_into(&switch, "phone", PHONE, &format!("{}/24", at(12)), LAN).await;
    let stranger = bed.plug_dhcp_client(2, "stranger", STRANGER).await;
    let address = bed.ask_for_address(&stranger).await.expect("the stranger's first DHCP request is answered");
    resolves_through(bed, &laptop, 0).await;
    (core, laptop, phone, stranger, address)
}

/// What `client`'s plain HTTP to `to` (`203.0.113.10:80`) gets back for a line: the doorway's
/// stand-in echoes it.
async fn http(bed: &Testbed, client: &Client, to: &str) -> Result<String, String> {
    bed.connect(client, to).await.exchange("GET / HTTP/1.0").await
}

#[tokio::test]
async fn before_activate_a_device_in_no_list_is_captive_and_the_device_driving_setup_reaches_the_internet() {
    let bed = Testbed::start().await;
    let (_core, laptop, phone, stranger, stranger_at) = before_activate_box(&bed).await;
    let appliance = Ok(vec![(ip(LAN), 0)]);

    // Every name, asked of the appliance or of any other server, is the appliance at TTL 0.
    for client in [&stranger, &phone] {
        assert_eq!(bed.look_up_with_ttl(client, LAN, "www.example.com").await, appliance);
        assert_eq!(bed.look_up_with_ttl(client, INTERNET, "captive.example.com").await, appliance);
        assert_eq!(bed.look_up(client, LAN, "router.home.arpa").await, Ok(vec![ip(LAN)]));
    }
    // Plain HTTP to any address lands on the doorway.
    assert_eq!(http(&bed, &stranger, &format!("{INTERNET}:80")).await, Ok("GET / HTTP/1.0".into()));
    assert_eq!(http(&bed, &phone, "198.51.100.80:80").await, Ok("GET / HTTP/1.0".into()));
    // The device driving setup gets the real answers at the same time.
    assert_eq!(bed.look_up(&laptop, LAN, "www.example.com").await, Ok(vec![ip(EXAMPLE_AT[0])]));
    expect(
        &bed,
        vec![
            (&stranger, "the stranger to the internet", tcp(format!("{INTERNET}:7")), false),
            (&stranger, "the stranger to HTTPS on the internet", tcp(format!("{INTERNET}:443")), false),
            (&stranger, "the stranger to setup over HTTPS", tcp(format!("{LAN}:443")), true),
            (&stranger, "the stranger to the laptop", tcp(format!("{}:7", at(11))), false),
            (&stranger, "the stranger to the phone", tcp(format!("{}:7", at(12))), false),
            (&phone, "the phone to the internet", tcp(format!("{INTERNET}:7")), false),
            (&phone, "the phone to the stranger", tcp(format!("{stranger_at}:7")), false),
            (&laptop, "the laptop to the internet", tcp(format!("{INTERNET}:7")), true),
            (&laptop, "the laptop to setup over HTTPS", tcp(format!("{LAN}:443")), true),
            (&laptop, "the laptop to the stranger", tcp(format!("{stranger_at}:7")), false),
            (&laptop, "the laptop to the appliance's DNS", Probe::Dns(LAN.into()), true),
        ],
    )
    .await;
}

#[tokio::test]
async fn activate_routes_every_device_as_its_group_says_at_once_with_no_restart() {
    let bed = Testbed::start().await;
    let (core, laptop, phone, stranger, _) = before_activate_box(&bed).await;
    let mut laptops_download = bed.connect(&laptop, &format!("{INTERNET}:7")).await;
    assert!(laptops_download.exchange("before").await.is_ok());
    let captive = bed.look_up(&stranger, LAN, "www.example.com").await;

    let activating = Instant::now();
    core.apply_reachability(activated(&[LAPTOP], &[PHONE])).await.expect("Activate converges");
    let activated_within = activating.elapsed();

    let stranger_resolves = bed.look_up(&stranger, LAN, "www.example.com").await;
    let phone_resolves = bed.look_up(&phone, LAN, "after.example.com").await;
    let strangers_http = http(&bed, &stranger, &format!("{INTERNET}:80")).await;
    let mut strangers_download = bed.connect(&stranger, &format!("{INTERNET}:7")).await;

    assert_eq!(captive, Ok(vec![ip(LAN)]), "captive before Activate");
    assert!(activated_within < Duration::from_secs(2), "activated within {activated_within:?}");
    assert_eq!(stranger_resolves, Ok(vec![ip(EXAMPLE_AT[0])]));
    assert_eq!(phone_resolves, Ok(vec![ip(EXAMPLE_AT[0])]));
    assert!(strangers_http.is_err(), "plain HTTP goes where it was sent: {strangers_http:?}");
    assert!(strangers_download.exchange("untrusted").await.is_ok(), "Untrusted has the internet");
    assert!(laptops_download.exchange("after").await.is_ok(), "the laptop's download survives Activate");
    expect(
        &bed,
        vec![
            (&stranger, "the stranger, untrusted, to management", tcp(format!("{LAN}:443")), false),
            (&phone, "the phone, untrusted, to the internet", tcp(format!("{INTERNET}:7")), true),
            (&laptop, "the laptop to management", tcp(format!("{LAN}:443")), true),
        ],
    )
    .await;
}
