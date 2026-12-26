//! Group VLANs: the box's port to a reported switch (a trunk) carries every group VLAN tagged beside
//! the LAN untagged. A device a VLAN-aware switch puts on a group's VLAN gets its address in that
//! group's subnet and that group's rules, whatever its hardware address; it reaches its group's
//! devices on the untagged LAN in the subnet they share, through the box; its DNS to the box lands
//! on the box's address on its VLAN; and the black hole, the pause and the rate limits hold on its
//! tagged traffic as on the LAN. A port without a reported switch carries no group VLAN: a tagged
//! frame there reaches nothing, and the HAL reports it dropped (#192). A restart of the HAL takes no
//! VLAN off a trunk (#204). Group VLANs that go and come back, as across an unconfirmed Activate and
//! the next, serve their devices again (#298).

use std::time::Duration;

use wrenway_behaviour::{Client, Core, Direction, INTERNET, Probe, Testbed};
use wrenway_hal::{DroppedVlan, DroppedVlans, GroupNetwork, GroupRateLimit, Hal, HeardAddress, Networks, RateLimits};

use crate::{
    group_subnets::{HOME, VISITORS, dhcp, in_subnet_of, networks, reachability, router_local_as_a_desktop},
    networks::LAN,
};

/// Home's VLAN and Visitors', as [`networks`] names them.
const HOME_VLAN: u16 = 10;
const VISITORS_VLAN: u16 = 20;

const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:02";
const LAPTOP: &str = "02:00:00:00:00:03";

/// The group subnets and VLANs, with `trunks` carrying the group VLANs.
fn trunked(trunks: &[u32]) -> Networks {
    Networks { trunks: trunks.to_vec(), ..networks() }
}

/// The box with the ISP on port 1, `trunks` carrying the group VLANs, everyone in `home` placed in
/// Home and served from its subnet by hardware address, Visitors the default group, and a core
/// observing it once the WAN has its lease.
async fn the_box(trunks: &[u32], home: &[&str]) -> (Testbed, Core) {
    the_box_reading_back(trunks, home, None).await
}

/// As [`the_box`], its HAL reading back every `period` seconds when given one.
async fn the_box_reading_back(trunks: &[u32], home: &[&str], period: Option<u64>) -> (Testbed, Core) {
    let bed = Testbed::start().await;
    if let Some(seconds) = period {
        bed.read_back_every(seconds).await;
    }
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(trunked(trunks)).await.expect("the networks area converges with the group VLANs");
    core.apply_reachability(reachability(home, &[])).await.unwrap();
    core.apply_dhcp(dhcp(home, &[])).await.unwrap();
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
    (bed, core)
}

/// `client`'s address once it asked for one, which it must get.
async fn address_of(bed: &Testbed, client: &Client) -> String {
    bed.ask_for_address(client).await.expect("an address")
}

fn tcp(to: impl std::fmt::Display) -> Probe {
    Probe::Tcp(to.to_string())
}

#[tokio::test]
async fn a_device_on_a_groups_vlan_behind_a_trunk_gets_an_address_in_that_groups_subnet_and_its_rules() {
    // The phone is placed in Home by its hardware address, but the switch puts it on Visitors' VLAN.
    let (bed, core) = the_box(&[2], &[TABLET, PHONE, LAPTOP]).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN, VISITORS_VLAN]).await;
    let phone = bed.plug_dhcp_client_on_vlan(&switch, "phone", PHONE, VISITORS_VLAN).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;
    let tablet = bed.plug_dhcp_client(3, "tablet", TABLET).await;

    let (phones, laptops, tablets) =
        (address_of(&bed, &phone).await, address_of(&bed, &laptop).await, address_of(&bed, &tablet).await);

    assert!(in_subnet_of(&phones, VISITORS), "{phones}: the VLAN decides, not the hardware address");
    assert!(in_subnet_of(&laptops, HOME), "{laptops}");
    assert!(in_subnet_of(&tablets, HOME), "{tablets}: on the LAN untagged, by its hardware address");
    let answered = bed
        .answered(&[
            (&phone, tcp(format!("{tablets}:22"))),
            (&tablet, tcp(format!("{phones}:22"))),
            (&phone, tcp(format!("{INTERNET}:7"))),
            (&phone, tcp(format!("{laptops}:22"))),
            (&laptop, tcp(format!("{HOME}:443"))),
        ])
        .await;
    assert_eq!(
        answered,
        [false, true, true, false, true],
        "Visitors reach nobody, but the internet; Home reaches Visitors and the management"
    );
    let heard = core
        .heard(0, Duration::from_secs(10), |o| {
            o.heard.as_ref().is_some_and(|h| h.addresses.contains(&HeardAddress::on_port(LAPTOP, 2)))
        })
        .await;
    assert!(heard.is_ok(), "the laptop's tagged frames are heard on the trunk's port");
}

