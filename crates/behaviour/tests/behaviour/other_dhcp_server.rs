//! Another DHCP server on the LAN before Activate (#318): an access point at its factory settings,
//! behind a switch on a served port, hands out addresses there. While the DHCP area says so
//! (`quiet_untagged`), the box answers nobody on the LAN untagged, on any port, and still serves its
//! group VLANs; and on the port the area lists in `hold_addresses` it holds an address in that
//! server's range, where a device on that server's network reaches setup and the box's mDNS name.
//! Once that server is silenced and the area says so, the box serves the LAN untagged again, and
//! keeps the address until its lease ends.
//!
//! The suite plays the core: the core's own tests show when it quiets the box and which ports it
//! lists. The access point is the old router's namespace serving `192.168.1.0/24`, as OpenWrt does
//! at its factory settings.

use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Client, Core, FACTORY_ROUTER, Testbed};
use wrenway_hal::{AccessGroup, Dhcp, Hal, HeldAddress, Networks, Reachability};

use crate::{
    group_subnets,
    networks::LAN,
    reachability::{expect, tcp},
};

/// A device on the access point's network, behind the same switch.
const TABLET: &str = "02:00:00:00:00:01";
/// A device on Home's VLAN, behind a VLAN-aware switch on port 3.
const PHONE: &str = "02:00:00:00:00:02";
/// A device on the LAN untagged, behind that switch too.
const LAPTOP: &str = "02:00:00:00:00:03";

/// How long the access point's leases last: two minutes, the shortest dnsmasq hands out.
const LEASE_SECONDS: u32 = 120;

/// Before Activate: everyone in the setup group, captive, with management, the default group.
pub(crate) fn before_activate() -> Reachability {
    let setup = AccessGroup {
        id: "setup".into(),
        devices: vec![],
        reaches: vec![],
        internet: false,
        management: true,
        captive: true,
    };
    Reachability {
        groups: vec![setup],
        default_group: "setup".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
    }
}

/// Ports 2 and 3 served with Home's and Visitors' VLANs; with another DHCP server on port 2, quiet on
/// the LAN untagged, that server blocked, and holding an address in its range there.
fn quiet() -> Dhcp {
    Dhcp { quiet_untagged: true, block_other_servers: true, hold_addresses: vec![2], ..group_subnets::dhcp(&[], &[]) }
}

/// The address the box holds on port 2, once the core hears of it, within a minute.
async fn held_on_port_2(core: &Core) -> HeldAddress {
    let heard = core
        .heard(0, Duration::from_secs(60), |o| o.held.as_ref().is_some_and(|h| h.addresses.iter().any(|a| a.port == 2)))
        .await
        .expect("the core hears the address the box holds on port 2");
    heard.held.unwrap().addresses.into_iter().find(|a| a.port == 2).unwrap()
}

/// The box before Activate with the group subnets, port 3 a trunk for Home's VLAN, the core's
/// stand-in on 80 and 443; the access point and the tablet behind a switch on port 2, the phone on
/// Home's VLAN and the laptop untagged behind a switch on port 3; and the DHCP area quiet.
async fn a_box_with_a_factory_router_on_port_2() -> (Testbed, Core, Client, Client, Client) {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks { trunks: vec![3], ..group_subnets::networks() }).await.unwrap();
    core.apply_reachability(before_activate()).await.unwrap();
    bed.serve_as_core().await;
    let (two, three) = (bed.plug_switch(2).await, bed.plug_vlan_switch(3, &[10]).await);
    bed.plug_factory_router_into(&two, LEASE_SECONDS).await;
    let tablet = bed.plug_dhcp_client_into(&two, "tablet", TABLET).await;
    let phone = bed.plug_dhcp_client_on_vlan(&three, "phone", PHONE, 10).await;
    let laptop = bed.plug_dhcp_client_into(&three, "laptop", LAPTOP).await;
    core.apply_dhcp(quiet()).await.expect("the DHCP area converges, quiet on the LAN untagged");
    (bed, core, tablet, phone, laptop)
}

