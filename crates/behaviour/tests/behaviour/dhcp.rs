//! DHCP: a device on a served port gets an address in the LAN subnet and the core hears its lease;
//! nothing is served on the WAN or on a port outside the bridge; neither a crash of the DHCP server
//! nor a restart of the HAL loses a lease; and a device renewing a lease from another network with a
//! server the box isn't is refused, and gets one from the box (#188); and a lease carries what the
//! device's DHCP client sent, its vendor class and the options it asked for (#224); and once the DHCP
//! area blocks other DHCP servers, as from Activate on, another one's offers and router
//! advertisements cross the box neither untagged nor on a group VLAN (#312).

use std::{
    collections::BTreeSet,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Client, Core, FOREIGN_ROUTER, FOREIGN_ROUTER_HARDWARE, Refusal, Testbed};
use wrenway_hal::{Dhcp, DhcpClient, Hal, Lease, Networks};

use crate::group_subnets;

/// The LAN the core picked: the appliance's own address on it.
const LAN: &str = "192.168.37.1";

fn networks(lan_address: &str) -> Networks {
    Networks {
        wan: Some(1),
        lan_address: lan_address.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    }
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
    assert!(lease.granted.is_some(), "granted just now, not a lease held already: {lease:?}");
    assert_eq!(
        Lease { granted: None, asked_again: false, client: None, ..lease },
        Lease {
            hardware_address: "02:00:00:00:00:01".into(),
            ip_address: address,
            hostname: Some("tablet".into()),
            granted: None,
            asked_again: false,
            client: None
        }
    );
}

/// What each device's DHCP client sent goes with its lease (#224), as the HAL heard it ask: busybox's
/// udhcpc names itself and asks for its options in its own order; a client that sends Windows' vendor
/// class has that one; systemd-networkd's, as a Linux computer has, sends none and asks in ascending
/// order, from the subnet mask, the router, DNS, the hostname and the domain.
#[tokio::test]
async fn a_lease_carries_the_vendor_class_and_the_options_the_devices_dhcp_client_asked_for() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", "02:00:00:00:00:02").await;
    let desktop = bed.plug_dhcp_client_into(&switch, "desktop", "02:00:00:00:00:03").await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();

    bed.ask_for_address(&tablet).await.expect("the tablet gets an address");
    bed.ask_for_address_as(&laptop, "MSFT 5.0").await.expect("the laptop gets an address");
    bed.keep_lease_with_networkd(&desktop).await;
    let tablets = lease_of(&core, "02:00:00:00:00:01", 0).await.client.expect("what the tablet sent");
    let laptops = lease_of(&core, "02:00:00:00:00:02", 0).await.client.expect("what the laptop sent");
    let desktops = core
        .heard(0, Duration::from_secs(30), |o| {
            o.lease.as_ref().is_some_and(|l| l.hardware_address == "02:00:00:00:00:03" && l.client.is_some())
        })
        .await
        .expect("what the desktop sent")
        .lease
        .unwrap()
        .client
        .unwrap();

    assert!(tablets.vendor_class.as_deref().is_some_and(|c| c.starts_with("udhcp ")), "{tablets:?}");
    assert_eq!(tablets.parameter_request_list, [1, 3, 6, 12, 15, 28, 42], "busybox's own order");
    assert_eq!(laptops.vendor_class.as_deref(), Some("MSFT 5.0"));
    assert_eq!(desktops.vendor_class, None, "networkd sends none: {desktops:?}");
    let asked = &desktops.parameter_request_list;
    assert!(asked.starts_with(&[1, 3, 6, 12, 15]) && asked.is_sorted(), "networkd's order: {asked:?}");
}