#[tokio::test]
async fn a_device_on_a_groups_vlan_and_one_of_its_group_on_the_untagged_lan_reach_each_other_in_their_subnet() {
    let (bed, _core) = the_box(&[2], &[TABLET, LAPTOP]).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN, VISITORS_VLAN]).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;
    let tablet = bed.plug_dhcp_client(3, "tablet", TABLET).await;
    let (laptops, tablets) = (address_of(&bed, &laptop).await, address_of(&bed, &tablet).await);
    assert!(in_subnet_of(&laptops, HOME) && in_subnet_of(&tablets, HOME), "{laptops} and {tablets}");

    let answered =
        bed.answered(&[(&laptop, tcp(format!("{tablets}:22"))), (&tablet, tcp(format!("{laptops}:22")))]).await;

    assert_eq!(answered, [true, true], "one subnet on the VLAN and untagged, joined through the box");
}

#[tokio::test]
async fn a_port_without_a_reported_switch_carries_no_group_vlan_and_a_tagged_frame_there_reaches_nothing() {
    let (bed, core) = the_box(&[], &[LAPTOP]).await;
    let switch = bed.plug_vlan_switch(3, &[HOME_VLAN]).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;
    let intruder = bed.plug_client_on_vlan(&switch, "intruder", PHONE, "192.168.42.200/24", HOME, HOME_VLAN).await;
    let reaches_the_box = || async {
        bed.answered(&[(&intruder, Probe::Dns(HOME.into())), (&intruder, tcp(format!("{INTERNET}:7")))]).await
    };

    assert_eq!(bed.ask_for_address(&laptop).await, None, "no DHCP on a VLAN the port doesn't carry");
    assert_eq!(reaches_the_box().await, [false, false]);

    core.apply_networks(trunked(&[3])).await.expect("port 3 becomes a trunk");
    let laptops = address_of(&bed, &laptop).await;
    assert!(in_subnet_of(&laptops, HOME), "{laptops}");

    core.apply_networks(trunked(&[])).await.expect("and no longer is one");
    assert_eq!(reaches_the_box().await, [false, false], "the VLAN went with it");
    assert_eq!(bed.ask_for_address(&laptop).await, None);
}

#[tokio::test]
async fn group_vlans_that_go_and_come_back_serve_their_devices_again() {
    // As an unconfirmed Activate's revert, then the next Activate (#298).
    let (bed, core) = the_box(&[2], &[LAPTOP]).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN]).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;
    let without_vlans = Networks {
        groups: networks().groups.into_iter().map(|g| GroupNetwork { vlan: None, ..g }).collect(),
        ..trunked(&[2])
    };

    core.apply_networks(without_vlans).await.expect("the group VLANs go");
    assert_eq!(bed.ask_for_address(&laptop).await, None, "Home's VLAN went");
    core.apply_networks(trunked(&[2])).await.expect("the group VLANs come back");

    let laptops = address_of(&bed, &laptop).await;
    assert!(in_subnet_of(&laptops, HOME), "{laptops}");
}

/// The first report of the tagged frames the box drops among the observations after the first
/// `since` that matches `wanted`, waiting up to 20 seconds for it.
async fn dropped(core: &Core, since: usize, wanted: impl Fn(&DroppedVlans) -> bool) -> DroppedVlans {
    core.heard(since, Duration::from_secs(20), |o| o.dropped_vlans.as_ref().is_some_and(&wanted))
        .await
        .unwrap_or_else(|e| {
            let said: Vec<_> = core.heard_after(since).into_iter().filter_map(|o| o.dropped_vlans).collect();
            panic!("the HAL never reported dropping that: {e}; it said {said:?}")
        })
        .dropped_vlans
        .unwrap()
}

