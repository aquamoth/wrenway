//! RADIUS: the box answers the MAC authentication (MAB) of the switches and access points the RADIUS
//! area names, as a switch asks for each hardware address it hears on a port: with the VLAN of the
//! address's group (RFC 3580's tunnel attributes), with the default VLAN for any other, and with none
//! for one the area puts on the LAN untagged. A switch the area doesn't name, or one with another
//! secret, gets no answer. A device moved to another group is answered with its new group's VLAN at
//! the next request, and each request answered is reported as an observation. A Disconnect for a
//! device reaches the switch the core names, as RFC 5176 has it, when the area names that switch.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, RadiusAnswer, Testbed};
use wrenway_hal::{Hal, Radius, RadiusDevice};

use crate::{
    group_subnets::{dhcp, networks, reachability},
    networks::LAN,
};

/// The secret the switch shares with the box.
const SECRET: &str = "an3xamplesecret4radius";

/// The switch's address in the LAN subnet, and another device's there, which isn't a switch the area
/// names.
const SWITCH_AT: &str = "192.168.37.20";
const STRANGER_AT: &str = "192.168.37.30";

/// The switch itself, a tablet the core knows, an access point, and an address nobody knows.
const SWITCH: &str = "02:00:00:00:00:21";
const STRANGER: &str = "02:00:00:00:00:31";
const TABLET: &str = "02:00:00:00:00:01";
const ACCESS_POINT: &str = "02:00:00:00:00:22";
const UNKNOWN: &str = "02:00:00:00:00:99";

/// Home's VLAN, Visitors', and Untrusted's, the default.
const HOME_VLAN: u16 = 10;
const VISITORS_VLAN: u16 = 20;
const UNTRUSTED_VLAN: u16 = 30;

/// The RADIUS area with the switch as its client: the tablet on `tablets` VLAN, the access point on
/// the LAN untagged, and anyone else on Untrusted's.
fn radius(tablets: u16) -> Radius {
    Radius {
        secret: SECRET.into(),
        clients: vec![SWITCH_AT.into()],
        devices: vec![
            RadiusDevice { hardware_address: TABLET.into(), vlan: Some(tablets) },
            RadiusDevice { hardware_address: ACCESS_POINT.into(), vlan: None },
        ],
        default_vlan: Some(UNTRUSTED_VLAN),
    }
}

/// The box with the group subnets, a switch with a fixed address on port 2 and a stranger on port
/// 3, and the RADIUS area handed with the tablet in Home.
async fn the_box() -> (Testbed, Core, Client, Client) {
    let bed = Testbed::start().await;
    let switch = bed.plug_client(2, "switch", SWITCH, &format!("{SWITCH_AT}/24"), LAN).await;
    let stranger = bed.plug_client(3, "stranger", STRANGER, &format!("{STRANGER_AT}/24"), LAN).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks()).await.unwrap();
    core.apply_reachability(reachability(&[], &[])).await.unwrap();
    core.apply_dhcp(dhcp(&[], &[])).await.unwrap();
    core.apply_radius(radius(HOME_VLAN)).await.expect("the RADIUS area converges");
    (bed, core, switch, stranger)
}

fn accepted(vlan: Option<u16>) -> Option<RadiusAnswer> {
    Some(RadiusAnswer::Accepted { vlan })
}

#[tokio::test]
async fn a_known_device_gets_its_groups_vlan_an_unknown_one_untrusteds_and_a_stranger_no_answer() {
    let (bed, _core, switch, stranger) = the_box().await;

    assert_eq!(bed.ask_radius(&switch, LAN, TABLET, 3, SECRET).await, accepted(Some(HOME_VLAN)));
    assert_eq!(bed.ask_radius(&switch, LAN, UNKNOWN, 4, SECRET).await, accepted(Some(UNTRUSTED_VLAN)));
    assert_eq!(bed.ask_radius(&switch, LAN, ACCESS_POINT, 8, SECRET).await, accepted(None), "on the LAN untagged");
    assert_eq!(bed.ask_radius(&stranger, LAN, TABLET, 3, SECRET).await, None, "not a client of the area");
    assert_eq!(bed.ask_radius(&switch, LAN, TABLET, 3, "another-secret").await, None, "not the area's secret");
}

