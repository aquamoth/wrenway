//! Which group may connect to which (#454), one way at a time: a group that may no longer reach another
//! loses what it had open there too, both ways, so a stream it once asked for ends though it says nothing
//! more; between the served ports, between two groups' subnets, and on a group VLAN. A group without the
//! internet keeps the other groups it may reach, and so does one whose internet a schedule turns off.
//!
//! A group finds the devices of the groups it may connect to, over mDNS and SSDP, on another subnet and on
//! a group VLAN, and no others; it finds the box's web UI when it may open it; and what a device sends to
//! everyone stays in its own group.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, INTERNET, Probe, Testbed};
use wrenway_hal::{Hal, InternetOff, InternetOffGroup, Networks, Reachability};

use crate::{
    group_subnets::{HOME, VISITORS, dhcp, in_subnet_of, networks, reachability},
    networks::LAN,
    resolver::the_web_ui,
};

const TABLET: &str = "02:00:00:00:00:01";
const CAMERA: &str = "02:00:00:00:00:02";

/// The tablet in Home and the camera in Visitors, which Home reaches or not, and which never reach Home.
fn home_reaches_visitors(reaches: bool) -> Reachability {
    let mut area = reachability(&[TABLET], &[CAMERA]);
    if !reaches {
        area.groups[0].reaches = vec!["home".into()];
    }
    area
}

/// The box with the ISP on port 1, `trunks` carrying the group VLANs, and the tablet and the camera placed.
async fn the_box(trunks: &[u32]) -> (Testbed, Core) {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks { trunks: trunks.to_vec(), ..networks() }).await.unwrap();
    core.apply_reachability(home_reaches_visitors(true)).await.unwrap();
    core.apply_dhcp(dhcp(&[TABLET], &[CAMERA])).await.unwrap();
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
    (bed, core)
}

fn tcp(to: impl std::fmt::Display) -> Probe {
    Probe::Tcp(to.to_string())
}

/// The tablet reaches the camera at `cameras`, one way, until Home may no longer: then what it had open
/// is cut too, the stream the camera sends by itself included.
async fn is_cut_once_not_allowed(bed: &Testbed, core: &Core, tablet: &Client, camera: &Client, cameras: &str) {
    let tablets = bed.address(tablet).await.expect("the tablet has an address");
    let probes = [(tablet, tcp(format!("{cameras}:22"))), (camera, tcp(format!("{tablets}:22")))];
    assert_eq!(bed.answered(&probes).await, [true, false], "one way only");
    let mut stream = bed.stream(tablet, camera, cameras).await;
    assert!(stream.streams().await, "the camera streams");

    core.apply_reachability(home_reaches_visitors(false)).await.expect("the reachability area converges");

    assert!(!stream.streams().await, "the stream the tablet had asked for is cut");
    assert_eq!(bed.answered(&probes).await, [false, false], "and nothing new is opened");
}

#[tokio::test]
async fn a_stream_between_two_groups_subnets_is_cut_once_the_group_that_asked_may_not() {
    let (bed, core) = the_box(&[]).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let camera = bed.plug_dhcp_client(3, "camera", CAMERA).await;
    let tablets = bed.ask_for_address(&tablet).await.expect("an address");
    let cameras = bed.ask_for_address(&camera).await.expect("an address");
    assert!(in_subnet_of(&tablets, HOME) && in_subnet_of(&cameras, VISITORS), "{tablets} and {cameras}");

    is_cut_once_not_allowed(&bed, &core, &tablet, &camera, &cameras).await;
}

#[tokio::test]
async fn a_stream_from_a_group_vlan_is_cut_once_the_group_that_asked_may_not() {
    let (bed, core) = the_box(&[3]).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let switch = bed.plug_vlan_switch(3, &[20]).await;
    let camera = bed.plug_dhcp_client_on_vlan(&switch, "camera", CAMERA, 20).await;
    bed.ask_for_address(&tablet).await.expect("an address");
    let cameras = bed.ask_for_address(&camera).await.expect("an address");
    assert!(in_subnet_of(&cameras, VISITORS), "{cameras}");

    is_cut_once_not_allowed(&bed, &core, &tablet, &camera, &cameras).await;
}

#[tokio::test]
async fn a_stream_between_two_served_ports_is_cut_once_the_group_that_asked_may_not() {
    let (bed, core) = the_box(&[]).await;
    // Both on the LAN subnet, so the box bridges what passes between them.
    let tablet = bed.plug_client(2, "tablet", TABLET, "192.168.37.10/24", LAN).await;
    let camera = bed.plug_client(3, "camera", CAMERA, "192.168.37.11/24", LAN).await;

    is_cut_once_not_allowed(&bed, &core, &tablet, &camera, "192.168.37.11").await;
}