#[tokio::test]
async fn a_switch_sending_tagged_frames_on_a_port_that_isnt_a_trunk_is_reported_until_the_port_carries_its_vlan() {
    let (bed, core) = the_box(&[], &[LAPTOP]).await;
    let switch = bed.plug_vlan_switch(3, &[HOME_VLAN]).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;

    assert_eq!(bed.ask_for_address(&laptop).await, None, "dropped");
    let reported = dropped(&core, 0, |d| !d.dropped.is_empty()).await;
    assert_eq!(
        reported.dropped,
        [DroppedVlan { port: 3, vlan: HOME_VLAN, hardware_address: LAPTOP.into() }],
        "the port, the VLAN, and who sent it"
    );

    let since = core.heard_so_far();
    core.apply_networks(trunked(&[3])).await.expect("port 3 becomes a trunk");
    dropped(&core, since, |d| d.dropped.is_empty()).await;
    address_of(&bed, &laptop).await;
    let said: Vec<_> = core.heard_after(since).into_iter().filter_map(|o| o.dropped_vlans).collect();
    assert_eq!(said.last(), Some(&DroppedVlans::default()), "nothing dropped since: {said:?}");
}
#[tokio::test]
async fn a_device_on_a_groups_vlan_finds_the_appliance_at_its_address_on_that_vlan() {
    let (bed, _core) = the_box(&[2], &[LAPTOP]).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN]).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;
    address_of(&bed, &laptop).await;

    // Asked at the LAN address, as a device that kept it from before would.
    let at_the_lan = bed.look_up(&laptop, LAN, "router.home.arpa").await;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let over_mdns = loop {
        let answer = bed.look_up_mdns(&laptop, "router.local").await;
        if answer.as_ref().is_ok_and(|a| a.contains(&HOME.parse().unwrap())) || std::time::Instant::now() > deadline {
            break answer;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let as_a_desktop = router_local_as_a_desktop(&bed, &laptop, HOME).await;

    assert_eq!(at_the_lan, Ok(vec![HOME.parse().unwrap()]), "its DNS lands on the box's address on its VLAN");
    assert_eq!(over_mdns, Ok(vec![HOME.parse().unwrap()]), "router.local on its VLAN is the box there alone");
    assert_eq!(as_a_desktop, Ok(vec![HOME.parse().unwrap()]), "and so it is to a desktop on the VLAN");
}

#[tokio::test]
async fn the_black_hole_the_pause_and_the_rate_limits_hold_on_a_groups_vlan() {
    const HOLED: &str = "02:00:00:00:00:21";
    const PAUSED: &str = "02:00:00:00:00:22";
    const THROTTLED: &str = "02:00:00:00:00:23";
    const FREE: &str = "02:00:00:00:00:24";
    const LIMIT: u32 = 2000;
    let devices = [HOLED, PAUSED, THROTTLED, FREE];
    let (bed, core) = the_box(&[2], &devices).await;
    let mut rules = reachability(&devices, &[]);
    rules.black_hole = vec![HOLED.into()];
    rules.paused = vec![PAUSED.into()];
    core.apply_reachability(rules).await.unwrap();
    let throttled = GroupRateLimit {
        id: "home".into(),
        devices: vec![THROTTLED.into()],
        download_kbps: Some(LIMIT),
        upload_kbps: Some(LIMIT),
    };
    core.apply_rate_limits(RateLimits { groups: vec![throttled] }).await.expect("the rate limits area converges");
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN]).await;
    let holed = bed.plug_dhcp_client_on_vlan(&switch, "holed", HOLED, HOME_VLAN).await;
    let paused = bed.plug_dhcp_client_on_vlan(&switch, "paused", PAUSED, HOME_VLAN).await;
    let throttled = bed.plug_dhcp_client_on_vlan(&switch, "throttled", THROTTLED, HOME_VLAN).await;
    let free = bed.plug_dhcp_client_on_vlan(&switch, "free", FREE, HOME_VLAN).await;
    let (holed_addr, addresses) = tokio::join!(bed.ask_for_address(&holed), async {
        let mut out = Vec::new();
        for client in [&paused, &throttled, &free] {
            out.push(address_of(&bed, client).await);
        }
        out
    });
    assert_eq!(holed_addr, None, "the black-holed one gets no address");
    for address in addresses {
        assert!(in_subnet_of(&address, HOME), "{address}: a paused device still gets its address");
    }

    let answered = bed
        .answered(&[
            (&holed, Probe::Dns(HOME.into())),
            (&paused, tcp(format!("{INTERNET}:7"))),
            (&paused, Probe::Dns(HOME.into())),
            (&free, tcp(format!("{INTERNET}:7"))),
        ])
        .await;
    assert_eq!(answered, [false, false, false, true], "the black hole and the pause hold; the free one is let through");
    let down = bed.throughput(&[&throttled, &free], Direction::Download).await;
    let up = bed.throughput(&[&throttled], Direction::Upload).await;
    assert!(down[0] as f64 <= f64::from(LIMIT) * 1.3, "{down:?} kbit/s down, held to {LIMIT}");
    assert!(down[1] >= 8 * u64::from(LIMIT), "{down:?} kbit/s down, the free one unthrottled");
    assert!(up[0] as f64 <= f64::from(LIMIT) * 1.3, "{up:?} kbit/s up, held to {LIMIT}");
}

