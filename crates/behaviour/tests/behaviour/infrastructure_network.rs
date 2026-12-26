//! The Infrastructure network (#179): the core hands the network of the switches and access points
//! the owner trusted as a group of its own, `infrastructure`, with a subnet and a VLAN, carried on
//! the trunks like a group VLAN. A switch whose management address is on that VLAN gets its address
//! in the Infrastructure subnet by DHCP, reaches the box's DNS and RADIUS and the internet, but no
//! household device; only a group with management access reaches it. Before Activate the group VLANs
//! aren't handed, so a trunk carries the Infrastructure VLAN alone, and a device on the LAN and a
//! switch on the Infrastructure VLAN each find `router.local` and `router.home.arpa` at the box's
//! address in their own subnet. So does every device after Activate, whether its group has
//! management access or not.

use wrenway_behaviour::{Client, Core, INTERNET, Probe, RadiusAnswer, Testbed};
use wrenway_hal::{
    AccessGroup, Dhcp, DhcpGroup, GroupNetwork, Hal, Networks, Observation, Presence, Radius, RadiusDevice,
};

use crate::{
    group_subnets::{HOME, VISITORS, dhcp, in_subnet_of, networks, reachability, router_local_as_a_desktop},
    networks::LAN,
};

/// The box's address in the Infrastructure network's subnet, `192.168.61.0/24`, and its VLAN.
const INFRASTRUCTURE: &str = "192.168.61.1";
const INFRASTRUCTURE_VLAN: u16 = 99;

/// Home's VLAN and Visitors', as [`networks`] names them.
const HOME_VLAN: u16 = 10;
const VISITORS_VLAN: u16 = 20;

/// The trusted switch's management interface, a tablet in Home on the LAN untagged, and a phone on
/// Visitors' VLAN.
const SWITCH: &str = "02:00:00:00:00:21";
const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:02";
/// A laptop on the LAN untagged that the DHCP area names in no group, so it is on the LAN subnet.
const LAPTOP: &str = "02:00:00:00:00:03";

const SECRET: &str = "an3xamplesecret4radius";

/// The group subnets (with their VLANs from Activate on, none before) and the Infrastructure
/// network, with port 2 a trunk.
fn with_infrastructure(activated: bool) -> Networks {
    let mut networks = networks();
    for group in &mut networks.groups {
        group.vlan = group.vlan.filter(|_| activated);
    }
    networks.groups.push(GroupNetwork {
        id: "infrastructure".into(),
        address: INFRASTRUCTURE.into(),
        prefix: 24,
        vlan: Some(INFRASTRUCTURE_VLAN),
    });
    Networks { trunks: vec![2], ..networks }
}

/// The box with the ISP on port 1, the tablet in Home, the switch in the Infrastructure network,
/// which Home reaches and which reaches nobody, served from its subnet by hardware address, and the
/// core observing it once the WAN has its lease.
async fn the_box(activated: bool) -> (Testbed, Core) {
    the_box_with_presence(activated, None).await
}

async fn the_box_with_presence(activated: bool, presence: Option<(u32, u64)>) -> (Testbed, Core) {
    let bed = Testbed::start().await;
    if let Some((reachable_ms, grace_seconds)) = presence {
        bed.presence_timing(reachable_ms, grace_seconds).await;
    }
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(with_infrastructure(activated)).await.expect("the networks area converges");
    let mut rules = reachability(&[TABLET], &[PHONE]);
    rules.groups[0].reaches.push("infrastructure".into());
    rules.groups.push(AccessGroup {
        id: "infrastructure".into(),
        devices: vec![SWITCH.into()],
        reaches: vec![],
        internet: true,
        management: false,
        captive: false,
        sites: false,
    });
    rules.groups[1].management = false;
    core.apply_reachability(rules).await.unwrap();
    let mut served = dhcp(&[TABLET], &[PHONE]);
    served.groups.push(DhcpGroup { id: "infrastructure".into(), devices: vec![SWITCH.into()] });
    core.apply_dhcp(served).await.unwrap();
    core.heard(0, std::time::Duration::from_secs(10), |o| {
        o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some())
    })
    .await
    .expect("the WAN's lease");
    (bed, core)
}