/// A lease the DHCP server held before the HAL started, read from its lease file, says nothing of the
/// client until the device next asks: then the HAL tells the lease again, with what the client sent
/// (#224).
#[tokio::test]
async fn a_lease_held_before_the_hal_started_is_told_again_with_what_the_client_sent_when_it_renews() {
    const TABLET: &str = "02:00:00:00:00:01";
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    bed.keep_lease(&tablet).await;
    lease_of(&core, TABLET, 0).await;

    let restarted = core.heard_so_far();
    bed.restart_hal().await;
    core.connect().await.unwrap();
    let from_the_file = lease_of(&core, TABLET, restarted).await;
    let renewing = core.heard_so_far();
    bed.renew(&tablet).await;
    let with_it = core
        .heard(renewing, Duration::from_secs(10), |o| {
            o.lease.as_ref().is_some_and(|l| l.hardware_address == TABLET && l.client.is_some())
        })
        .await;

    assert_eq!(from_the_file.client, None, "the lease file doesn't say: {from_the_file:?}");
    let sent: Option<DhcpClient> = with_it.ok().and_then(|o| o.lease?.client);
    assert!(
        sent.as_ref().is_some_and(|s| s.vendor_class.as_deref().is_some_and(|c| c.starts_with("udhcp "))),
        "told again with what it sent: {:?}",
        core.heard_after(renewing)
    );
}

