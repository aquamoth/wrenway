//! Reachability: who reaches what, as real traffic between clients on the served ports, the WAN
//! side and the box. Each access group reaches the groups it names, between served ports too, and
//! the internet and the appliance's management when it has them; every device reaches the
//! appliance's DNS; the WAN side reaches none of it; a paused device reaches nothing and is back at
//! once when resumed; and a move takes effect even on open connections.
//!
//! Peers are probed on a port nobody listens on: a reset is an answer, so a refusal means the probe
//! got through, and silence that it didn't. The DHCP server's side (a paused device keeps its lease,
//! the LAN always reaches DHCP) is checked once the HAL serves DHCP.

use std::time::{Duration, Instant};

use wrenway_behaviour::{Client, Core, INTERNET, Probe, Testbed};
use wrenway_hal::{AccessGroup, Dhcp, Hal, Networks, Reachability};

/// The LAN the core picked: the appliance's own address on it.
pub(super) const LAN: &str = "192.168.37.1";
const LAN_PREFIX: &str = "192.168.37.0/24";

/// Where a client's address is, in `192.168.37.0/24`.
pub(super) fn at(host: u8) -> String {
    format!("192.168.37.{host}")
}

fn group(id: &str, devices: &[&str], reaches: &[&str], internet: bool, management: bool) -> AccessGroup {
    AccessGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
        reaches: reaches.iter().map(|r| r.to_string()).collect(),
        internet,
        management,
        captive: false,
        sites: false,
    }
}

/// Home reaches itself and IoT, the internet and management. IoT reaches nothing, and is where an
/// address in no list lands. Visitors reach each other and the internet, but no home device.
pub(super) fn household(home: &[&str], iot: &[&str], visitors: &[&str], paused: &[&str]) -> Reachability {
    Reachability {
        groups: vec![
            group("home", home, &["home", "iot"], true, true),
            group("iot", iot, &[], false, false),
            group("visitors", visitors, &["visitors"], true, false),
        ],
        default_group: "iot".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: paused.iter().map(|p| p.to_string()).collect(),
        ..Reachability::default()
    }
}

/// The box with the ISP on port 1 as the WAN, ports 2 and 3 served, and `reachability` handed as
/// the core hands it. Gives the WAN lease's address.
pub(super) async fn the_box(bed: &Testbed, core: &Core, reachability: Reachability) -> String {
    bed.plug_isp(1).await;
    core.connect().await.unwrap();
    core.apply_networks(Networks {
        wan: Some(1),
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    })
    .await
    .unwrap();
    core.apply_reachability(reachability).await.expect("the reachability area converges");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    bed.serve_as_core().await;
    let heard = core
        .heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
    heard.upstream.and_then(|u| u.lease).unwrap().address
}

pub(super) fn tcp(to: impl std::fmt::Display) -> Probe {
    Probe::Tcp(to.to_string())
}

