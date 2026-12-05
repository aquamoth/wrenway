//! Group subnets: each access group's subnet on the LAN bridge, beside the LAN subnet. A device the
//! DHCP area names is served from its group's subnet, every other device from the LAN subnet (so
//! before Activate, when the core names none, every device stays on the LAN subnet); a device moved
//! to another group is served from its new group's subnet when it asks again; traffic between two
//! groups' subnets is routed through the box and follows the groups' rules; and the resolver answers
//! `router.home.arpa` with the box's address in the asking device's own subnet, as mDNS does
//! `router.local` among the box's addresses.

use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Client, Core, Probe, Testbed};
use wrenway_hal::{AccessGroup, Dhcp, DhcpGroup, GroupNetwork, Hal, Networks, Reachability};

use crate::networks::LAN;

/// The box's address in Home's subnet, `192.168.42.0/24`.
pub const HOME: &str = "192.168.42.1";

/// The box's address in Visitors' subnet, `192.168.43.0/24`.
pub const VISITORS: &str = "192.168.43.1";

const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:02";

/// The LAN subnet the core picked, and Home's and Visitors' subnets with their VLANs, 10 and 20, with
/// the WAN on port 1 and no trunk: every device here is on the LAN untagged.
pub fn networks() -> Networks {
    let group = |id: &str, address: &str, vlan: u16| GroupNetwork {
        id: id.into(),
        address: address.into(),
        prefix: 24,
        vlan: Some(vlan),
    };
    Networks {
        wan: Some(1),
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![group("home", HOME, 10), group("visitors", VISITORS, 20)],
        trunks: vec![],
    }
}

/// Ports 2 and 3 served, with these devices served from Home's and Visitors' subnets.
pub fn dhcp(home: &[&str], visitors: &[&str]) -> Dhcp {
    let group = |id: &str, devices: &[&str]| DhcpGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
    };
    Dhcp { ports: vec![2, 3], groups: vec![group("home", home), group("visitors", visitors)], ..Dhcp::default() }
}

/// Home reaches itself and Visitors; Visitors reach nobody, and are the default group.
pub fn reachability(home: &[&str], visitors: &[&str]) -> Reachability {
    let group = |id: &str, devices: &[&str], reaches: &[&str]| AccessGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
        reaches: reaches.iter().map(|r| r.to_string()).collect(),
        internet: true,
        management: true,
        captive: false,
    };
    Reachability {
        groups: vec![group("home", home, &["home", "visitors"]), group("visitors", visitors, &[])],
        default_group: "visitors".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
    }
}

/// Whether `address` is in the /24 the box's `appliance` address is in, and isn't the box's own.
pub fn in_subnet_of(address: &str, appliance: &str) -> bool {
    let (address, appliance): (Ipv4Addr, Ipv4Addr) = (address.parse().unwrap(), appliance.parse().unwrap());
    address.octets()[..3] == appliance.octets()[..3] && address != appliance
}

/// The box with the group subnets, a tablet on port 2 and a phone on port 3, both asking for
/// addresses by DHCP, and the core's end, with every area but the DHCP area handed.
async fn the_box() -> (Testbed, Core, Client, Client) {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let phone = bed.plug_dhcp_client(3, "phone", PHONE).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks()).await.expect("the networks area converges with the group subnets");
    core.apply_reachability(reachability(&[TABLET], &[PHONE])).await.unwrap();
    (bed, core, tablet, phone)
}

/// `client`'s address once it asked for one, which it must get.
async fn address_of(bed: &Testbed, client: &Client) -> String {
    bed.ask_for_address(client).await.expect("an address")
}

#[tokio::test]
async fn a_device_the_dhcp_area_names_in_no_group_is_served_from_the_lan_subnet_and_one_it_names_from_its_groups() {
    let (bed, core, tablet, phone) = the_box().await;

    // Before Activate the core names nobody: every device stays on the LAN subnet.
    core.apply_dhcp(dhcp(&[], &[])).await.expect("the DHCP area converges");
    let before = address_of(&bed, &tablet).await;
    // From Activate on each device is in its group's subnet, as it asks again.
    core.apply_dhcp(dhcp(&[TABLET], &[PHONE])).await.unwrap();
    let (tablets, phones) = (address_of(&bed, &tablet).await, address_of(&bed, &phone).await);
    // Moved to Home, the phone is served from Home's subnet when it asks again: no restart.
    core.apply_dhcp(dhcp(&[TABLET, PHONE], &[])).await.unwrap();
    let moved = address_of(&bed, &phone).await;

    assert!(in_subnet_of(&before, LAN), "{before}");
    assert!(in_subnet_of(&tablets, HOME), "{tablets}");
    assert!(in_subnet_of(&phones, VISITORS), "{phones}");
    assert!(in_subnet_of(&moved, HOME), "{moved}");
}

#[tokio::test]
async fn traffic_between_two_groups_subnets_passes_the_box_and_follows_the_groups_rules() {
    let (bed, core, tablet, phone) = the_box().await;
    core.apply_dhcp(dhcp(&[TABLET], &[PHONE])).await.unwrap();
    let (tablets, phones) = (address_of(&bed, &tablet).await, address_of(&bed, &phone).await);
    assert!(in_subnet_of(&tablets, HOME) && in_subnet_of(&phones, VISITORS), "{tablets} and {phones}");

    let answered = bed
        .answered(&[
            (&tablet, Probe::Tcp(format!("{phones}:22"))),
            (&phone, Probe::Tcp(format!("{tablets}:22"))),
            (&tablet, Probe::Udp(format!("{phones}:9"))),
            (&phone, Probe::Udp(format!("{tablets}:9"))),
        ])
        .await;
    assert_eq!(answered, [true, false, true, false], "Home reaches Visitors, and Visitors nobody");
}

#[tokio::test]
async fn each_device_finds_the_appliance_at_its_address_in_the_devices_own_subnet() {
    let (bed, core, tablet, phone) = the_box().await;
    core.apply_dhcp(dhcp(&[TABLET], &[])).await.unwrap();
    let tablets = address_of(&bed, &tablet).await;
    let phones = address_of(&bed, &phone).await;
    assert!(in_subnet_of(&tablets, HOME) && in_subnet_of(&phones, LAN), "{tablets} and {phones}");

    // Each asks the DNS server its lease named: the box in its own subnet.
    let tablet_finds = bed.look_up(&tablet, HOME, "router.home.arpa").await;
    let phone_finds = bed.look_up(&phone, LAN, "router.home.arpa").await;
    let deadline = Instant::now() + Duration::from_secs(10);
    let over_mdns = loop {
        let answer = bed.look_up_mdns(&tablet, "router.local").await;
        if answer.as_ref().is_ok_and(|a| a.contains(&HOME.parse().unwrap())) || Instant::now() > deadline {
            break answer;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };

    assert_eq!(tablet_finds, Ok(vec![HOME.parse().unwrap()]));
    assert_eq!(phone_finds, Ok(vec![LAN.parse().unwrap()]));
    let over_mdns = over_mdns.expect("router.local answers over mDNS");
    assert!(over_mdns.contains(&HOME.parse().unwrap()), "{over_mdns:?} names the box in the tablet's subnet");
}
