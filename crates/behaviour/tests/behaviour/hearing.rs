//! Hearing: every hardware address a frame comes in from on the box's ports, with the port, which
//! the core's recovery rests on (one device alone with the box soon after boot). The HAL says it
//! listens before it has heard anyone; a client alone is heard alone; a second one, or a switch that
//! only speaks spanning tree, is heard too; a black-holed client is heard though the box answers it
//! nothing; a client that moves to another port is heard there; the box's own addresses never are;
//! and a core that connects again hears it all first, and is told it all when it asks.

use std::time::Duration;

use wrenway_behaviour::{Core, Testbed};
use wrenway_hal::{AccessGroup, Dhcp, Hal, Heard, HeardAddress, Networks, Observation, Reachability};

use crate::networks::LAN;

const LAPTOP: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:02";

/// The latest report of what the HAL heard, among the observations after the first `since`, once
/// one matches `wanted`, waiting up to 20 seconds for it.
async fn heard(core: &Core, since: usize, wanted: impl Fn(&Heard) -> bool) -> Heard {
    core.heard(since, Duration::from_secs(20), |o| o.heard.as_ref().is_some_and(&wanted))
        .await
        .unwrap_or_else(|e| panic!("the HAL never reported it heard that: {e}; it said {:?}", reports(core, since)))
        .heard
        .unwrap()
}

fn reports(core: &Core, since: usize) -> Vec<Heard> {
    core.heard_after(since).into_iter().filter_map(|o| o.heard).collect()
}

fn at(hardware_address: &str, port: u32) -> HeardAddress {
    HeardAddress::on_port(hardware_address, port)
}

/// The box, as the core leaves it at once: its ports up, every one served (no WAN), and a core
/// observing it, which has been told the box's own address on the LAN: the bridge's, there only since
/// the HAL began to hear (#443).
async fn the_box() -> (Testbed, Core) {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks {
        wan: None,
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    })
    .await
    .unwrap();
    core.apply_dhcp(Dhcp { ports: vec![1, 2, 3], ..Dhcp::default() }).await.unwrap();
    let on_the_lan = bed.lan_hardware_address().await;
    heard(&core, 0, |h| h.box_address.as_ref() == Some(&on_the_lan)).await;
    (bed, core)
}

/// Whether the HAL heard exactly these, in this order.
fn only(addresses: &[HeardAddress]) -> impl Fn(&Heard) -> bool + '_ {
    move |heard| heard.addresses == addresses
}

#[tokio::test]
async fn a_client_alone_is_heard_alone_on_its_port_after_a_first_report_of_nobody() {
    let (bed, core) = the_box().await;
    let first = heard(&core, 0, |_| true).await;

    let laptop = bed.plug_client(2, "laptop", LAPTOP, "192.168.37.10/24", LAN).await;
    // It asks who has the box's address: a broadcast, from it.
    bed.ping(&laptop, LAN).await;
    let alone = heard(&core, 0, |h| !h.addresses.is_empty()).await;
    // Whatever else it says from now on, and whatever the box says, nobody else is heard.
    bed.ping(&laptop, LAN).await;
    tokio::time::sleep(Duration::from_secs(3)).await;

    assert_eq!(first.addresses, [], "the HAL says it listens before it heard anyone");
    assert_eq!(alone.addresses, [at(LAPTOP, 2)]);
    assert_eq!(reports(&core, 0).last(), Some(&alone), "nobody else since: {:?}", reports(&core, 0));
}

#[tokio::test]
async fn a_second_client_on_another_port_is_heard_too_and_a_core_that_connects_again_hears_both_first_or_asks() {
    let (bed, core) = the_box().await;
    let laptop = bed.plug_client(2, "laptop", LAPTOP, "192.168.37.10/24", LAN).await;
    bed.ping(&laptop, LAN).await;
    heard(&core, 0, only(&[at(LAPTOP, 2)])).await;

    let phone = bed.plug_client(3, "phone", PHONE, "192.168.37.11/24", LAN).await;
    bed.ping(&phone, LAN).await;
    let both = heard(&core, 0, |h| h.addresses.len() == 2).await;
    let again = core.heard_so_far();
    core.connect().await.unwrap();
    let first = core.heard(again, Duration::from_secs(10), |o| o.heard.is_some()).await.unwrap();
    // A core that starts again asks it before it hands any area (#204).
    let asked = core.heard_now().await.unwrap();

    assert_eq!(both.addresses, [at(LAPTOP, 2), at(PHONE, 3)]);
    assert_eq!(asked, both, "asked, the HAL says whom it heard so far");
    assert_eq!(first, Observation::heard(both), "a core that connects again hears what was heard first");
}

#[tokio::test]
async fn a_client_that_moves_to_another_port_is_heard_there_in_its_place() {
    let (bed, core) = the_box().await;
    let laptop = bed.plug_client(2, "laptop", LAPTOP, "192.168.37.10/24", LAN).await;
    bed.ping(&laptop, LAN).await;
    let phone = bed.plug_client(3, "phone", PHONE, "192.168.37.11/24", LAN).await;
    bed.ping(&phone, LAN).await;
    heard(&core, 0, only(&[at(LAPTOP, 2), at(PHONE, 3)])).await;

    // The laptop's cable goes into port 1: the same hardware address, on another port.
    let moved = bed.plug_client(1, "laptop-moved", LAPTOP, "192.168.37.12/24", LAN).await;
    bed.ping(&moved, LAN).await;

    heard(&core, 0, only(&[at(LAPTOP, 1), at(PHONE, 3)])).await;
}

#[tokio::test]
async fn a_switch_that_only_speaks_spanning_tree_is_heard_though_nothing_behind_it_talks() {
    let (bed, core) = the_box().await;
    let switch = bed.plug_switch(3).await;
    // Switched off and on again with its cable in, it says nothing then either.
    bed.restart_switch(&switch).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let before = reports(&core, 0);

    bed.speak_spanning_tree(&switch).await;
    let switch_heard = heard(&core, 0, |h| h.addresses.iter().any(|a| a.port == Some(3))).await;

    assert!(before.iter().all(|h| h.addresses.is_empty()), "a plain switch says nothing: {before:?}");
    assert_eq!(switch_heard.addresses.len(), 1, "{switch_heard:?}");
}

#[tokio::test]
async fn a_black_holed_client_is_heard_though_the_box_answers_it_nothing() {
    let (bed, core) = the_box().await;
    let untrusted = AccessGroup {
        id: "untrusted".into(),
        devices: vec![],
        reaches: vec![],
        internet: false,
        management: false,
        captive: false,
        sites: false,
    };
    let reachability = Reachability {
        groups: vec![untrusted],
        default_group: "untrusted".into(),
        black_hole: vec![LAPTOP.into()],
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
    };
    core.apply_reachability(reachability).await.expect("the black hole");
    let laptop = bed.plug_client(2, "laptop", LAPTOP, "192.168.37.10/24", LAN).await;

    let answered = bed.ping(&laptop, LAN).await;
    let heard = heard(&core, 0, |h| !h.addresses.is_empty()).await;

    assert!(!answered, "the box answers a black-holed client nothing");
    assert_eq!(heard.addresses, [at(LAPTOP, 2)]);
}