/// Runs every probe, and fails naming each one whose answer isn't the one `expected`.
pub(super) async fn expect(bed: &Testbed, probes: Vec<(&Client, &str, Probe, bool)>) {
    let answered = bed.answered(&probes.iter().map(|(c, _, p, _)| (*c, p.clone())).collect::<Vec<_>>()).await;
    let wrong: Vec<String> = probes
        .iter()
        .zip(answered)
        .filter(|((_, _, _, expected), got)| expected != got)
        .map(|((_, what, _, expected), _)| {
            format!("{what}: expected {}", if *expected { "reached" } else { "not reached" })
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn the_reachability_matrix_holds_for_each_access_group_between_served_ports() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let reachability = household(
        &["02:00:00:00:00:21", "02:00:00:00:00:31"],
        &["02:00:00:00:00:32"],
        &["02:00:00:00:00:22", "02:00:00:00:00:33"],
        &[],
    );
    the_box(&bed, &core, reachability.clone()).await;
    let (two, three) = (bed.plug_switch(2).await, bed.plug_switch(3).await);
    // (client, its group, its address) on each side; the stranger is in no list, so in IoT.
    let mut port2 = Vec::new();
    for (name, n, group) in [("home2", 21, "home"), ("visitor2", 22, "visitors"), ("stranger2", 23, "iot")] {
        let client =
            bed.plug_client_into(&two, name, &format!("02:00:00:00:00:{n}"), &format!("{}/24", at(n)), LAN).await;
        port2.push((client, group, at(n)));
    }
    let mut port3 = Vec::new();
    for (name, n, group) in [("home3", 31, "home"), ("iot3", 32, "iot"), ("visitor3", 33, "visitors")] {
        let client =
            bed.plug_client_into(&three, name, &format!("02:00:00:00:00:{n}"), &format!("{}/24", at(n)), LAN).await;
        port3.push((client, group, at(n)));
    }
    let rules = |id: &str| reachability.groups.iter().find(|g| g.id == id).unwrap().clone();

    let mut probes = Vec::new();
    let mut names = Vec::new();
    let pairs = port2.iter().flat_map(|a| port3.iter().map(move |b| (a, b)));
    let pairs = pairs.clone().chain(pairs.map(|(a, b)| (b, a)));
    for ((a, a_group, _), (_, b_group, b_address)) in pairs {
        names.push(format!("{a_group} on one port to {b_group} on the other ({b_address})"));
        probes.push((a, tcp(format!("{b_address}:7")), rules(a_group).reaches.iter().any(|r| r == b_group)));
    }
    for (client, group, address) in port2.iter().chain(&port3) {
        let rules = rules(group);
        for (what, probe, expected) in [
            ("the internet", tcp(format!("{INTERNET}:7")), rules.internet),
            ("management over HTTP", tcp(format!("{LAN}:80")), rules.management),
            ("management over HTTPS", tcp(format!("{LAN}:443")), rules.management),
            ("DNS over TCP", tcp(format!("{LAN}:53")), true),
            ("DNS over UDP", Probe::Dns(LAN.into()), true),
        ] {
            names.push(format!("{group} ({address}) to {what}"));
            probes.push((client, probe, expected));
        }
    }

    let probes = probes.into_iter().zip(&names).map(|((c, p, e), name)| (c, name.as_str(), p, e)).collect();
    expect(&bed, probes).await;
}

#[tokio::test]
async fn management_dns_and_dhcp_are_never_reached_from_the_wan_side() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let wan = the_box(&bed, &core, household(&["02:00:00:00:00:01"], &[], &[], &[])).await;
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", &format!("{}/24", at(10)), LAN).await;
    bed.route_from_isp(LAN_PREFIX, &wan).await;
    let isp = bed.isp();

    let mut probes = vec![(&tablet, "the tablet to management".to_string(), tcp(format!("{LAN}:443")), true)];
    for address in [wan.as_str(), LAN] {
        for (what, probe) in [
            ("HTTP", tcp(format!("{address}:80"))),
            ("HTTPS", tcp(format!("{address}:443"))),
            ("DNS over TCP", tcp(format!("{address}:53"))),
            ("DNS over UDP", Probe::Dns(address.into())),
            ("DHCP", Probe::Udp(format!("{address}:67"))),
        ] {
            probes.push((&isp, format!("the WAN side to {what} at {address}"), probe, false));
        }
    }
    probes.push((&isp, "the WAN side to a device on the LAN".into(), tcp(format!("{}:7", at(10))), false));

    expect(&bed, probes.iter().map(|(c, n, p, e)| (*c, n.as_str(), p.clone(), *e)).collect()).await;
}

#[tokio::test]
async fn a_paused_device_reaches_nothing_dns_included_and_is_back_within_a_second_of_its_resume() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let (tablet_address, laptop_address) = ("02:00:00:00:00:01", "02:00:00:00:00:02");
    let both = [tablet_address, laptop_address];
    the_box(&bed, &core, household(&both, &[], &[], &[])).await;
    let tablet = bed.plug_client(2, "tablet", tablet_address, &format!("{}/24", at(10)), LAN).await;
    let laptop = bed.plug_client(3, "laptop", laptop_address, &format!("{}/24", at(11)), LAN).await;
    // The two know each other's hardware address, as devices that talked before would. Otherwise
    // what each asked over ARP during the pause, unanswered, is still being retried at the resume,
    // a second apart, and that wait would count against the second the resume has.
    bed.pin_neighbour(&tablet, &at(11), laptop_address).await;
    bed.pin_neighbour(&laptop, &at(10), tablet_address).await;
    let mut tablets_download = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    let mut laptops_download = bed.connect(&laptop, &format!("{INTERNET}:7")).await;
    assert!(tablets_download.exchange("before").await.is_ok());
    assert!(laptops_download.exchange("before").await.is_ok());

    core.apply_reachability(household(&both, &[], &[], &[tablet_address])).await.expect("the pause");

    assert_eq!(
        tablets_download.exchange("paused").await,
        Err("no answer within 2 s".into()),
        "an open connection is cut"
    );
    assert!(laptops_download.exchange("paused").await.is_ok(), "a group-mate's isn't");
    expect(
        &bed,
        vec![
            (&tablet, "the paused tablet to the internet", tcp(format!("{INTERNET}:7")), false),
            (&tablet, "the paused tablet to management", tcp(format!("{LAN}:443")), false),
            (&tablet, "the paused tablet to DNS over TCP", tcp(format!("{LAN}:53")), false),
            (&tablet, "the paused tablet to DNS over UDP", Probe::Dns(LAN.into()), false),
            (&tablet, "the paused tablet to the laptop", tcp(format!("{}:7", at(11))), false),
            (&laptop, "the laptop to the paused tablet", tcp(format!("{}:7", at(10))), false),
            (&laptop, "the laptop to the internet", tcp(format!("{INTERNET}:7")), true),
            (&laptop, "the laptop to management", tcp(format!("{LAN}:443")), true),
        ],
    )
    .await;

    let resuming = Instant::now();
    core.apply_reachability(household(&both, &[], &[], &[])).await.expect("the resume");
    let resumed_within = resuming.elapsed();
    let mut new_download = bed.connect(&tablet, &format!("{INTERNET}:7")).await;

    assert!(resumed_within < Duration::from_secs(1), "resumed within {resumed_within:?}");
    assert!(new_download.exchange("resumed").await.is_ok());
    expect(
        &bed,
        vec![
            (&tablet, "the resumed tablet to management", tcp(format!("{LAN}:443")), true),
            (&tablet, "the resumed tablet to DNS", Probe::Dns(LAN.into()), true),
            (&tablet, "the resumed tablet to the laptop", tcp(format!("{}:7", at(11))), true),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_device_moved_to_another_group_loses_only_the_access_its_new_group_denies() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let (tablet_address, laptop_address) = ("02:00:00:00:00:01", "02:00:00:00:00:02");
    the_box(&bed, &core, household(&[tablet_address, laptop_address], &[], &[], &[])).await;
    let tablet = bed.plug_client(2, "tablet", tablet_address, &format!("{}/24", at(10)), LAN).await;
    let laptop = bed.plug_client(3, "laptop", laptop_address, &format!("{}/24", at(11)), LAN).await;
    let mut tablets_download = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    assert!(tablets_download.exchange("before").await.is_ok());
    let mut laptops_download = bed.connect(&laptop, &format!("{INTERNET}:7")).await;
    let mut laptops_session = bed.connect(&laptop, &format!("{LAN}:443")).await;
    assert!(laptops_download.exchange("before").await.is_ok());
    assert_eq!(laptops_session.exchange("before").await, Ok("before".into()));

    core.apply_reachability(household(&[laptop_address], &[], &[tablet_address], &[])).await.expect("the move");

    assert!(tablets_download.exchange("after").await.is_ok(), "Visitors keep the internet");
    assert!(laptops_download.exchange("after").await.is_ok());
    assert_eq!(laptops_session.exchange("after").await, Ok("after".into()));
    expect(
        &bed,
        vec![
            (&tablet, "the tablet, now a visitor, to the internet", tcp(format!("{INTERNET}:7")), true),
            (&tablet, "the tablet, now a visitor, to management", tcp(format!("{LAN}:443")), false),
            (&tablet, "the tablet, now a visitor, to the laptop at home", tcp(format!("{}:7", at(11))), false),
            (&laptop, "the laptop at home to the tablet, now a visitor", tcp(format!("{}:7", at(10))), false),
            (&laptop, "the laptop to management", tcp(format!("{LAN}:443")), true),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_reapply_of_the_same_state_or_a_restart_of_the_hal_changes_nothing() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let (tablet_address, laptop_address) = ("02:00:00:00:00:01", "02:00:00:00:00:02");
    let state = household(&[tablet_address, laptop_address], &[], &[], &[tablet_address]);
    the_box(&bed, &core, state.clone()).await;
    let tablet = bed.plug_client(2, "tablet", tablet_address, &format!("{}/24", at(10)), LAN).await;
    let laptop = bed.plug_client(3, "laptop", laptop_address, &format!("{}/24", at(11)), LAN).await;
    let mut laptops_download = bed.connect(&laptop, &format!("{INTERNET}:7")).await;
    let mut laptops_session = bed.connect(&laptop, &format!("{LAN}:443")).await;
    assert!(laptops_download.exchange("first").await.is_ok());
    let networks = Networks {
        wan: Some(1),
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    };
    let still_paused = |when: &'static str| {
        vec![(&tablet, when, tcp(format!("{INTERNET}:7")), false), (&laptop, when, tcp(format!("{INTERNET}:7")), true)]
    };

    core.apply_reachability(state.clone()).await.unwrap();
    let after_a_reapply = (laptops_download.exchange("again").await.is_ok(), laptops_session.exchange("again").await);
    expect(&bed, still_paused("after a reapply")).await;
    // After a restart the HAL remembers nothing, and the core hands every area over again: the
    // networks area first, which leaves the firewall as it was.
    bed.restart_hal().await;
    core.connect().await.unwrap();
    core.apply_networks(networks).await.unwrap();
    expect(&bed, still_paused("after a restart, before the reachability area")).await;
    core.apply_reachability(state).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let after_a_restart = (laptops_download.exchange("still").await.is_ok(), laptops_session.exchange("still").await);

    assert_eq!(after_a_reapply, (true, Ok("again".into())));
    assert_eq!(after_a_restart, (true, Ok("still".into())));
    expect(&bed, still_paused("after a restart")).await;
}

/// The recovery's shape, as the core hands it while one device is alone with the box soon after it
/// booted: that device in a group of its own that reaches the management and nothing else, the rest
/// in Untrusted, where an address in no list lands too.
fn recovering(untrusted: &[&str], recovery: &[&str]) -> Reachability {
    let mut groups = vec![group("untrusted", untrusted, &[], true, false)];
    if !recovery.is_empty() {
        groups.push(group("recovery", recovery, &[], false, true));
    }
    Reachability {
        groups,
        default_group: "untrusted".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
    }
}

#[tokio::test]
async fn the_device_the_recovery_admits_reaches_the_management_and_nothing_else_until_it_is_handed_back() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let (alone, stranger_address) = ("02:00:00:00:00:01", "02:00:00:00:00:02");
    the_box(&bed, &core, recovering(&[stranger_address], &[alone])).await;
    let laptop = bed.plug_client(2, "laptop", alone, &format!("{}/24", at(10)), LAN).await;
    let stranger = bed.plug_client(3, "stranger", stranger_address, &format!("{}/24", at(11)), LAN).await;

    expect(
        &bed,
        vec![
            (&laptop, "the admitted laptop to management over HTTPS", tcp(format!("{LAN}:443")), true),
            (&laptop, "the admitted laptop to management over HTTP", tcp(format!("{LAN}:80")), true),
            (&laptop, "the admitted laptop to DNS", Probe::Dns(LAN.into()), true),
            (&laptop, "the admitted laptop to the internet", tcp(format!("{INTERNET}:7")), false),
            (&laptop, "the admitted laptop to the stranger", tcp(format!("{}:7", at(11))), false),
            (&stranger, "the stranger, in Untrusted, to management", tcp(format!("{LAN}:443")), false),
            (&stranger, "the stranger to the admitted laptop", tcp(format!("{}:7", at(10))), false),
        ],
    )
    .await;

    // The recovery closes (a second device was heard, or the ten minutes are up): the core hands
    // the laptop back to Untrusted.
    core.apply_reachability(recovering(&[alone, stranger_address], &[])).await.expect("the recovery closed");

    expect(
        &bed,
        vec![
            (&laptop, "the laptop, back in Untrusted, to management", tcp(format!("{LAN}:443")), false),
            (&laptop, "the laptop, back in Untrusted, to the internet", tcp(format!("{INTERNET}:7")), true),
        ],
    )
    .await;
}