#[tokio::test]
async fn a_group_whose_internet_is_off_by_its_rules_or_by_a_schedule_still_reaches_the_groups_it_may() {
    let (bed, core) = the_box(&[]).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let camera = bed.plug_dhcp_client(3, "camera", CAMERA).await;
    bed.ask_for_address(&tablet).await.expect("an address");
    let cameras = bed.ask_for_address(&camera).await.expect("an address");
    let probes = [(&tablet, tcp(format!("{INTERNET}:7"))), (&tablet, tcp(format!("{cameras}:22")))];
    assert_eq!(bed.answered(&probes).await, [true, true]);

    let home = InternetOffGroup { id: "home".into(), until: None };
    core.apply_internet_off(InternetOff { groups: vec![home] }).await.expect("the internet off area converges");
    assert_eq!(bed.answered(&probes).await, [false, true], "a schedule turns off the internet alone");
    core.apply_internet_off(InternetOff { groups: vec![] }).await.unwrap();
    assert_eq!(bed.answered(&probes).await, [true, true]);

    let mut area = home_reaches_visitors(true);
    area.groups[0].internet = false;
    core.apply_reachability(area).await.expect("the reachability area converges");
    assert_eq!(bed.answered(&probes).await, [false, true], "and so do its rules");
}

/// The tablet finds the camera, by its name and by a search for what it is, as long as Home may connect to
/// Visitors, and the camera never finds the tablet.
async fn is_found_while_allowed(bed: &Testbed, core: &Core, tablet: &Client, camera: &Client, cameras: &str) {
    for device in [tablet, camera] {
        bed.has_an_mdns_name(device).await;
        bed.answers_ssdp(device).await;
    }
    let cameras: std::net::Ipv4Addr = cameras.parse().unwrap();

    assert_eq!(bed.look_up_mdns(tablet, "camera.local").await, Ok(vec![cameras]), "asked once");
    assert!(bed.search_ssdp(tablet).await.contains("USN: camera"));
    assert!(bed.look_up_mdns(camera, "tablet.local").await.is_err(), "Visitors may not connect to Home");
    let heard = bed.search_ssdp(camera).await;
    assert!(!heard.contains("USN: tablet"), "{heard}");

    core.apply_reachability(home_reaches_visitors(false)).await.expect("the reachability area converges");
    // The responder looks at its file once a second.
    tokio::time::sleep(Duration::from_secs(2)).await;

    assert!(bed.look_up_mdns(tablet, "camera.local").await.is_err(), "nor does Home find it any longer");
    let heard = bed.search_ssdp(tablet).await;
    assert!(!heard.contains("USN: camera"), "{heard}");
}

#[tokio::test]
async fn a_group_finds_the_devices_on_another_subnet_it_may_connect_to() {
    let (bed, core) = the_box(&[]).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let camera = bed.plug_dhcp_client(3, "camera", CAMERA).await;
    bed.ask_for_address(&tablet).await.expect("an address");
    let cameras = bed.ask_for_address(&camera).await.expect("an address");

    is_found_while_allowed(&bed, &core, &tablet, &camera, &cameras).await;
}

#[tokio::test]
async fn a_group_finds_the_devices_on_a_group_vlan_it_may_connect_to() {
    let (bed, core) = the_box(&[3]).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let switch = bed.plug_vlan_switch(3, &[20]).await;
    let camera = bed.plug_dhcp_client_on_vlan(&switch, "camera", CAMERA, 20).await;
    bed.ask_for_address(&tablet).await.expect("an address");
    let cameras = bed.ask_for_address(&camera).await.expect("an address");

    is_found_while_allowed(&bed, &core, &tablet, &camera, &cameras).await;
}

#[tokio::test]
async fn a_desktop_takes_the_name_of_a_device_in_another_group_and_of_its_own_on_its_vlan() {
    const LAPTOP: &str = "02:00:00:00:00:03";
    let (bed, core) = the_box(&[3]).await;
    core.apply_reachability(reachability(&[TABLET, LAPTOP], &[CAMERA])).await.unwrap();
    core.apply_dhcp(dhcp(&[TABLET, LAPTOP], &[CAMERA])).await.unwrap();
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let switch = bed.plug_vlan_switch(3, &[10, 20]).await;
    let camera = bed.plug_dhcp_client_on_vlan(&switch, "camera", CAMERA, 20).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, 10).await;
    bed.ask_for_address(&tablet).await.expect("an address");
    let cameras = bed.ask_for_address(&camera).await.expect("an address");
    let laptops = bed.ask_for_address(&laptop).await.expect("an address");
    bed.has_an_mdns_name(&camera).await;
    bed.has_an_mdns_name(&laptop).await;

    assert_eq!(bed.resolve_as_a_desktop(&tablet, "camera.local").await, Ok(vec![cameras.parse().unwrap()]));
    let found = bed.resolve_as_a_desktop(&tablet, "laptop.local").await;
    assert_eq!(found, Ok(vec![laptops.parse().unwrap()]), "one group on two networks");
}