/// A device that asks again for an address, as once its link comes back up (at another port of a
/// switch, maybe), gets the one it had, which dnsmasq signals as it signals a renewal: the HAL hears
/// the request and tells the core the device asked again, so the core reads the switch it is behind;
/// a renewal, unicast every minute or two, it tells as one (#182).
#[tokio::test]
async fn a_device_asking_again_for_the_address_it_had_is_told_as_asked_again_and_a_renewal_is_not() {
    const TABLET: &str = "02:00:00:00:00:01";
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    let address = bed.ask_for_address(&tablet).await.expect("the tablet gets an address");
    lease_of(&core, TABLET, 0).await;
    let asked_again = |o: &wrenway_hal::Observation| {
        o.lease.as_ref().is_some_and(|l| l.hardware_address == TABLET && l.granted.is_some() && l.asked_again)
    };
    let renewed = |o: &wrenway_hal::Observation| {
        o.lease.as_ref().is_some_and(|l| l.hardware_address == TABLET && l.granted.is_some() && !l.asked_again)
    };

    // A second on, so that its lease ends later, it asks again from scratch and keeps it: udhcpc
    // asks from scratch as it starts.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let asking = core.heard_so_far();
    bed.keep_lease(&tablet).await;
    let kept = lease_where(&bed, &tablet, Duration::from_secs(15), |a| a == address).await;
    let heard_asking = core.heard(asking, Duration::from_secs(10), asked_again).await;
    // Then it renews, by unicast to the box.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let renewing = core.heard_so_far();
    bed.renew(&tablet).await;
    let heard_renewing = core.heard(renewing, Duration::from_secs(10), renewed).await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    assert_eq!(kept, Some(address), "the tablet keeps its address");
    assert!(heard_asking.is_ok(), "no lease told as asked again: {:?}", core.heard_after(asking));
    assert!(heard_renewing.is_ok(), "no renewal: {:?}", core.heard_after(renewing));
    assert!(!core.heard_after(renewing).iter().any(asked_again), "the renewal told as asking again");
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

/// Until `client` keeps a lease that `holds` its address, waiting up to `within`: that lease.
async fn lease_where(bed: &Testbed, client: &Client, within: Duration, holds: impl Fn(&str) -> bool) -> Option<String> {
    let deadline = Instant::now() + within;
    loop {
        if let Some((address, _)) = bed.lease(client).await.filter(|(address, _)| holds(address)) {
            return Some(address);
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Until `client`, keeping its lease with systemd-networkd, holds an address that `holds` says, waiting
/// up to `within`: that address.
async fn address_where(
    bed: &Testbed,
    client: &Client,
    within: Duration,
    holds: impl Fn(&str) -> bool,
) -> Option<String> {
    let deadline = Instant::now() + within;
    loop {
        if let Some(address) = bed.address(client).await.filter(|address| holds(address)) {
            return Some(address);
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn from_the_old_router(address: &str) -> bool {
    address.starts_with("192.0.2.")
}

/// A device behind a plain switch kept the lease the household's old router gave it, and the old
/// router is gone: the switch is cabled to the box with its link up all along, so the device renews
/// with the old router, by unicast to its hardware address, which nobody has now (#188). The box
/// refuses it in the old router's name, and the device asks again and gets the box's.
#[tokio::test]
async fn a_device_renewing_a_lease_from_another_network_with_its_server_is_refused_and_gets_one_from_the_box() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(2).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", "02:00:00:00:00:21").await;
    bed.plug_foreign_router_into(&switch, 600).await;
    bed.keep_lease(&laptop).await;
    let old = lease_where(&bed, &laptop, Duration::from_secs(20), from_the_old_router)
        .await
        .expect("a lease from the old router");
    bed.unplug_foreign_router().await;
    // Its neighbour entry for the old router outlives it: it keeps sending to it.
    bed.pin_neighbour(&laptop, FOREIGN_ROUTER, FOREIGN_ROUTER_HARDWARE).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    // The probe looks at which ports are served once a second.
    tokio::time::sleep(Duration::from_secs(2)).await;
    bed.record_dhcp_answers_from(2).await;

    bed.renew(&laptop).await;
    let new = lease_where(&bed, &laptop, Duration::from_secs(30), |a| in_the_lan(a, LAN)).await;
    let refusals = bed.dhcp_refusals_from(2).await;

    let new = new.unwrap_or_else(|| panic!("the laptop kept {old}, its renewal with the old router unanswered"));
    assert!(in_the_lan(&new, LAN), "{new}");
    assert!(
        refusals.contains(&Refusal { source: FOREIGN_ROUTER.into(), server: Some(FOREIGN_ROUTER.into()) }),
        "the box refused it in the old router's name: {refusals:?}"
    );
}

/// The same with systemd-networkd's client, as a Linux computer has, whose lease came from the box's
/// own former LAN address, so it renews with the box's own hardware address (#188): a live box picks
/// another LAN subnet at each boot. It renews at half its lease on a socket bound to its own address,
/// which no broadcast reaches, and heeds a refusal only from its lease's server, so it follows at its
/// renewal, well before it would rebind (seven eighths) or its lease would end.
#[tokio::test]
async fn a_computer_renewing_with_the_boxs_former_address_is_refused_at_its_renewal_and_gets_a_lease_from_the_box() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(2).await;
    let desktop = bed.plug_dhcp_client_into(&switch, "desktop", "02:00:00:00:00:22").await;
    // Shorten T1 (renewal) to 15 s, by when the box serves even in a full run, while keeping T2
    // (rebinding) at 60 s and the 2-minute lease, so networkd renews unicast soon and we still prove
    // it followed at renewal, well before T2.
    const RENEW_T1: u32 = 15;
    const REBIND_T2: u32 = 60;
    bed.plug_foreign_router_into_with_t1_t2(&switch, LEASE.as_secs() as u32, Some((RENEW_T1, REBIND_T2))).await;
    bed.keep_lease_with_networkd(&desktop).await;
    let old = address_where(&bed, &desktop, Duration::from_secs(20), from_the_old_router)
        .await
        .expect("a lease from the former LAN");
    let leased = Instant::now();
    bed.unplug_foreign_router().await;
    // The box's answers are recorded before the core applies anything: the desktop renews 15 s into
    // its lease, which the core's setup may outlast in a full run (#285).
    bed.record_dhcp_answers_from(2).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    // The former LAN address was the box's: the desktop reaches it at the box's hardware address.
    bed.pin_neighbour(&desktop, FOREIGN_ROUTER, &bed.lan_hardware_address().await).await;

    let rebinds = Duration::from_secs(u64::from(REBIND_T2));
    let new = address_where(&bed, &desktop, rebinds.saturating_sub(leased.elapsed()), |a| in_the_lan(a, LAN)).await;
    let held = leased.elapsed();
    let refusals = bed.dhcp_refusals_from(2).await;

    let new = new.unwrap_or_else(|| panic!("the desktop kept {old} for {held:?}, past its renewal"));
    assert!(in_the_lan(&new, LAN), "{new}");
    assert!(held < rebinds, "it followed at its renewal, {held:?} into its lease");
    assert!(
        refusals.contains(&Refusal { source: FOREIGN_ROUTER.into(), server: Some(FOREIGN_ROUTER.into()) }),
        "the box refused it in its former address's name: {refusals:?}"
    );
}

/// How long the former LAN's leases last in the test of systemd-networkd's client: two minutes, the
/// shortest dnsmasq hands out, so it renews after one.
const LEASE: Duration = Duration::from_secs(120);

#[tokio::test]
async fn gs1900_profile_renews_with_a_dead_server_then_answers_snmp_at_its_new_lease() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(LAN)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    bed.plug_profile_switch(2, env!("CARGO_BIN_EXE_profile-switch")).await;
    let lease = lease_of(&core, "02:00:00:00:00:21", 0).await;
    assert!(in_the_lan(&lease.ip_address, LAN));
    core.heard(0, Duration::from_secs(10), |o| {
        o.lldp.as_ref().is_some_and(|l| {
            l.neighbours.iter().any(|n| {
                n.port == 2 && n.chassis_id == lease.hardware_address && n.hardware_address == "02:00:00:00:00:2b"
            })
        })
    })
    .await
    .unwrap();
    bed.walk_profile_switch(lease.ip_address.parse().unwrap()).await;
    let refusals = bed.dhcp_refusals_from(2).await;
    assert!(
        refusals.contains(&Refusal { source: FOREIGN_ROUTER.into(), server: Some(FOREIGN_ROUTER.into()) }),
        "{refusals:?}"
    );
}

/// The tablet that asks for an address while another DHCP server is on the LAN.
const TABLET: &str = "02:00:00:00:00:01";

/// The old router's link-local address, from its hardware address: where its router
/// advertisements come from.
const FOREIGN_ROUTER_LINK_LOCAL: &str = "fe80::ff:fe00:101";

/// The DHCP answers and router advertisements that reached `client` while it asked for an address,
/// the old router saying it is an IPv6 router every second meanwhile; and the address it took.
pub(crate) async fn what_reaches_asking(bed: &Testbed, client: &Client) -> (String, Option<String>) {
    bed.record_what_reaches(client).await;
    let address = bed.ask_for_address(client).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    (bed.what_reached(client).await, address)
}

/// The old router's offers and router advertisements among what reached a device
/// ([`Testbed::what_reached`]), each as a kind.
pub(crate) fn the_old_routers(reached: &str) -> BTreeSet<&'static str> {
    let offer = format!("{FOREIGN_ROUTER}.67 >");
    let advertisement = format!("{FOREIGN_ROUTER_LINK_LOCAL} > ff02::1: ICMP6, router advertisement");
    let mut kinds = BTreeSet::new();
    for line in reached.lines() {
        if line.contains(&offer) {
            kinds.insert("offer");
        }
        if line.contains(&advertisement) {
            kinds.insert("router advertisement");
        }
    }
    kinds
}

/// An activated box blocks every other DHCP server on its LAN (#312), as an access point at its
/// factory settings is one, which `old_router` plays, saying it is an IPv6 router too. With the DHCP
/// area not blocking them, as before Activate, its offers reach `tablet` through the box; once it
/// does (`block_other_servers`), they don't, nor do its router advertisements, and the tablet gets
/// its address from the box, in Home's subnet. The ports stay served all along: that is the core's.
///
/// A router advertisement doesn't cross the box's bridge before either: IPv6 neighbour discovery is
/// none of connection tracking's, so it carries no group's mark, and the bridge's rules let only
/// what a group that reaches itself sends to everyone through. So the test shows only that it still
/// doesn't; the unit tests of `render::other_servers` show the rule that drops it where it comes in.
async fn another_dhcp_server_is_blocked(bed: &Testbed, core: &Core, old_router: &Client, tablet: &Client) {
    let home = [FOREIGN_ROUTER_HARDWARE, TABLET];
    bed.advertise_ipv6_router(old_router, FOREIGN_ROUTER_HARDWARE).await;

    let (before, _) = what_reaches_asking(bed, tablet).await;
    let blocking = Dhcp { block_other_servers: true, ..group_subnets::dhcp(&home, &[]) };
    core.apply_dhcp(blocking).await.expect("the DHCP area converges, blocking");
    let (after, address) = what_reaches_asking(bed, tablet).await;

    assert!(the_old_routers(&before).contains("offer"), "not blocked yet, its offer crosses the box:\n{before}");
    assert_eq!(the_old_routers(&after), BTreeSet::new(), "blocked, nothing of it crosses the box:\n{after}");
    let address = address.expect("the tablet gets an address");
    assert!(group_subnets::in_subnet_of(&address, group_subnets::HOME), "{address}: the box's, in Home's subnet");
}

/// The box with the WAN on port 1, Home's and Visitors' subnets and VLANs (`trunks` carrying them),
/// and ports 2 and 3 served, nothing blocked yet. The old router and the tablet are in Home, which
/// reaches itself, so the box's own rules let whatever one sends the other through.
async fn a_box_with_the_old_router_in_home(trunks: &[u32]) -> (Testbed, Core) {
    let bed = Testbed::start().await;
    let core = bed.core();
    let home = [FOREIGN_ROUTER_HARDWARE, TABLET];
    core.connect().await.unwrap();
    core.apply_networks(Networks { trunks: trunks.to_vec(), ..group_subnets::networks() }).await.unwrap();
    core.apply_reachability(group_subnets::reachability(&home, &[])).await.unwrap();
    core.apply_dhcp(group_subnets::dhcp(&home, &[])).await.unwrap();
    (bed, core)
}

#[tokio::test]
async fn from_activate_on_another_dhcp_servers_offers_and_router_advertisements_never_cross_the_box() {
    // The access point behind a switch on port 2, the tablet behind one on port 3, untagged.
    let (bed, core) = a_box_with_the_old_router_in_home(&[]).await;
    let (two, three) = (bed.plug_switch(2).await, bed.plug_switch(3).await);
    let old_router = bed.plug_foreign_router_into(&two, 600).await;
    let tablet = bed.plug_dhcp_client_into(&three, "tablet", TABLET).await;

    another_dhcp_server_is_blocked(&bed, &core, &old_router, &tablet).await;
}

#[tokio::test]
async fn from_activate_on_another_dhcp_servers_offers_and_router_advertisements_never_cross_the_box_on_a_group_vlan() {
    // The same on Home's VLAN: the access point and the tablet each on an access port of it, behind
    // a VLAN-aware switch on port 2 and on port 3, both trunks, so their frames reach the box tagged.
    let (bed, core) = a_box_with_the_old_router_in_home(&[2, 3]).await;
    let (two, three) = (bed.plug_vlan_switch(2, &[10]).await, bed.plug_vlan_switch(3, &[10]).await);
    let old_router = bed.plug_foreign_router_into(&two, 600).await;
    bed.move_to_vlan(&two, &old_router, 10).await;
    let tablet = bed.plug_dhcp_client_on_vlan(&three, "tablet", TABLET, 10).await;

    another_dhcp_server_is_blocked(&bed, &core, &old_router, &tablet).await;
}