async fn address_of(bed: &Testbed, client: &Client) -> String {
    bed.ask_for_address(client).await.expect("an address")
}

fn tcp(to: impl std::fmt::Display) -> Probe {
    Probe::Tcp(to.to_string())
}

#[tokio::test]
async fn a_trusted_switch_on_the_infrastructure_vlan_reaches_the_box_and_the_internet_but_no_device_and_home_reaches_it()
 {
    let (bed, core) = the_box(true).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN, VISITORS_VLAN, INFRASTRUCTURE_VLAN]).await;
    let management = bed.plug_dhcp_client_on_vlan(&switch, "management", SWITCH, INFRASTRUCTURE_VLAN).await;
    let phone = bed.plug_dhcp_client_on_vlan(&switch, "phone", PHONE, VISITORS_VLAN).await;
    let tablet = bed.plug_dhcp_client(3, "tablet", TABLET).await;
    let (managements, phones, tablets) =
        (address_of(&bed, &management).await, address_of(&bed, &phone).await, address_of(&bed, &tablet).await);
    assert!(in_subnet_of(&managements, INFRASTRUCTURE), "{managements}: its address in the Infrastructure subnet");
    assert!(in_subnet_of(&phones, VISITORS) && in_subnet_of(&tablets, HOME), "{phones} and {tablets}");

    let answered = bed
        .answered(&[
            (&management, tcp(format!("{INTERNET}:7"))),
            (&management, Probe::Dns(INFRASTRUCTURE.into())),
            (&management, tcp(format!("{tablets}:22"))),
            (&management, tcp(format!("{phones}:22"))),
            (&management, tcp(format!("{INFRASTRUCTURE}:443"))),
            (&tablet, tcp(format!("{managements}:22"))),
            (&phone, tcp(format!("{managements}:22"))),
        ])
        .await;
    assert_eq!(
        answered,
        [true, true, false, false, false, true, false],
        "the switch reaches the internet and the box's DNS, no device and no management; Home reaches it, Visitors don't"
    );

    // The box's name from each, at the box's address in its own subnet: neither the switch nor the
    // phone has management access, and each finds it all the same, as it finds router.local.
    let found = [
        bed.look_up(&management, INFRASTRUCTURE, "router.home.arpa").await,
        bed.look_up(&phone, VISITORS, "router.home.arpa").await,
        bed.look_up(&tablet, HOME, "router.home.arpa").await,
    ];
    assert_eq!(found, [INFRASTRUCTURE, VISITORS, HOME].map(|at| Ok(vec![at.parse().unwrap()])));

    let radius = Radius {
        secret: SECRET.into(),
        clients: vec![managements.clone()],
        devices: vec![RadiusDevice { hardware_address: TABLET.into(), vlan: Some(HOME_VLAN) }],
        default_vlan: None,
    };
    core.apply_radius(radius).await.expect("the RADIUS area converges");
    assert_eq!(
        bed.ask_radius(&management, INFRASTRUCTURE, TABLET, 3, SECRET).await,
        Some(RadiusAnswer::Accepted { vlan: Some(HOME_VLAN) }),
        "its RADIUS requests on the Infrastructure VLAN are answered"
    );
}

#[tokio::test]
async fn before_activate_a_trunk_carries_the_infrastructure_vlan_alone() {
    let (bed, _core) = the_box(false).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN, INFRASTRUCTURE_VLAN]).await;
    let management = bed.plug_dhcp_client_on_vlan(&switch, "management", SWITCH, INFRASTRUCTURE_VLAN).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", TABLET, HOME_VLAN).await;

    let managements = address_of(&bed, &management).await;

    assert!(in_subnet_of(&managements, INFRASTRUCTURE), "{managements}");
    assert_eq!(bed.ask_for_address(&laptop).await, None, "no group VLAN is carried before Activate");
}

