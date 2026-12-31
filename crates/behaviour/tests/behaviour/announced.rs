//! What devices announce of themselves (#506), as a real avahi-daemon announces its services: the box hears
//! the name of each and what it is, on the LAN and on a group VLAN, tells the core whose it is, and tells a
//! core that connects again; a service whose name isn't its device's names nobody.

use std::time::Duration;

use wrenway_behaviour::{Core, Testbed};
use wrenway_hal::{Announced, AnnouncedKind, Hal, Networks};

use crate::group_subnets::{dhcp, networks, reachability};

const PRINTER: &str = "02:00:00:00:00:01";
const TV: &str = "02:00:00:00:00:02";
const COMPUTER: &str = "02:00:00:00:00:03";

/// Waits until the core hears, from `since` on, that `hardware_address` announces `name` and is a `kind`.
async fn heard(core: &Core, since: usize, hardware_address: &str, name: &str, kind: AnnouncedKind) {
    let named = Announced { hardware_address: hardware_address.into(), name: name.into(), kind: Some(kind) };
    core.heard(since, Duration::from_secs(20), |o| o.announced.as_ref() == Some(&named))
        .await
        .unwrap_or_else(|e| panic!("the core never heard of {name}: {e}"));
}

#[tokio::test]
async fn the_core_hears_the_name_a_device_announces_on_the_lan_and_on_a_group_vlan() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks { trunks: vec![3], ..networks() }).await.unwrap();
    core.apply_reachability(reachability(&[PRINTER, COMPUTER], &[TV])).await.unwrap();
    core.apply_dhcp(dhcp(&[PRINTER, COMPUTER], &[TV])).await.unwrap();
    let port = bed.plug_switch(2).await;
    let printer = bed.plug_dhcp_client_into(&port, "printer", PRINTER).await;
    let computer = bed.plug_dhcp_client_into(&port, "computer", COMPUTER).await;
    let switch = bed.plug_vlan_switch(3, &[20]).await;
    let tv = bed.plug_dhcp_client_on_vlan(&switch, "tv", TV, 20).await;
    for device in [&printer, &computer, &tv] {
        bed.ask_for_address(device).await.expect("an address");
    }

    // A printer the computer shares, first, so it was heard by the time the others are.
    bed.has_a_service(&computer, "Example Laser @ computer", "_ipp._tcp", "ty=Example Laser").await;
    bed.has_a_service(&printer, "Kitchen printer", "_ipp._tcp", "ty=Example Laser").await;
    bed.has_a_service(&tv, "Smart-TV-0a1b", "_googlecast._tcp", "fn=Living Room</txt-record><txt-record>ca=4101").await;

    heard(&core, 0, PRINTER, "Kitchen printer", AnnouncedKind::Printer).await;
    heard(&core, 0, TV, "Living Room", AnnouncedKind::Tv).await;
    let shared =
        core.heard(0, Duration::ZERO, |o| o.announced.as_ref().is_some_and(|a| a.hardware_address == COMPUTER));
    assert!(shared.await.is_err(), "the printer's name isn't the computer's");

    let again = core.heard_so_far();
    core.connect().await.unwrap();
    heard(&core, again, PRINTER, "Kitchen printer", AnnouncedKind::Printer).await;
}
