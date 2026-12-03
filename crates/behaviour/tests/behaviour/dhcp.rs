//! DHCP: a device on a served port gets an address in the LAN subnet and the core hears its lease;
//! nothing is served on the WAN or on a port outside the bridge; and neither a crash of the DHCP
//! server nor a restart of the HAL loses a lease.

use std::{net::Ipv4Addr, time::Duration};

use wrenway_behaviour::{Core, Testbed};
use wrenway_hal::{Dhcp, Hal, Lease, Networks};

/// The LAN the core picked: the appliance's own address on it.
const LAN: &str = "192.168.37.1";

fn networks(lan_address: &str) -> Networks {
    Networks { wan: Some(1), lan_address: lan_address.into(), lan_prefix: 24, groups: vec![], trunks: vec![] }
}

/// Whether `address` is in the /24 of `lan`, and isn't the appliance's own.
fn in_the_lan(address: &str, lan: &str) -> bool {
    let (address, lan): (Ipv4Addr, Ipv4Addr) = (address.parse().unwrap(), lan.parse().unwrap());
    address.octets()[..3] == lan.octets()[..3] && address != lan
}

/// The lease of the device with `hardware_address` that the core heard, among the observations after
/// the first `since`, within seconds.
async fn lease_of(core: &Core, hardware_address: &str, since: usize) -> Lease {
    let heard = core
        .heard(since, Duration::from_secs(10), |o| {
            o.lease.as_ref().is_some_and(|l| l.hardware_address == hardware_address)
        })
        .await
        .unwrap_or_else(|e| panic!("the core heard no lease of {hardware_address}: {e}"));
    heard.lease.unwrap()
}

#[tokio::test]
async fn a_device_on_a_served_port_gets_an_address_in_the_lan_subnet_and_the_core_hears_its_lease() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let core = bed.core();
    core.connect().await.unwrap();

    core.apply_networks(networks(LAN)).await.expect("the networks area converges");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.expect("the DHCP area converges");
    let address = bed.ask_for_address(&tablet).await.expect("the tablet gets an address");
    let lease = lease_of(&core, "02:00:00:00:00:01", 0).await;

    assert!(in_the_lan(&address, LAN), "{address}");
    assert_eq!(
        lease,
        Lease { hardware_address: "02:00:00:00:00:01".into(), ip_address: address, hostname: Some("tablet".into()) }
    );
}

#[tokio::test]
async fn no_address_is_handed_out_on_the_wan_or_on_a_port_outside_the_bridge() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let on_the_wan = bed.plug_dhcp_client(1, "modem-side", "02:00:00:00:00:02").await;
    let outside = bed.plug_dhcp_client(3, "old-router", "02:00:00:00:00:03").await;
    let core = bed.core();
    core.connect().await.unwrap();

    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    let (served, wan, outside_the_bridge) =
        tokio::join!(bed.ask_for_address(&tablet), bed.ask_for_address(&on_the_wan), bed.ask_for_address(&outside));

    assert!(served.is_some(), "the DHCP server runs, on the served port");
    assert_eq!(wan, None, "the WAN");
    assert_eq!(outside_the_bridge, None, "a port outside the bridge");
}

#[tokio::test]
async fn the_dhcp_server_comes_back_after_a_crash_and_no_lease_is_lost_to_it_or_to_a_hal_restart() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let phone = bed.plug_dhcp_client(3, "phone", "02:00:00:00:00:02").await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let first = bed.ask_for_address(&tablet).await.expect("the tablet gets an address");
    lease_of(&core, "02:00:00:00:00:01", 0).await;

    // systemd starts the crashed server again, and the HAL follows it.
    let crashed = core.heard_so_far();
    bed.crash_dhcp_server().await;
    let second = bed.ask_for_address(&phone).await.expect("the phone gets an address after the crash");
    let phones = lease_of(&core, "02:00:00:00:00:02", crashed).await;
    // The HAL restarts, and the core connects again and hears what the HAL knows first.
    let restarted = core.heard_so_far();
    bed.restart_hal().await;
    core.connect().await.unwrap();
    let tablets_again = lease_of(&core, "02:00:00:00:00:01", restarted).await;
    let phones_again = lease_of(&core, "02:00:00:00:00:02", restarted).await;
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let asked_again = bed.ask_for_address(&tablet).await;

    assert_eq!(phones.ip_address, second);
    assert_eq!((tablets_again.ip_address, phones_again.ip_address), (first.clone(), second));
    assert_eq!(asked_again, Some(first), "the tablet keeps its address");
}

#[tokio::test]
async fn a_new_lan_subnet_is_served_at_once_and_a_device_asking_again_moves_into_it() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    let before = bed.ask_for_address(&tablet).await.expect("an address in the first subnet");

    // Before Activate, an upstream lease in the LAN subnet makes the core pick another.
    let moved = core.heard_so_far();
    core.apply_networks(networks("192.168.38.1")).await.expect("the LAN moves");
    let after = bed.ask_for_address(&tablet).await.expect("an address in the new subnet");
    // The server keeps the leases it handed out before, so the core may hear the old one again too.
    let heard =
        core.heard(moved, Duration::from_secs(10), |o| o.lease.as_ref().is_some_and(|l| l.ip_address == after)).await;

    assert!(in_the_lan(&before, LAN), "{before}");
    assert!(in_the_lan(&after, "192.168.38.1"), "{after}");
    assert!(heard.is_ok(), "the core heard no lease of {after}");
}