#[tokio::test]
async fn before_activate_a_device_on_the_lan_and_a_switch_on_the_infrastructure_vlan_each_find_the_box_by_name_in_their_own_subnet()
 {
    let (bed, _core) = the_box(false).await;
    let switch = bed.plug_vlan_switch(2, &[INFRASTRUCTURE_VLAN]).await;
    let management = bed.plug_dhcp_client_on_vlan(&switch, "management", SWITCH, INFRASTRUCTURE_VLAN).await;
    let laptop = bed.plug_dhcp_client(3, "laptop", LAPTOP).await;
    let (managements, laptops) = (address_of(&bed, &management).await, address_of(&bed, &laptop).await);
    assert!(in_subnet_of(&managements, INFRASTRUCTURE) && in_subnet_of(&laptops, LAN), "{managements} and {laptops}");

    // The bridge holds the LAN subnet, every group subnet and the Infrastructure network's: each
    // device takes an answer only from the box's address in its own.
    let laptop_finds = router_local_as_a_desktop(&bed, &laptop, LAN).await;
    let switch_finds = router_local_as_a_desktop(&bed, &management, INFRASTRUCTURE).await;
    let laptop_looks_up = bed.look_up(&laptop, LAN, "router.home.arpa").await;
    let switch_looks_up = bed.look_up(&management, INFRASTRUCTURE, "router.home.arpa").await;

    assert_eq!(laptop_finds, Ok(vec![LAN.parse().unwrap()]), "the laptop, in the LAN subnet");
    assert_eq!(switch_finds, Ok(vec![INFRASTRUCTURE.parse().unwrap()]), "the switch, on the Infrastructure VLAN");
    assert_eq!(laptop_looks_up, Ok(vec![LAN.parse().unwrap()]), "router.home.arpa, in the LAN subnet");
    assert_eq!(switch_looks_up, Ok(vec![INFRASTRUCTURE.parse().unwrap()]), "and on the Infrastructure VLAN");
}

/// Whether `observation` says `hardware_address` is online at `ip_address`, on `vlan` (none: the LAN
/// untagged).
fn online_on(observation: &Observation, hardware_address: &str, ip_address: &str, vlan: Option<u16>) -> bool {
    observation.presence == Some(Presence::online(hardware_address, Some(ip_address.into())).on_vlan(vlan))
}

#[tokio::test]
async fn a_switch_whose_management_is_on_the_infrastructure_vlan_is_online_on_it_and_a_device_on_the_lan_untagged_on_none()
 {
    let (bed, core) = the_box(true).await;
    let switch = bed.plug_vlan_switch(2, &[INFRASTRUCTURE_VLAN]).await;
    let management = bed.plug_dhcp_client_on_vlan(&switch, "management", SWITCH, INFRASTRUCTURE_VLAN).await;
    let tablet = bed.plug_dhcp_client(3, "tablet", TABLET).await;
    let (managements, tablets) = (address_of(&bed, &management).await, address_of(&bed, &tablet).await);

    // Each talks to the box, so the box hears it answer.
    let answered =
        bed.answered(&[(&management, Probe::Dns(INFRASTRUCTURE.into())), (&tablet, tcp(format!("{HOME}:443")))]).await;
    assert_eq!(answered, [true, true]);

    let within = std::time::Duration::from_secs(15);
    let on_99 = core.heard(0, within, |o| online_on(o, SWITCH, &managements, Some(INFRASTRUCTURE_VLAN))).await;
    let untagged = core.heard(0, within, |o| online_on(o, TABLET, &tablets, None)).await;
    assert!(on_99.is_ok(), "the switch, at {managements} on VLAN {INFRASTRUCTURE_VLAN}: {on_99:?}");
    assert!(untagged.is_ok(), "the tablet, at {tablets} untagged: {untagged:?}");
}

