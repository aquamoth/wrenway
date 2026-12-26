//! Which group may connect to which (#454), one way at a time: a group that may no longer reach another
//! loses what it had open there too, both ways, so a stream it once asked for ends though it says nothing
//! more; between the served ports, between two groups' subnets, and on a group VLAN. A group without the
//! internet keeps the other groups it may reach, and so does one whose internet a schedule turns off.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, INTERNET, Probe, Testbed};
use wrenway_hal::{Hal, InternetOff, InternetOffGroup, Networks, Reachability};

use crate::{
    group_subnets::{HOME, VISITORS, dhcp, in_subnet_of, networks, reachability},
    networks::LAN,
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
