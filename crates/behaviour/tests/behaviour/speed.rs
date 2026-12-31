//! The speed tests (#417), against `iperf3` between the same two ends: the box's own speed to the fake
//! internet, which stands in for the test server, and one direction at a time to an adopted OpenWrt,
//! whose driver starts the server on it. What each measures is within [`MARGIN`] of what `iperf3`
//! measures on the same line, held to a speed the computer the suite runs on keeps up with.

use std::time::{Duration, Instant};

use futures_util::StreamExt;
use wrenway_adoption::{Driver, Reach};
use wrenway_behaviour::{Core, Direction, OPENWRT_HARDWARE, Testbed, everyone_at_home};
use wrenway_hal::{Dhcp, Hal, Networks, SpeedPhase};

use crate::openwrt::{AT, PASSWORD, adopt_up_to_management, driver, infrastructure_address, plan_for, roles, the_box};

/// How far from `iperf3`'s number a measured one may be, as a share of it.
const MARGIN: f64 = 0.1;

fn agree(what: &str, measured: u64, iperf3: u64) {
    eprintln!("{what}: {:.1} Mbit/s, iperf3 {:.1}", measured as f64 / 1e6, iperf3 as f64 / 1e6);
    let off = (measured as f64 - iperf3 as f64).abs() / iperf3 as f64;
    assert!(off <= MARGIN, "{what}: {measured} bit/s measured, and iperf3 measures {iperf3}");
}

/// The box with port 1 as its WAN, over which it has the internet.
async fn a_box_online(bed: &Testbed, core: &Core) {
    bed.plug_isp(1).await;
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    core.heard(0, Duration::from_secs(20), |o| {
        o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.as_ref().is_some_and(|l| l.internet))
    })
    .await
    .expect("the internet on port 1");
}

fn wan_on_port_1() -> Networks {
    Networks {
        wan: Some(1),
        lan_address: "192.168.37.1".into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    }
}

/// What one direction to the node at `address` measured, in bits a second.
async fn to_the_node(core: &Core, address: &str, port: u16, upload: bool) -> u64 {
    let mut test = core.node_speed(address, port, upload).await.expect("it starts");
    while let Some(progress) = test.next().await {
        let progress = progress.expect("it measures");
        if progress.done {
            return progress.bits_per_second;
        }
    }
    panic!("the test ended without a result");
}

#[tokio::test]
async fn the_speed_to_the_internet_is_what_iperf3_measures_on_the_same_line() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(wan_on_port_1()).await.unwrap();
    a_box_online(&bed, &core).await;
    bed.line_carries(1, 80, 20).await;

    let mut test = core.internet_speed().await.expect("it starts");
    let mut measured = Vec::new();
    while let Some(progress) = test.next().await {
        let progress = progress.expect("it measures");
        if progress.done {
            measured.push(progress);
        }
    }

    let phases: Vec<SpeedPhase> = measured.iter().map(|m| m.phase).collect();
    assert_eq!(phases, [SpeedPhase::Delay, SpeedPhase::Download, SpeedPhase::Upload]);
    assert!(measured[0].delay_us.is_some_and(|us| (1..100_000).contains(&us)), "{:?}", measured[0]);
    let download = bed.throughput_of_the_box(Direction::Download).await;
    agree("download", measured[1].bits_per_second, download);
    let upload = bed.throughput_of_the_box(Direction::Upload).await;
    agree("upload", measured[2].bits_per_second, upload);
}

#[tokio::test]
async fn a_test_without_internet_says_so_and_one_nobody_listens_to_any_more_stops() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(wan_on_port_1()).await.unwrap();
    let why = match core.internet_speed().await {
        Err(why) => why,
        Ok(mut test) => test.next().await.expect("an answer").expect_err("no internet to measure"),
    };
    assert!(why.to_string().contains("no_internet: "), "{why}");

    a_box_online(&bed, &core).await;
    bed.line_carries(1, 80, 20).await;
    let mut test = core.internet_speed().await.expect("it starts");
    while !test
        .next()
        .await
        .expect("it goes on")
        .is_ok_and(|p| p.phase == SpeedPhase::Download && p.bits_per_second > 0)
    {}
    assert!(bed.speed_test_connections().await > 0, "it fills the line");

    drop(test);

    let deadline = Instant::now() + Duration::from_secs(5);
    while bed.speed_test_connections().await > 0 {
        assert!(Instant::now() < deadline, "it still fills the line 5 s after it was stopped");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The driver starts `iperf3` on an adopted OpenWrt for one direction at a time, and the box measures
/// against it at its address on the Infrastructure VLAN, through the guard its adoption put up.
#[tokio::test]
async fn an_adopted_openwrt_is_measured_in_each_direction_as_iperf3_measures_it() {
    let (bed, core) = the_box().await;
    let switch = bed.plug_openwrt_with_reader(2).await;
    assert_eq!(switch.hardware_address, OPENWRT_HARDWARE);
    let driver = driver(&switch, Duration::from_secs(120));
    let plan = plan_for(roles());
    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &plan).await;
    let address = infrastructure_address(&switch, Duration::from_secs(60)).await.expect("its lease");
    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.expect("saved");
    let reach = Reach { pin: Some(session.pinned().expect("its certificate, pinned")), ..Reach::direct(AT) };
    // Toward the node alone, so the two directions can't be mistaken for each other.
    bed.cable_carries(2, 80).await;

    let port = driver.serve_speed_test(&reach, PASSWORD).await.expect("it serves");
    let download = to_the_node(&core, &address, port, false).await;
    let port = driver.serve_speed_test(&reach, PASSWORD).await.expect("it serves again");
    let upload = to_the_node(&core, &address, port, true).await;

    driver.serve_speed_test(&reach, PASSWORD).await.expect("it serves iperf3 itself");
    // Its download is what the box sends it.
    let iperf3 = bed.iperf3_from_the_box(&address, Direction::Upload).await;
    agree("to the node", download, iperf3);
    assert!(upload > 2 * download, "from the node, which nothing holds back: {upload} bit/s, {download} to it");
}
