//! Moves: a device moved to another access group gets an address in its new group's subnet by
//! itself. Behind a switch, the DHCP server refuses to renew its old group's address, naming the
//! server the lease came from, so it asks again when it renews or rebinds and its link never goes
//! down: within 5 minutes with systemd-networkd's client too, which hears a refusal only when it
//! rebinds. Alone on a port, the core has the HAL drop that port's link for a moment, and it asks
//! again at once, while a port with others behind it stays up. A device takes an address reserved for
//! it (#496) the same way, at its next renewal, and whoever held it another. Whatever the address, the new
//! group's rules apply at once, by the device's hardware address. The leases last as long as the
//! DHCP area says.

use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Client, Core, Probe, Testbed};
use wrenway_hal::{AccessGroup, Dhcp, DhcpGroup, DhcpReservation, Hal, Networks, Reachability};

use crate::networks::LAN;

/// The box's address in Home's subnet, `192.168.42.0/24`.
const HOME: &str = "192.168.42.1";

/// The box's address in Visitors' subnet, `192.168.43.0/24`.
const VISITORS: &str = "192.168.43.1";

const TABLET: &str = "02:00:00:00:00:01";
const LAPTOP: &str = "02:00:00:00:00:02";
const PRINTER: &str = "02:00:00:00:00:03";
const PHONE: &str = "02:00:00:00:00:04";

/// How long a lease lasts on a group subnet, and on the LAN subnet, as the core hands them.
const GROUP_LEASE: u32 = 240;
const LAN_LEASE: u32 = 120;

/// How soon a device behind a switch has its new group's address after a move, at the latest.
const FOLLOWS_WITHIN: Duration = Duration::from_secs(5 * 60);

/// The LAN subnet, and Home's and Visitors' subnets with their VLANs, with the WAN on port 1 and no
/// trunk.
fn networks() -> Networks {
    crate::group_subnets::networks()
}

/// Ports 2 and 3 served, with these devices served from Home's and Visitors' subnets, and the
/// leases the core hands.
fn dhcp(home: &[&str], visitors: &[&str]) -> Dhcp {
    let group = |id: &str, devices: &[&str]| DhcpGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
    };
    Dhcp {
        ports: vec![2, 3],
        groups: vec![group("home", home), group("visitors", visitors)],
        lan_lease_seconds: Some(LAN_LEASE),
        group_lease_seconds: Some(GROUP_LEASE),
        newcomers: None,
        block_other_servers: false,
        hold_addresses: vec![],
        quiet_untagged: false,
        listen_vlans: vec![],
        quiet_everywhere: false,
        reserved: vec![],
    }
}

/// Home reaches itself and Visitors; Visitors reach nobody, and are the default group. The devices
/// in `paused` are paused.
fn reachability(home: &[&str], visitors: &[&str], paused: &[&str]) -> Reachability {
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
        paused: paused.iter().map(|p| p.to_string()).collect(),
        ..Reachability::default()
    }
}

/// Whether `address` is in the /24 the box's `appliance` address is in, and isn't the box's own.
fn in_subnet_of(address: &str, appliance: &str) -> bool {
    let (address, appliance): (Ipv4Addr, Ipv4Addr) = (address.parse().unwrap(), appliance.parse().unwrap());
    address.octets()[..3] == appliance.octets()[..3] && address != appliance
}

/// The core's end, with the group subnets, `home` in Home and nobody in Visitors, and every area
/// handed.
async fn the_box(bed: &Testbed, home: &[&str]) -> Core {
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks()).await.expect("the networks area converges with the group subnets");
    core.apply_reachability(reachability(home, &[], &[])).await.unwrap();
    core.apply_dhcp(dhcp(home, &[])).await.expect("the DHCP area converges with its lease times");
    core
}

/// Moves `device` from Home to Visitors, as the core hands it: its rules first, then the DHCP area.
async fn move_to_visitors(core: &Core, home: &[&str], device: &str, paused: &[&str]) {
    core.apply_reachability(reachability(home, &[device], paused)).await.unwrap();
    core.apply_dhcp(dhcp(home, &[device])).await.unwrap();
}