#[tokio::test]
async fn a_group_vlan_taken_off_a_trunk_by_hand_is_put_back_and_reported() {
    use crate::drift::{SOON, drift, within};
    let (bed, core) = the_box_reading_back(&[2], &[LAPTOP], Some(SOON)).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN]).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;
    address_of(&bed, &laptop).await;
    let since = core.heard_so_far();

    bed.take_vlan_off_by_hand(2, HOME_VLAN).await;

    let drift = drift(&core, since, "networks", within(SOON)).await;
    assert!(drift.repaired, "{drift:?}");
    let laptops = address_of(&bed, &laptop).await;
    assert!(in_subnet_of(&laptops, HOME), "{laptops}: the trunk carries Home's VLAN again");
}

#[tokio::test]
async fn a_device_on_a_groups_vlan_behind_a_trunk_reaches_the_box_throughout_a_restart_of_the_hal() {
    let (bed, core) = the_box(&[2], &[LAPTOP]).await;
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN]).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, HOME_VLAN).await;
    address_of(&bed, &laptop).await;
    bed.keep_pinging(&laptop, HOME).await;

    // The HAL starts again on its own, and waits for the core, which hands every area again.
    bed.restart_hal().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    core.connect().await.unwrap();
    core.apply_networks(trunked(&[2])).await.unwrap();
    core.apply_reachability(reachability(&[LAPTOP], &[])).await.unwrap();
    core.apply_dhcp(dhcp(&[LAPTOP], &[])).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;

    let (sent, unanswered) = bed.pings_unanswered(&laptop).await;
    assert!(sent >= 20, "{sent} pings");
    assert_eq!(unanswered, 0, "the trunk carried Home's VLAN throughout: {unanswered} of {sent} pings unanswered");
    let laptops = address_of(&bed, &laptop).await;
    assert!(in_subnet_of(&laptops, HOME), "{laptops}");
}

/// Mixed access points (#253): one bridges its Wi-Fi onto the LAN untagged, another puts each device
/// on its group's VLAN, and a device roams between them, here on an access port of the switch that
/// moves between VLAN 1 and Visitors' VLAN. Each group subnet is on both, so the phone keeps its
/// address and Visitors' rules wherever it is, the HAL handed nothing new. It asks for nothing as it
/// roams, as a device on Wi-Fi doesn't: the box follows it by where its bridge learns it, within
/// seconds, both ways and again.
#[tokio::test]
async fn a_device_roaming_between_the_untagged_lan_and_its_groups_vlan_keeps_its_address_and_its_groups_rules() {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(trunked(&[2])).await.unwrap();
    core.apply_reachability(reachability(&[TABLET], &[PHONE])).await.unwrap();
    core.apply_dhcp(dhcp(&[TABLET], &[PHONE])).await.unwrap();
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
    let switch = bed.plug_vlan_switch(2, &[HOME_VLAN, VISITORS_VLAN]).await;
    let phone = bed.plug_dhcp_client_into(&switch, "phone", PHONE).await;
    let tablet = bed.plug_dhcp_client(3, "tablet", TABLET).await;
    let (phones, tablets) = (address_of(&bed, &phone).await, address_of(&bed, &tablet).await);
    assert!(in_subnet_of(&phones, VISITORS), "{phones}: untagged, served by its hardware address");
    // The internet, but not Home; Home reaches it. Each probe tries for about a second, so a
    // connection's first packet, lost while the box catches up, is sent again within it.
    const VISITORS_RULES: [bool; 3] = [true, false, true];
    let rules_hold_within = |seconds: u64| {
        let (bed, phone, tablet, phones, tablets) = (&bed, &phone, &tablet, &phones, &tablets);
        async move {
            let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
            loop {
                let answered = bed
                    .answered(&[
                        (phone, tcp(format!("{INTERNET}:7"))),
                        (phone, tcp(format!("{tablets}:22"))),
                        (tablet, tcp(format!("{phones}:22"))),
                    ])
                    .await;
                if answered == VISITORS_RULES || std::time::Instant::now() > deadline {
                    return answered;
                }
            }
        }
    };
    assert_eq!(rules_hold_within(0).await, VISITORS_RULES, "untagged");

    for round in 1..=2 {
        bed.move_to_vlan(&switch, &phone, VISITORS_VLAN).await;
        assert_eq!(rules_hold_within(8).await, VISITORS_RULES, "on Visitors' VLAN, round {round}");
        assert_eq!(address_of(&bed, &phone).await, phones, "on Visitors' VLAN, the same address, round {round}");

        bed.move_off_vlan(&switch, &phone, VISITORS_VLAN).await;
        assert_eq!(rules_hold_within(10).await, VISITORS_RULES, "untagged again, round {round}");
        assert_eq!(address_of(&bed, &phone).await, phones, "untagged again, the same address, round {round}");
    }
}