fn in_the_factory_range(address: &str) -> bool {
    group_subnets::in_subnet_of(address, FACTORY_ROUTER)
}

#[tokio::test]
async fn before_activate_with_another_dhcp_server_on_the_lan_the_box_serves_only_its_vlans_and_setup_is_reached_in_that_servers_range()
 {
    let (bed, core, tablet, phone, laptop) = a_box_with_a_factory_router_on_port_2().await;
    bed.record_what_reaches(&tablet).await;

    let tablets = bed.ask_for_address(&tablet).await.expect("the tablet gets an address from the access point");
    let phones = bed.ask_for_address(&phone).await;
    let laptops = bed.ask_for_address(&laptop).await;
    let held = held_on_port_2(&core).await;
    let reached = bed.what_reached(&tablet).await;

    assert!(in_the_factory_range(&tablets), "{tablets}: the access point's");
    assert!(!reached.contains(&format!("{LAN}.67 >")), "the box offered the tablet nothing:\n{reached}");
    let phones = phones.expect("the phone on Home's VLAN gets an address");
    assert!(group_subnets::in_subnet_of(&phones, group_subnets::HOME), "{phones}: the box's, in Home's subnet");
    assert_eq!(laptops, None, "nobody answers on the LAN untagged on another port");
    assert!(in_the_factory_range(&held.address), "{held:?}: in the access point's range");
    assert!(held.until.0 > jiff::Timestamp::now(), "{held:?}: until its lease ends");

    // Setup, and the box's mDNS name, at that address.
    let at = &held.address;
    expect(
        &bed,
        vec![
            (&tablet, "the tablet to setup over HTTPS at the held address", tcp(format!("{at}:443")), true),
            (&tablet, "the tablet to setup over HTTP at the held address", tcp(format!("{at}:80")), true),
        ],
    )
    .await;
    for name in ["router.local", "wrenway.local"] {
        let named = bed.look_up_mdns(&tablet, name).await;
        assert_eq!(named, Ok(vec![at.parse::<Ipv4Addr>().unwrap()]), "{name} is the held address there");
    }
}

#[tokio::test]
async fn once_the_other_dhcp_server_is_silenced_the_box_serves_the_lan_untagged_and_keeps_the_held_address_until_its_lease_ends()
 {
    let (bed, core, tablet, _phone, _laptop) = a_box_with_a_factory_router_on_port_2().await;
    let held = held_on_port_2(&core).await;

    // Its DHCP turned off: the core hears no offer for a while, and serves the LAN untagged again.
    bed.unplug_foreign_router().await;
    let silenced = Instant::now();
    let since = core.heard_so_far();
    core.apply_dhcp(group_subnets::dhcp(&[], &[])).await.expect("the DHCP area converges, serving the LAN untagged");
    let tablets = bed.ask_for_address(&tablet).await;
    let kept = core.heard_after(since).into_iter().filter_map(|o| o.held).next_back();

    let tablets = tablets.expect("the tablet gets an address from the box");
    assert!(group_subnets::in_subnet_of(&tablets, LAN), "{tablets}: the box's, on the LAN");
    assert!(kept.as_ref().is_none_or(|k| k.addresses.iter().any(|a| a.address == held.address)), "kept: {kept:?}");

    // Then its lease ends, and it is gone: the box renewed it at half its time while the port was
    // listed, so more than half of it was left.
    let left = Duration::from_secs(u64::from(LEASE_SECONDS) + 15);
    let dropped =
        core.heard(since, left, |o| o.held.as_ref().is_some_and(|h| h.addresses.is_empty())).await.unwrap_or_else(
            |e| panic!("the box still holds {} {:?} after it was silenced: {e}", held.address, silenced.elapsed()),
        );
    assert!(dropped.held.unwrap().addresses.is_empty());
    let half = Duration::from_secs(u64::from(LEASE_SECONDS / 2 - 5));
    assert!(silenced.elapsed() > half, "kept until its lease ended, not {:?}", silenced.elapsed());
}