/// As a real switch goes through its steps (#199): its management answers on the LAN untagged
/// first, served from the Infrastructure subnet by its hardware address, and asks for its address
/// again from scratch, as when its settings change; then the owner moves it onto the Infrastructure
/// VLAN, where it answers alone. Each time dnsmasq serves it, it puts it in the ARP cache itself,
/// which leaves the entry unprobed unless the HAL makes it managed again.
#[tokio::test]
async fn a_switch_whose_management_moves_from_the_lan_untagged_onto_the_infrastructure_vlan_is_online_on_it() {
    // Shorten reachability, but keep the appliance's 15 s grace. The bridge entry can fail
    // while the new VLAN entry still waits for the kernel's first probe (5 s). With a 3 s
    // grace the box can forget both entries before that probe, even after DNS answered.
    let (bed, core) = the_box_with_presence(true, Some((2_000, 15))).await;
    let switch = bed.plug_vlan_switch(2, &[INFRASTRUCTURE_VLAN]).await;
    let management = bed.plug_dhcp_client_into(&switch, "management", SWITCH).await;
    let untagged = address_of(&bed, &management).await;
    assert!(in_subnet_of(&untagged, INFRASTRUCTURE), "{untagged}: served from the Infrastructure subnet untagged");
    assert_eq!(bed.answered(&[(&management, Probe::Dns(INFRASTRUCTURE.into()))]).await, [true]);
    let within = std::time::Duration::from_secs(15);
    let heard = core.heard(0, within, |o| online_on(o, SWITCH, &untagged, None)).await;
    assert!(heard.is_ok(), "the switch, at {untagged} untagged: {heard:?}");
    assert_eq!(address_of(&bed, &management).await, untagged, "asked again, the same one");
    // It stays a while as it is, so the box's entry for it on the bridge settles: dnsmasq's ack, unicast
    // right after it put the switch in the ARP cache, had the kernel confirm it (`DELAY`, `PROBE`,
    // `REACHABLE`), and it is idle by the time the switch no longer answers there, as on a real box.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;

    let since = core.heard_so_far();
    bed.move_to_vlan(&switch, &management, INFRASTRUCTURE_VLAN).await;
    let tagged = address_of(&bed, &management).await;
    assert_eq!(tagged, untagged, "the same address, on the VLAN");
    let answered = bed.answered(&[(&management, Probe::Dns(INFRASTRUCTURE.into()))]).await;
    assert_eq!(answered, [true], "reached on the VLAN");

    // Once the bridge's entry, probed again, fails.
    let on_99 = core
        .heard(since, std::time::Duration::from_secs(25), |o| online_on(o, SWITCH, &tagged, Some(INFRASTRUCTURE_VLAN)))
        .await;
    assert!(on_99.is_ok(), "the switch, at {tagged} on VLAN {INFRASTRUCTURE_VLAN} alone: {on_99:?}");
}

/// The box with short presence timings and the appliance's 15 s grace, serving the access point
/// (with the switch's hardware address) from Visitors' subnet, as any device it doesn't know yet.
async fn the_box_for_an_access_point() -> (Testbed, Core, Dhcp) {
    let (bed, core) = the_box_with_presence(true, Some((2_000, 15))).await;
    let served = dhcp(&[TABLET], &[PHONE, SWITCH]);
    core.apply_dhcp(served.clone()).await.unwrap();
    (bed, core, served)
}