#[tokio::test]
async fn a_move_changes_the_next_answer() {
    let (bed, core, switch, _) = the_box().await;
    assert_eq!(bed.ask_radius(&switch, LAN, TABLET, 3, SECRET).await, accepted(Some(HOME_VLAN)));

    core.apply_radius(radius(VISITORS_VLAN)).await.expect("the tablet moved to Visitors");

    assert_eq!(bed.ask_radius(&switch, LAN, TABLET, 3, SECRET).await, accepted(Some(VISITORS_VLAN)));
}

#[tokio::test]
async fn a_switch_the_area_names_later_is_answered_and_one_it_no_longer_names_is_not() {
    let (bed, core, switch, stranger) = the_box().await;

    core.apply_radius(Radius { clients: vec![STRANGER_AT.into()], ..radius(HOME_VLAN) }).await.unwrap();

    assert_eq!(bed.ask_radius(&stranger, LAN, TABLET, 3, SECRET).await, accepted(Some(HOME_VLAN)));
    assert_eq!(bed.ask_radius(&switch, LAN, TABLET, 3, SECRET).await, None);
}

#[tokio::test]
async fn each_request_answered_is_reported_with_the_switch_the_port_and_the_hardware_address() {
    let (bed, core, switch, stranger) = the_box().await;
    let since = core.heard_so_far();

    bed.ask_radius(&stranger, LAN, UNKNOWN, 5, SECRET).await;
    bed.ask_radius(&switch, LAN, TABLET, 3, SECRET).await;

    let heard = core.heard(since, Duration::from_secs(10), |o| o.radius.is_some()).await.expect("the request reported");
    let request = heard.radius.unwrap();
    assert_eq!(
        (request.client.as_str(), request.hardware_address.as_str(), request.port),
        (SWITCH_AT, TABLET, Some(3)),
        "the stranger's request, which got no answer, isn't reported"
    );
}

#[tokio::test]
async fn a_radius_server_stopped_by_hand_is_started_again_as_drift() {
    let bed = Testbed::start().await;
    bed.read_back_every(2).await;
    let switch = bed.plug_client(2, "switch", SWITCH, &format!("{SWITCH_AT}/24"), LAN).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks()).await.unwrap();
    core.apply_reachability(reachability(&[], &[])).await.unwrap();
    core.apply_dhcp(dhcp(&[], &[])).await.unwrap();
    core.apply_radius(radius(HOME_VLAN)).await.unwrap();
    let since = core.heard_so_far();

    bed.stop_radius_server_by_hand().await;

    let drift = core
        .heard(since, Duration::from_secs(15), |o| o.drift.as_ref().is_some_and(|d| d.area == "radius"))
        .await
        .expect("a drift in the RADIUS area")
        .drift
        .unwrap();
    assert!(drift.repaired, "{drift:?}");
    assert_eq!(bed.ask_radius(&switch, LAN, TABLET, 3, SECRET).await, accepted(Some(HOME_VLAN)));
}

#[tokio::test]
async fn a_moved_device_is_named_in_a_disconnect_the_switch_hears_signed_with_the_secret() {
    let (bed, core, switch, _) = the_box().await;
    bed.listen_for_disconnects(&switch).await;
    core.apply_radius(radius(VISITORS_VLAN)).await.expect("the tablet moved to Visitors");

    core.radius_disconnect(SWITCH_AT.into(), TABLET.into()).await.expect("the Disconnect is sent");

    let heard = bed.disconnect_heard(&switch, SECRET).await.expect("the switch hears a Disconnect-Request");
    assert_eq!(heard.calling_station_id.as_deref(), Some("02-00-00-00-00-01"), "RFC 3580's spelling");
    assert!(heard.signed, "signed with the area's secret");
    assert!(!bed.disconnect_heard(&switch, "another-secret").await.unwrap().signed, "and no other");
    assert_eq!(bed.ask_radius(&switch, LAN, TABLET, 3, SECRET).await, accepted(Some(VISITORS_VLAN)));
}

#[tokio::test]
async fn a_disconnect_to_a_switch_the_area_doesnt_name_is_refused_and_never_sent() {
    let (bed, core, _, stranger) = the_box().await;
    bed.listen_for_disconnects(&stranger).await;

    let refused = core.radius_disconnect(STRANGER_AT.into(), TABLET.into()).await;

    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(bed.disconnect_heard(&stranger, SECRET).await, None);
}
