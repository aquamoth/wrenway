//! The black hole: a black-holed device gets no answer of any kind, not even ARP, from the box or
//! from anyone else, and nobody else notices. Taken out again, it is answered at once. A cut port
//! (`black_hole_ports`, #180) carries nothing, whoever is behind it, until it is no longer cut.
//!
//! What it sends is logged too, but the suite checks nothing of that: the log is checked by hand in
//! the lab (the PRD's "Settled at the owner's review", item 1).

use wrenway_behaviour::{INTERNET, Probe, Testbed};
use wrenway_hal::Hal;

use super::reachability::{LAN, at, expect, household, tcp, the_box};

#[tokio::test]
async fn a_black_holed_device_gets_no_answer_of_any_kind_and_nobody_else_notices() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let (tablet_address, phone_address) = ("02:00:00:00:00:01", "02:00:00:00:00:66");
    let at_home = household(&[tablet_address, phone_address], &[], &[], &[]);
    the_box(&bed, &core, at_home.clone()).await;
    let phone = bed.plug_client(2, "phone", phone_address, &format!("{}/24", at(66)), LAN).await;
    let tablet = bed.plug_client(3, "tablet", tablet_address, &format!("{}/24", at(10)), LAN).await;
    let mut tablets_download = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    let mut tablets_session = bed.connect(&tablet, &format!("{LAN}:443")).await;
    assert!(tablets_download.exchange("before").await.is_ok());
    assert_eq!(tablets_session.exchange("before").await, Ok("before".into()));
    expect(&bed, vec![(&phone, "the phone at home to management", tcp(format!("{LAN}:443")), true)]).await;

    let mut holed = household(&[tablet_address], &[], &[], &[]);
    holed.black_hole = vec![phone_address.into()];
    core.apply_reachability(holed).await.expect("the black hole");

    assert!(tablets_download.exchange("after").await.is_ok(), "the tablet's open connections stay");
    assert_eq!(tablets_session.exchange("after").await, Ok("after".into()));
    assert!(!bed.answers_arp(&phone, LAN).await, "the box doesn't answer the phone's ARP");
    assert!(!bed.answers_arp(&tablet, &at(66)).await, "the phone doesn't answer the tablet's ARP");
    assert!(bed.answers_arp(&tablet, LAN).await, "the box answers the tablet's ARP");
    // Past ARP, as a device that knew the others' hardware addresses from before would be: no IP
    // gets through either way.
    bed.pin_neighbour(&phone, LAN, &bed.lan_hardware_address().await).await;
    bed.pin_neighbour(&phone, &at(10), tablet_address).await;
    bed.pin_neighbour(&tablet, &at(66), phone_address).await;
    expect(
        &bed,
        vec![
            (&phone, "the black-holed phone to management", tcp(format!("{LAN}:443")), false),
            (&phone, "the black-holed phone to DNS over TCP", tcp(format!("{LAN}:53")), false),
            (&phone, "the black-holed phone to DNS over UDP", Probe::Dns(LAN.into()), false),
            (&phone, "the black-holed phone to the internet", tcp(format!("{INTERNET}:7")), false),
            (&phone, "the black-holed phone to the tablet", tcp(format!("{}:7", at(10))), false),
            (&tablet, "the tablet to the black-holed phone", tcp(format!("{}:7", at(66))), false),
            (&tablet, "the tablet to the internet", tcp(format!("{INTERNET}:7")), true),
            (&tablet, "the tablet to management", tcp(format!("{LAN}:443")), true),
            (&tablet, "the tablet to DNS", Probe::Dns(LAN.into()), true),
        ],
    )
    .await;
    // One way, where no answer is needed to tell: nothing reaches the phone, and nothing from it.
    assert!(!bed.datagram_arrives(&tablet, &phone, &at(66)).await, "the tablet's datagram reaches the phone");
    assert!(!bed.datagram_arrives(&phone, &tablet, &at(10)).await, "the phone's datagram reaches the tablet");
    assert_eq!(bed.ask_for_address(&phone).await, None, "the black-holed phone gets no lease");

    core.apply_reachability(at_home).await.expect("out of the black hole");

    let leased = bed.ask_for_address(&phone).await.expect("a lease, out of the black hole");
    assert!(bed.answers_arp(&phone, LAN).await, "the box answers the phone's ARP again");
    assert!(bed.datagram_arrives(&tablet, &phone, &leased).await, "the tablet's datagram reaches the phone again");
    expect(
        &bed,
        vec![
            (&phone, "the phone, out of the black hole, to management", tcp(format!("{LAN}:443")), true),
            (&tablet, "the tablet to the phone, out of the black hole", tcp(format!("{leased}:7")), true),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_cut_port_carries_nothing_whoever_sends_and_the_other_ports_carry_on() {
    // A switch in the Black hole alone on port 2 (#180): the core cuts the port, so nothing behind
    // it gets through, a device it lists in a group or one it never heard of.
    let bed = Testbed::start().await;
    let core = bed.core();
    let (tablet_address, behind_address) = ("02:00:00:00:00:01", "02:00:00:00:00:31");
    let at_home = household(&[tablet_address, behind_address], &[], &[], &[]);
    the_box(&bed, &core, at_home.clone()).await;
    let behind = bed.plug_client(2, "behind", behind_address, &format!("{}/24", at(31)), LAN).await;
    let tablet = bed.plug_client(3, "tablet", tablet_address, &format!("{}/24", at(10)), LAN).await;
    let mut tablets_download = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    assert!(tablets_download.exchange("before").await.is_ok());
    expect(&bed, vec![(&behind, "behind port 2, at home, to management", tcp(format!("{LAN}:443")), true)]).await;

    let cut = wrenway_hal::Reachability { black_hole_ports: vec![2], ..at_home.clone() };
    core.apply_reachability(cut).await.expect("port 2 cut");

    assert!(tablets_download.exchange("after").await.is_ok(), "the tablet's open connections stay");
    assert!(!bed.answers_arp(&behind, LAN).await, "the box doesn't answer ARP behind port 2");
    assert!(!bed.answers_arp(&tablet, &at(31)).await, "nothing behind port 2 answers the tablet's ARP");
    assert!(bed.answers_arp(&tablet, LAN).await, "the box answers the tablet's ARP");
    bed.pin_neighbour(&behind, LAN, &bed.lan_hardware_address().await).await;
    bed.pin_neighbour(&behind, &at(10), tablet_address).await;
    bed.pin_neighbour(&tablet, &at(31), behind_address).await;
    expect(
        &bed,
        vec![
            (&behind, "behind port 2 to management", tcp(format!("{LAN}:443")), false),
            (&behind, "behind port 2 to DNS", Probe::Dns(LAN.into()), false),
            (&behind, "behind port 2 to the internet", tcp(format!("{INTERNET}:7")), false),
            (&behind, "behind port 2 to the tablet", tcp(format!("{}:7", at(10))), false),
            (&tablet, "the tablet to behind port 2", tcp(format!("{}:7", at(31))), false),
            (&tablet, "the tablet to the internet", tcp(format!("{INTERNET}:7")), true),
            (&tablet, "the tablet to management", tcp(format!("{LAN}:443")), true),
        ],
    )
    .await;
    assert!(!bed.datagram_arrives(&tablet, &behind, &at(31)).await, "the tablet's datagram goes out on port 2");
    assert!(!bed.datagram_arrives(&behind, &tablet, &at(10)).await, "a datagram from behind port 2 gets in");
    assert_eq!(bed.ask_for_address(&behind).await, None, "nothing behind port 2 gets a lease");

    core.apply_reachability(at_home).await.expect("port 2 carries again");

    let leased = bed.ask_for_address(&behind).await.expect("a lease, port 2 no longer cut");
    assert!(bed.answers_arp(&behind, LAN).await, "the box answers ARP behind port 2 again");
    assert!(bed.datagram_arrives(&tablet, &behind, &leased).await, "the tablet's datagram goes out on port 2 again");
    expect(&bed, vec![(&behind, "behind port 2, carried again, to management", tcp(format!("{LAN}:443")), true)]).await;
}