/// `access_point`, fresh from the factory, as the box first serves it (#284): from Visitors'
/// subnet, untagged, and online there; then the core has it served from the Infrastructure
/// network, as once it is found. What the core heard so far, then.
async fn found(bed: &Testbed, core: &Core, mut served: Dhcp, access_point: &Client) -> usize {
    let untagged = address_of(bed, access_point).await;
    assert!(in_subnet_of(&untagged, VISITORS), "{untagged}: served from Visitors' subnet untagged");
    assert_eq!(bed.answered(&[(access_point, Probe::Dns(VISITORS.into()))]).await, [true]);
    let heard = core.heard(0, std::time::Duration::from_secs(15), |o| online_on(o, SWITCH, &untagged, None)).await;
    assert!(heard.is_ok(), "the access point, at {untagged} untagged: {heard:?}");
    // Settled there, as in the move above.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    served.groups[1].devices.retain(|d| d != SWITCH);
    served.groups.push(DhcpGroup { id: "infrastructure".into(), devices: vec![SWITCH.into()] });
    core.apply_dhcp(served).await.unwrap();
    core.heard_so_far()
}

/// The core hears the access point online at `tagged` on the Infrastructure VLAN, after `since`,
/// once it talks to the box there.
async fn online_on_the_vlan(bed: &Testbed, core: &Core, access_point: &Client, tagged: &str, since: usize) {
    assert!(in_subnet_of(tagged, INFRASTRUCTURE), "{tagged}: served from the Infrastructure subnet on its VLAN");
    assert_eq!(bed.answered(&[(access_point, Probe::Dns(INFRASTRUCTURE.into()))]).await, [true]);
    let on_99 = core
        .heard(since, std::time::Duration::from_secs(25), |o| online_on(o, SWITCH, tagged, Some(INFRASTRUCTURE_VLAN)))
        .await;
    assert!(on_99.is_ok(), "the access point, at {tagged} on VLAN {INFRASTRUCTURE_VLAN}: {on_99:?}");
}

/// The core hears the access point is offline after `since`, within the probes and the grace period.
async fn heard_offline(core: &Core, since: usize) {
    let offline =
        core.heard(since, std::time::Duration::from_secs(45), |o| o.presence == Some(Presence::offline(SWITCH))).await;
    assert!(offline.is_ok(), "the access point left, and the core never heard it is offline: {offline:?}");
}

/// Behind a VLAN-aware switch (#284), the access point moves its management onto the
/// Infrastructure VLAN and asks again there; then it leaves. It is offline, like any device.
#[tokio::test]
async fn an_access_point_behind_a_switch_that_moved_onto_the_infrastructure_vlan_and_left_is_offline() {
    let (bed, core, served) = the_box_for_an_access_point().await;
    let switch = bed.plug_vlan_switch(2, &[INFRASTRUCTURE_VLAN]).await;
    let access_point = bed.plug_dhcp_client_into(&switch, "management", SWITCH).await;
    let since = found(&bed, &core, served, &access_point).await;
    bed.move_to_vlan(&switch, &access_point, INFRASTRUCTURE_VLAN).await;
    let tagged = address_of(&bed, &access_point).await;
    online_on_the_vlan(&bed, &core, &access_point, &tagged, since).await;

    let left = core.heard_so_far();
    bed.leave(&access_point).await;
    heard_offline(&core, left).await;
}

/// Plugged straight into a box port that is a trunk (#284), the access point moves its management
/// onto the Infrastructure VLAN, tagged, and asks again there; then its cable is pulled out. It is
/// offline, like any device.
#[tokio::test]
async fn an_access_point_on_a_box_port_whose_management_moved_onto_the_infrastructure_vlan_is_offline_once_unplugged() {
    let (bed, core, served) = the_box_for_an_access_point().await;
    let access_point = bed.plug_dhcp_client(2, "management", SWITCH).await;
    let since = found(&bed, &core, served, &access_point).await;
    let tagged = bed.tag_management(&access_point, INFRASTRUCTURE_VLAN).await.expect("an address on the VLAN");
    online_on_the_vlan(&bed, &core, &access_point, &tagged, since).await;

    let left = core.heard_so_far();
    bed.unplug(&access_point).await;
    heard_offline(&core, left).await;
}