/// The lease `client` keeps once it is in the subnet the box's `appliance` address is in, waiting
/// up to `within`.
async fn lease_in(bed: &Testbed, client: &Client, appliance: &str, within: Duration) -> Option<(String, u32)> {
    let deadline = Instant::now() + within;
    loop {
        let lease = bed.lease(client).await;
        if lease.as_ref().is_some_and(|(address, _)| in_subnet_of(address, appliance)) {
            return lease;
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The address `client`, which follows its link, holds once it is in the subnet the box's
/// `appliance` address is in, waiting up to `within`.
async fn address_in(bed: &Testbed, client: &Client, appliance: &str, within: Duration) -> Option<String> {
    let deadline = Instant::now() + within;
    loop {
        let address = bed.address(client).await;
        if address.as_deref().is_some_and(|address| in_subnet_of(address, appliance)) {
            return address;
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn a_laptop_moved_behind_a_plain_switch_gets_its_new_groups_address_at_its_next_renewal_with_its_link_up() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let core = the_box(&bed, &[LAPTOP]).await;
    bed.keep_lease(&laptop).await;
    let (before, lasts) =
        lease_in(&bed, &laptop, HOME, Duration::from_secs(15)).await.expect("a lease in Home's subnet");
    bed.record_dhcp_answers_from(3).await;

    move_to_visitors(&core, &[], LAPTOP, &[]).await;
    bed.renew(&laptop).await;
    // busybox heeds only a refusal that names the server its lease came from. (One it ignored would
    // still see it follow here, once its rebinding ran out: `renew` leaves its lease 30 s.)
    let after = lease_in(&bed, &laptop, VISITORS, Duration::from_secs(20)).await;
    let refusals = bed.dhcp_refusals_from(3).await;

    assert_eq!(lasts, GROUP_LEASE, "a lease on a group subnet lasts as long as the DHCP area says");
    let (after, _) = after.unwrap_or_else(|| panic!("the laptop never left {before} for Visitors' subnet"));
    assert!(in_subnet_of(&after, VISITORS), "{after}");
    assert_eq!(bed.link_drops(&laptop).await, 0, "its link never went down");
    assert!(!refusals.is_empty(), "its renewal was refused");
    assert!(
        refusals.iter().all(|r| r.server.as_deref() == Some(HOME)),
        "each refusal names Home's server: {refusals:?}"
    );
}

#[tokio::test]
async fn a_device_with_networkds_client_moved_behind_a_plain_switch_heeds_the_refusal_and_follows_within_5_minutes() {
    let bed = Testbed::start().await;
    // Shorten T1 (renewal) and T2 (rebinding) while keeping the real 4-minute lease so networkd
    // goes through unicast renewal (misses broadcast NAK) then broadcast rebinding (heeds NAK)
    // in seconds instead of waiting 210 s.
    bed.dhcp_t1_t2(6, 12).await;
    let switch = bed.plug_switch(3).await;
    let phone = bed.plug_dhcp_client_into(&switch, "phone", PHONE).await;
    let core = the_box(&bed, &[PHONE]).await;
    bed.keep_lease_with_networkd(&phone).await;
    let before = address_in(&bed, &phone, HOME, Duration::from_secs(15)).await.expect("an address in Home's subnet");
    // Moved as its lease begins, so it waits the longest for its next renewal: the honest worst case.
    let leased = Instant::now();
    bed.record_dhcp_answers_from(3).await;

    move_to_visitors(&core, &[], PHONE, &[]).await;
    let moved = Instant::now();
    let after = address_in(&bed, &phone, VISITORS, FOLLOWS_WITHIN).await;
    let (took, held) = (moved.elapsed(), leased.elapsed());
    let refusals = bed.dhcp_refusals_from(3).await;

    let after = after.unwrap_or_else(|| panic!("the phone kept {before} for {took:?} after it moved to Visitors"));
    assert!(in_subnet_of(&after, VISITORS), "{after}");
    assert!(took <= FOLLOWS_WITHIN, "{took:?}");
    // It renews at half the lease, where no broadcast reaches it, and rebinds at seven eighths,
    // where it hears the refusal; at the lease's end it would have asked again by itself.
    let lease_ends = Duration::from_secs(GROUP_LEASE.into());
    assert!(held < lease_ends - Duration::from_secs(15), "it heeded a refusal, {held:?} into its lease");
    assert!(!refusals.is_empty(), "its old address was refused");
    assert!(
        refusals.iter().all(|r| r.server.as_deref() == Some(HOME)),
        "each refusal names Home's server: {refusals:?}"
    );
}

#[tokio::test]
async fn a_device_holding_a_lan_address_once_served_from_its_groups_subnet_is_refused_it_at_renewal() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    // Before Activate the core serves nobody from a group subnet.
    let core = the_box(&bed, &[]).await;
    bed.keep_lease(&laptop).await;
    let (_, lasts) = lease_in(&bed, &laptop, LAN, Duration::from_secs(15)).await.expect("a lease in the LAN subnet");

    core.apply_dhcp(dhcp(&[LAPTOP], &[])).await.unwrap();
    bed.renew(&laptop).await;

    assert_eq!(lasts, LAN_LEASE);
    assert!(lease_in(&bed, &laptop, HOME, Duration::from_secs(20)).await.is_some(), "it moved into Home's subnet");
}

#[tokio::test]
async fn a_tablet_alone_on_a_port_gets_its_new_address_within_seconds_and_a_port_with_two_devices_stays_up() {
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client_that_follows_its_link(2, "tablet", TABLET).await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let printer = bed.plug_dhcp_client_into(&switch, "printer", PRINTER).await;
    let everyone = [TABLET, LAPTOP, PRINTER];
    let core = the_box(&bed, &everyone).await;
    bed.keep_lease(&laptop).await;
    bed.keep_lease(&printer).await;
    bed.watch_uplink(&switch).await;
    let (tablet_addr, laptops, printer_lease) = tokio::join!(
        address_in(&bed, &tablet, HOME, Duration::from_secs(15)),
        lease_in(&bed, &laptop, HOME, Duration::from_secs(15)),
        lease_in(&bed, &printer, HOME, Duration::from_secs(15)),
    );
    assert!(tablet_addr.is_some(), "the tablet is in Home");
    let laptops = laptops.expect("the laptop is in Home");
    printer_lease.expect("the printer is in Home");

    // The tablet moves to Visitors: the core bounces its port, never the switch's.
    move_to_visitors(&core, &[LAPTOP, PRINTER], TABLET, &[]).await;
    let moved = Instant::now();
    core.bounce_port(2).await.expect("the tablet's port drops");
    let tablets = address_in(&bed, &tablet, VISITORS, Duration::from_secs(15)).await;
    let took = moved.elapsed();

    let tablets = tablets.expect("the tablet got an address in Visitors' subnet");
    assert!(in_subnet_of(&tablets, VISITORS), "{tablets} after {took:?}");
    assert_eq!(bed.link_drops(&tablet).await, 1, "its link went down once");
    assert_eq!(bed.uplink_drops(&switch).await, 0, "the switch's cable stayed up");
    assert_eq!(bed.lease(&laptop).await, Some(laptops), "the laptop kept its lease");
    assert_eq!(bed.broadcast_arrives(&laptop, &[&tablet]).await, [false], "its port is no longer Home's");
    assert!(core.bounce_port(1).await.is_err(), "the WAN's port is never dropped");
}

#[tokio::test]
async fn a_pause_on_a_moved_device_takes_effect_at_once_while_it_still_holds_its_old_groups_address() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let core = the_box(&bed, &[LAPTOP]).await;
    bed.keep_lease(&laptop).await;
    let (laptops, _) = lease_in(&bed, &laptop, HOME, Duration::from_secs(15)).await.expect("the laptop is in Home");
    // The box's DNS and its management (nobody serves it here: a refusal is an answer).
    let probes = [(&laptop, Probe::Dns(HOME.into())), (&laptop, Probe::Tcp(format!("{HOME}:443")))];
    let before = bed.answered(&probes).await;

    // Moved to Visitors and paused there: it hasn't renewed, so it keeps Home's address.
    move_to_visitors(&core, &[], LAPTOP, &[LAPTOP]).await;
    let after = bed.answered(&probes).await;
    let still = bed.lease(&laptop).await.map(|(address, _)| address);

    assert_eq!(before, [true, true], "in Home it reached the box's DNS and management");
    assert_eq!(still, Some(laptops), "it still holds Home's address");
    assert_eq!(after, [false, false], "paused, it reaches nothing at once, whatever its address");
}

/// The box's address in Home's new subnet, `192.168.50.0/24`, once the owner changed it.
const HOME_MOVED: &str = "192.168.50.1";

#[tokio::test]
async fn a_laptop_behind_a_plain_switch_whose_group_changed_subnet_gets_an_address_in_the_new_one_at_its_renewal() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let core = the_box(&bed, &[LAPTOP]).await;
    bed.keep_lease(&laptop).await;
    lease_in(&bed, &laptop, HOME, Duration::from_secs(15)).await.expect("a lease in Home's subnet");

    // The owner gives Home another subnet: the networks area changes, the DHCP area doesn't.
    let mut moved = networks();
    moved.groups[0].address = HOME_MOVED.into();
    core.apply_networks(moved).await.expect("the networks area converges with Home's new subnet");
    bed.renew(&laptop).await;
    let after = lease_in(&bed, &laptop, HOME_MOVED, Duration::from_secs(20)).await;

    let (after, lasts) = after.expect("the laptop got an address in Home's new subnet");
    assert!(in_subnet_of(&after, HOME_MOVED), "{after}");
    assert_eq!(lasts, GROUP_LEASE);
    // The box is its router and DNS server there, and serves its management there.
    let probes = [(&laptop, Probe::Dns(HOME_MOVED.into())), (&laptop, Probe::Tcp(format!("{HOME_MOVED}:443")))];
    assert_eq!(bed.answered(&probes).await, [true, true], "the box answers in Home's new subnet");
    assert_eq!(bed.link_drops(&laptop).await, 0, "its link never went down");
}

/// The DHCP area with everyone in Home, and `address` reserved for `device`.
fn reserving(home: &[&str], device: &str, address: &str) -> Dhcp {
    let reserved = vec![DhcpReservation { hardware_address: Some(device.into()), ip_address: address.into() }];
    Dhcp { reserved, ..dhcp(home, &[]) }
}

/// Whether `client` holds `address` once it renewed, waiting up to 20 seconds.
async fn takes_at_renewal(bed: &Testbed, client: &Client, address: &str) -> bool {
    bed.renew(client).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if bed.lease(client).await.is_some_and(|(held, _)| held == address) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    false
}

#[tokio::test]
async fn a_device_that_never_asked_before_gets_the_address_reserved_for_it_and_one_nobody_else_is_offered() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let printer = bed.plug_dhcp_client_into(&switch, "printer", PRINTER).await;
    let core = the_box(&bed, &[PRINTER]).await;
    // Where dnsmasq would put the printer by itself.
    let printers = bed.ask_for_address(&printer).await.expect("an address in Home");

    core.apply_dhcp(reserving(&[LAPTOP, PRINTER], LAPTOP, &printers)).await.unwrap();
    let after = bed.ask_for_address(&printer).await.expect("another address in Home");
    let laptops = bed.ask_for_address(&laptop).await;

    assert!(in_subnet_of(&after, HOME) && after != printers, "{after}, not the laptop's {printers}");
    assert_eq!(laptops, Some(printers));
}

#[tokio::test]
async fn a_device_takes_the_address_reserved_for_it_at_its_renewal_also_from_another_that_holds_it() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let printer = bed.plug_dhcp_client_into(&switch, "printer", PRINTER).await;
    let home = [LAPTOP, PRINTER];
    let core = the_box(&bed, &home).await;
    bed.keep_lease(&laptop).await;
    bed.keep_lease(&printer).await;
    lease_in(&bed, &laptop, HOME, Duration::from_secs(15)).await.expect("the laptop is in Home");
    let (printers, _) = lease_in(&bed, &printer, HOME, Duration::from_secs(15)).await.expect("the printer is in Home");

    // One nobody holds: the last address the subnet has.
    core.apply_dhcp(reserving(&home, LAPTOP, "192.168.42.254")).await.unwrap();
    assert!(takes_at_renewal(&bed, &laptop, "192.168.42.254").await, "{:?}", bed.lease(&laptop).await);

    // The one the printer holds: it gives it up as it renews, and the laptop has it from then on.
    core.apply_dhcp(reserving(&home, LAPTOP, &printers)).await.unwrap();
    bed.renew(&printer).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while bed.lease(&printer).await.is_some_and(|(held, _)| held == printers) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(takes_at_renewal(&bed, &laptop, &printers).await, "{:?}", bed.lease(&laptop).await);
    let (after, _) = bed.lease(&printer).await.unwrap();
    assert!(in_subnet_of(&after, HOME) && after != printers, "{after}");

    // Reserved no longer, the laptop keeps it for as long as it renews it.
    core.apply_dhcp(dhcp(&home, &[])).await.unwrap();
    bed.renew(&laptop).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(bed.lease(&laptop).await, Some((printers, GROUP_LEASE)));
    assert_eq!((bed.link_drops(&laptop).await, bed.link_drops(&printer).await), (0, 0));
}

