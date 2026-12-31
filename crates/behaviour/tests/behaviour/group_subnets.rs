//! Group subnets: each access group's subnet on the LAN bridge, beside the LAN subnet. A device the
//! DHCP area names is served from its group's subnet, every other device from the LAN subnet or the
//! newcomers' group's (below) (so
//! before Activate, when the core names none, every device stays on the LAN subnet); a device moved
//! to another group is served from its new group's subnet when it asks again; traffic between two
//! groups' subnets is routed through the box and follows the groups' rules; and the resolver answers
//! `router.home.arpa`, and mDNS `router.local`, with the box's address in the asking device's own
//! subnet, from that address, so a device that checks where the answer comes from takes it. A
//! group whose subnet is the LAN subnet itself, as Home's is from first boot (#203), is served from
//! the LAN subnet. A newcomer, a device the DHCP area names in no group, is served from the subnet of
//! the group it names for newcomers: Untrusted's from Activate on, from its very first address, so it
//! never shares Home's (#206).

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
        ..Networks::default()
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
        sites: false,
    };
    Reachability {
        groups: vec![group("home", home, &["home", "visitors"]), group("visitors", visitors, &[])],
        default_group: "visitors".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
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

/// `client` looks `router.local` up as a desktop Linux does ([`Testbed::resolve_as_a_desktop`]),
/// again until it finds the box at `appliance` or 10 seconds have passed: what it found last.
pub async fn router_local_as_a_desktop(
    bed: &Testbed,
    client: &Client,
    appliance: &str,
) -> Result<Vec<Ipv4Addr>, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let found = bed.resolve_as_a_desktop(client, "router.local").await;
        if found == Ok(vec![appliance.parse().unwrap()]) || Instant::now() > deadline {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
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
    let tablet_finds_wrenway = bed.look_up(&tablet, HOME, "wrenway.home.arpa").await;
    let phone_finds = bed.look_up(&phone, LAN, "router.home.arpa").await;
    // And router.local over mDNS, as a desktop that takes an answer only from its own subnet.
    let tablet_finds_local = router_local_as_a_desktop(&bed, &tablet, HOME).await;
    let phone_finds_local = router_local_as_a_desktop(&bed, &phone, LAN).await;
    let one_shot = bed.look_up_mdns(&tablet, "router.local").await;

    assert_eq!(tablet_finds, Ok(vec![HOME.parse().unwrap()]));
    assert_eq!(tablet_finds_wrenway, Ok(vec![HOME.parse().unwrap()]), "wrenway.home.arpa there too");
    assert_eq!(phone_finds, Ok(vec![LAN.parse().unwrap()]));
    assert_eq!(tablet_finds_local, Ok(vec![HOME.parse().unwrap()]), "the tablet, in Home's subnet");
    assert_eq!(phone_finds_local, Ok(vec![LAN.parse().unwrap()]), "the phone, in the LAN subnet");
    assert_eq!(one_shot, Ok(vec![HOME.parse().unwrap()]), "a one-shot query, answered with its own subnet's too");
}

#[tokio::test]
async fn a_group_on_the_lan_subnet_itself_is_served_from_the_lan_subnet_and_finds_the_box_there() {
    // Home's subnet is the LAN subnet (#203): the networks area names Home at the LAN's own address.
    let mut networks = networks();
    networks.groups[0].address = LAN.into();
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let phone = bed.plug_dhcp_client(3, "phone", PHONE).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks).await.expect("the networks area converges with Home on the LAN subnet");
    core.apply_reachability(reachability(&[TABLET], &[PHONE])).await.unwrap();

    core.apply_dhcp(dhcp(&[TABLET], &[PHONE])).await.expect("the DHCP area converges");
    let (tablets, phones) = (address_of(&bed, &tablet).await, address_of(&bed, &phone).await);
    // Moved to Home, the phone is served from the LAN subnet when it asks again.
    core.apply_dhcp(dhcp(&[TABLET, PHONE], &[])).await.unwrap();
    let moved = address_of(&bed, &phone).await;
    let tablet_finds = bed.look_up(&tablet, LAN, "router.home.arpa").await;

    assert!(in_subnet_of(&tablets, LAN), "the tablet, in Home: {tablets}");
    assert!(in_subnet_of(&phones, VISITORS), "the phone, in Visitors: {phones}");
    assert!(in_subnet_of(&moved, LAN), "the phone, moved to Home: {moved}");
    assert_eq!(tablet_finds, Ok(vec![LAN.parse().unwrap()]));
}