#[tokio::test]
async fn what_a_device_sends_to_everyone_goes_to_the_ports_its_group_is_on() {
    const LAPTOP: &str = "02:00:00:00:00:03";
    let (bed, core) = the_box(&[]).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, "192.168.37.10/24", LAN).await;
    let switch = bed.plug_switch(3).await;
    let camera = bed.plug_client_into(&switch, "camera", CAMERA, "192.168.37.11/24", LAN).await;
    assert!(bed.ping(&camera, LAN).await);

    assert_eq!(bed.broadcast_arrives(&tablet, &[&camera]).await, [false], "the camera is in Visitors");

    // In Visitors, with an address in the LAN subnet still, as a device just moved has.
    assert_eq!(bed.look_up_mdns(&camera, "router.local").await, Ok(vec![LAN.parse().unwrap()]));

    core.apply_reachability(reachability(&[TABLET, LAPTOP], &[CAMERA])).await.unwrap();
    let laptop = bed.plug_client_into(&switch, "laptop", LAPTOP, "192.168.37.12/24", LAN).await;
    assert!(bed.ping(&laptop, LAN).await);
    let arrives = bed.broadcast_arrives(&tablet, &[&laptop]).await;
    assert_eq!(arrives, [true], "the laptop is in Home, on the same port as the camera");
}

#[tokio::test]
async fn what_is_passed_on_to_a_group_goes_to_the_ports_its_devices_are_on() {
    const LAPTOP: &str = "02:00:00:00:00:03";
    let (bed, core) = the_box(&[3]).await;
    let mut area = home_reaches_visitors(true);
    // The laptop is in a third group, alone on its port, and finds nobody.
    let things =
        wrenway_hal::AccessGroup { id: "things".into(), devices: vec![LAPTOP.into()], ..area.groups[1].clone() };
    area.groups.push(things);
    core.apply_reachability(area).await.unwrap();
    let laptop = bed.plug_dhcp_client(2, "laptop", LAPTOP).await;
    let switch = bed.plug_vlan_switch(3, &[10, 20]).await;
    let tablet = bed.plug_dhcp_client_on_vlan(&switch, "tablet", TABLET, 10).await;
    let camera = bed.plug_dhcp_client_on_vlan(&switch, "camera", CAMERA, 20).await;
    for device in [&laptop, &tablet, &camera] {
        bed.ask_for_address(device).await.expect("an address");
    }
    bed.record_searches(&laptop).await;
    bed.record_searches(&tablet).await;
    bed.has_an_mdns_name(&camera).await;

    assert!(bed.look_up_mdns(&tablet, "camera.local").await.is_ok());

    assert!(bed.what_reached(&tablet).await.contains("camera.local"), "the camera's own words, passed on");
    assert_eq!(bed.what_reached(&laptop).await, "", "the laptop hears nothing of it");
}

#[tokio::test]
async fn a_group_that_may_open_the_web_ui_finds_it_when_it_browses_and_another_doesnt() {
    let (bed, core) = the_box(&[]).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let camera = bed.plug_dhcp_client(3, "camera", CAMERA).await;
    for device in [&tablet, &camera] {
        bed.ask_for_address(device).await.expect("an address");
    }
    bed.serve_as_core().await;
    let mut area = home_reaches_visitors(true);
    area.groups[1].management = false;
    core.apply_reachability(area.clone()).await.expect("the reachability area converges");
    // The responder looks at its file once a second.
    tokio::time::sleep(Duration::from_secs(2)).await;
    bed.record_searches(&camera).await;

    let listed = bed.browse(&tablet, "_https._tcp").await;
    assert_eq!(listed, [the_web_ui(HOME, 443)]);
    assert_eq!(bed.browse(&camera, "_https._tcp").await, [], "Visitors may not open it");
    let heard = bed.what_reached(&camera).await;
    assert!(!heard.contains("Wrenway"), "nor does it hear what the tablet is told: {heard}");
    let it = tcp(format!("{}:{}", listed[0].address, listed[0].port));
    assert_eq!(bed.answered(&[(&tablet, it)]).await, [true], "it opens where it is listed");

    area.groups[1].management = true;
    core.apply_reachability(area).await.expect("the reachability area converges");
    tokio::time::sleep(Duration::from_secs(2)).await;

    assert_eq!(bed.browse(&camera, "_https._tcp").await, [the_web_ui(VISITORS, 443)]);
}