#[tokio::test]
async fn an_address_held_for_a_device_that_is_elsewhere_goes_to_nobody_and_reserved_ones_follow_a_new_subnet() {
    let bed = Testbed::start().await;
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let printer = bed.plug_dhcp_client_into(&switch, "printer", PRINTER).await;
    let home = [LAPTOP, PRINTER];
    let core = the_box(&bed, &home).await;
    bed.keep_lease(&printer).await;
    let (printers, _) = lease_in(&bed, &printer, HOME, Duration::from_secs(15)).await.expect("the printer is in Home");

    // Held for the laptop, which is in Visitors: the printer, which has it, gives it up, and the
    // laptop gets one of Visitors'.
    let held = vec![DhcpReservation { hardware_address: None, ip_address: printers.clone() }];
    core.apply_reachability(reachability(&[PRINTER], &[LAPTOP], &[])).await.unwrap();
    core.apply_dhcp(Dhcp { reserved: held, ..dhcp(&[PRINTER], &[LAPTOP]) }).await.unwrap();
    bed.renew(&printer).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while bed.lease(&printer).await.is_some_and(|(it, _)| it == printers) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (after, _) = bed.lease(&printer).await.unwrap();
    assert!(in_subnet_of(&after, HOME) && after != printers, "{after}, not the held {printers}");
    let away = bed.ask_for_address(&laptop).await.expect("an address in Visitors");
    assert!(in_subnet_of(&away, VISITORS), "{away}");

    // Back in Home, it has the address at once: nobody took it.
    core.apply_reachability(reachability(&home, &[], &[])).await.unwrap();
    core.apply_dhcp(reserving(&home, LAPTOP, &printers)).await.unwrap();
    assert_eq!(bed.ask_for_address(&laptop).await.as_ref(), Some(&printers));

    // Home gets another subnet: the laptop's address there has the same last number.
    let moved = printers.replace("192.168.42.", "192.168.50.");
    let mut changed = networks();
    changed.groups[0].address = HOME_MOVED.into();
    core.apply_networks(changed).await.unwrap();
    core.apply_dhcp(reserving(&home, LAPTOP, &moved)).await.unwrap();
    assert_eq!(bed.ask_for_address(&laptop).await, Some(moved));
}