/// The box's address in Untrusted's subnet, `192.168.44.0/24`.
const UNTRUSTED: &str = "192.168.44.1";

#[tokio::test]
async fn from_activate_on_a_newcomers_first_address_is_in_untrusteds_subnet_never_in_homes() {
    // Home's subnet is the LAN subnet (#203), Untrusted's one of its own. Behind an unmanaged switch:
    // Home's tablet, a laptop found before Activate, and from Activate on a stranger nobody placed
    // and a device the recovery admits (#206).
    let networks = Networks {
        groups: vec![
            GroupNetwork { id: "home".into(), address: LAN.into(), prefix: 24, vlan: None },
            GroupNetwork { id: "untrusted".into(), address: UNTRUSTED.into(), prefix: 24, vlan: None },
        ],
        ..networks()
    };
    let group = |id: &str, devices: &[&str]| DhcpGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
    };
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(2).await;
    let tablet = bed.plug_dhcp_client_into(&switch, "tablet", TABLET).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", PHONE).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks).await.expect("the networks area converges");
    let mut reachability = reachability(&[TABLET], &[]);
    reachability.groups[1].id = "untrusted".into();
    reachability.default_group = "untrusted".into();
    core.apply_reachability(reachability).await.unwrap();

    // Before Activate the core names nobody, and newcomers are served from the LAN subnet: Home's.
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.expect("the DHCP area converges");
    let laptops_before = address_of(&bed, &laptop).await;
    // Activate: the tablet stays in Home, and newcomers are served from Untrusted's subnet.
    let recovered = "02:00:00:00:00:03";
    let activated = Dhcp {
        ports: vec![2, 3],
        groups: vec![group("home", &[TABLET]), group("untrusted", &[]), group("recovery", &[recovered])],
        newcomers: Some("untrusted".into()),
        ..Dhcp::default()
    };
    core.apply_dhcp(activated).await.unwrap();
    let stranger = bed.plug_dhcp_client_into(&switch, "stranger", "02:00:00:00:00:04").await;
    let strangers = address_of(&bed, &stranger).await;
    let admitted = bed.plug_dhcp_client_into(&switch, "admitted", recovered).await;
    let admitteds = address_of(&bed, &admitted).await;
    let tablets = address_of(&bed, &tablet).await;
    // The laptop, not placed yet, holds a LAN address, which it is refused when it asks again.
    let laptops_after = address_of(&bed, &laptop).await;
    let stranger_finds = bed.look_up(&stranger, UNTRUSTED, "router.home.arpa").await;

    assert!(in_subnet_of(&laptops_before, LAN), "before Activate, in Home's: {laptops_before}");
    assert!(in_subnet_of(&strangers, UNTRUSTED), "its very first address, in Untrusted's: {strangers}");
    assert!(in_subnet_of(&laptops_after, UNTRUSTED), "a newcomer, once it asks again: {laptops_after}");
    assert!(in_subnet_of(&tablets, LAN), "Home's tablet keeps Home's subnet: {tablets}");
    assert!(in_subnet_of(&admitteds, LAN), "the recovery's device, in a group with no subnet: {admitteds}");
    assert_eq!(stranger_finds, Ok(vec![UNTRUSTED.parse().unwrap()]), "it finds the box in its own subnet");
}
