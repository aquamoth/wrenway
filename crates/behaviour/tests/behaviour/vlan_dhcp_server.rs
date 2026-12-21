//! A DHCP server on a VLAN the box uses, before Activate (#319): someone else's network on Visitors'
//! VLAN behind a trunk on port 3. The HAL listens for a DHCP server on each VLAN the DHCP area lists
//! (`listen_vlans`), tagged, on every served port, and reports the one it hears there. While the
//! DHCP area says so (`quiet_everywhere`), the box answers nobody at all, untagged or tagged. Once
//! that server is gone the HAL reports nobody there within a while, and the box serves again as the
//! area says.
//!
//! The suite plays the core: the core's own tests show when it quiets the box, and that it refuses
//! Activate meanwhile. The other network's DHCP server is the old router's namespace, on an access
//! port of Visitors' VLAN of a VLAN-aware switch.

use std::time::Duration;

use wrenway_behaviour::{Core, FOREIGN_ROUTER_HARDWARE, Testbed};
use wrenway_hal::{Dhcp, Hal, Networks, Observation, VlanServer};

use crate::{group_subnets, networks::LAN, other_dhcp_server::before_activate};

/// A device on the LAN untagged, behind a switch on port 2.
const LAPTOP: &str = "02:00:00:00:00:03";
/// A device on Home's VLAN, behind the VLAN-aware switch on port 3.
const PHONE: &str = "02:00:00:00:00:02";

/// How long the HAL takes, at most, to hear a server on a VLAN, or to report it gone: it asks every
/// 10 seconds, and forgets a server 35 seconds after its last offer.
const WITHIN: Duration = Duration::from_secs(60);

/// Ports 2 and 3 served with Home's and Visitors' VLANs (10 and 20), the HAL listening on both.
fn listening() -> Dhcp {
    Dhcp { listen_vlans: vec![10, 20], ..group_subnets::dhcp(&[], &[]) }
}

/// The servers on VLANs in `observation`, if it reports them.
fn on_vlans(observation: &Observation) -> Option<&[VlanServer]> {
    observation.vlan_servers.as_ref().map(|v| v.servers.as_slice())
}

/// The first report after the first `since` observations that `matches`, within [`WITHIN`].
async fn reported(core: &Core, since: usize, matches: impl Fn(&[VlanServer]) -> bool) -> Vec<VlanServer> {
    let heard = core.heard(since, WITHIN, |o| on_vlans(o).is_some_and(&matches)).await;
    heard.unwrap_or_else(|e| panic!("{e}: {:?}", core.heard_after(since))).vlan_servers.unwrap().servers
}

#[tokio::test]
async fn before_activate_a_dhcp_server_on_a_vlan_the_box_uses_is_heard_and_while_quiet_the_box_answers_nobody_until_it_is_gone()
 {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks { trunks: vec![3], ..group_subnets::networks() }).await.unwrap();
    core.apply_reachability(before_activate()).await.unwrap();
    let (two, three) = (bed.plug_switch(2).await, bed.plug_vlan_switch(3, &[10, 20]).await);
    let laptop = bed.plug_dhcp_client_into(&two, "laptop", LAPTOP).await;
    let phone = bed.plug_dhcp_client_on_vlan(&three, "phone", PHONE, 10).await;
    bed.plug_foreign_router_on_vlan(&three, 20).await;
    core.apply_dhcp(listening()).await.expect("the DHCP area converges, listening on VLANs 10 and 20");

    // The HAL hears the other network's server on Visitors' VLAN behind port 3, and nothing else.
    let heard = reported(&core, 0, |servers| !servers.is_empty()).await;
    let server = VlanServer { port: 3, vlan: 20, hardware_address: FOREIGN_ROUTER_HARDWARE.into() };
    assert_eq!(heard, [server]);

    // The core quiets the box everywhere: nobody gets an address from it, untagged or tagged.
    core.apply_dhcp(Dhcp { quiet_everywhere: true, ..listening() }).await.expect("the DHCP area converges, quiet");
    assert_eq!(bed.ask_for_address(&laptop).await, None, "nobody answers on the LAN untagged");
    assert_eq!(bed.ask_for_address(&phone).await, None, "nobody answers on Home's VLAN");

    // It is unplugged: the HAL reports nobody there, the core lets the box serve again.
    let since = core.heard_so_far();
    bed.unplug_foreign_router().await;
    reported(&core, since, <[VlanServer]>::is_empty).await;
    core.apply_dhcp(listening()).await.expect("the DHCP area converges, serving again");
    let laptops = bed.ask_for_address(&laptop).await.expect("the laptop gets an address");
    let phones = bed.ask_for_address(&phone).await.expect("the phone gets an address");
    assert!(group_subnets::in_subnet_of(&laptops, LAN), "{laptops}: the box's, on the LAN");
    assert!(group_subnets::in_subnet_of(&phones, group_subnets::HOME), "{phones}: the box's, in Home's subnet");
}
