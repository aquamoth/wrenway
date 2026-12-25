//! Counters: each device's bytes to and from the internet, counted by its hardware address and the
//! access group its traffic passed as (#384). Each test moves a known number of bytes to or from the
//! fake internet over TCP, and checks what the HAL tells against it: at least that many, and little
//! more, for the headers. The transfer's own control connection and the acknowledgements count too,
//! so the other direction is small, never 0.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, Direction, Testbed};
use wrenway_hal::{AccessGroup, DeviceCounters, Dhcp, Hal, Reachability};

use crate::group_subnets::networks;

/// The box's address in Home's subnet and in Visitors'.
pub(crate) const HOME: &str = "192.168.42.1";
const VISITORS: &str = "192.168.43.1";

pub(crate) const TABLET: &str = "02:00:00:00:00:01";
pub(crate) const LAPTOP: &str = "02:00:00:00:00:02";
/// In no list: the default group's.
const STRANGER: &str = "02:00:00:00:00:09";

/// How much each transfer moves.
pub(crate) const MOVED: u64 = 20_000_000;

/// Home, which reaches Visitors, and Visitors, the default group; both have the internet.
pub(crate) fn reachability(home: &[&str], visitors: &[&str]) -> Reachability {
    let group = |id: &str, devices: &[&str], reaches: &[&str]| AccessGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
        reaches: reaches.iter().map(|r| r.to_string()).collect(),
        internet: true,
        management: true,
        captive: false,
        sites: false,
    };
    Reachability {
        groups: vec![group("home", home, &["home", "visitors"]), group("visitors", visitors, &[])],
        default_group: "visitors".into(),
        ..Reachability::default()
    }
}

/// The box with the ISP on port 1 as the WAN, ports 2 and 3 served, the tablet in Home and the
/// laptop in Visitors.
pub(crate) async fn the_box(bed: &Testbed) -> Core {
    let core = bed.core();
    bed.plug_isp(1).await;
    core.connect().await.unwrap();
    hand_every_area(&core).await;
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
    core
}

async fn hand_every_area(core: &Core) {
    core.apply_networks(networks()).await.unwrap();
    core.apply_reachability(reachability(&[TABLET], &[LAPTOP])).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
}

pub(crate) async fn plug_tablet(bed: &Testbed) -> Client {
    bed.plug_client(2, "tablet", TABLET, "192.168.42.10/24", HOME).await
}

pub(crate) async fn plug_laptop(bed: &Testbed) -> Client {
    bed.plug_client(3, "laptop", LAPTOP, "192.168.43.10/24", VISITORS).await
}

/// What `hardware_address` sent and received in `group`; nothing when it isn't there.
fn of(counted: &[DeviceCounters], hardware_address: &str, group: &str) -> (u64, u64) {
    let device = counted.iter().find(|c| c.hardware_address == hardware_address && c.group == group);
    device.map_or((0, 0), |c| (c.sent_bytes, c.received_bytes))
}

/// Whether `counted` is `moved` bytes with their headers: IP and TCP add under 4 % to a full packet.
pub(crate) fn is_about(counted: u64, moved: u64) -> bool {
    (moved..=moved + moved / 20).contains(&counted)
}

#[tokio::test]
async fn each_devices_bytes_to_and_from_the_internet_are_counted_in_its_own_group() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let (tablet, laptop) = (plug_tablet(&bed).await, plug_laptop(&bed).await);
    assert_eq!(core.device_counters().await.unwrap(), [], "nobody has used the internet yet");

    let down = bed.transfer(&tablet, Direction::Download, MOVED).await;
    let up = bed.transfer(&laptop, Direction::Upload, MOVED).await;

    let counted = core.device_counters().await.unwrap();
    let (tablet_sent, tablet_received) = of(&counted, TABLET, "home");
    let (laptop_sent, laptop_received) = of(&counted, LAPTOP, "visitors");
    assert!(is_about(tablet_received, down), "the tablet downloaded {down}: {counted:?}");
    assert!(is_about(laptop_sent, up), "the laptop uploaded {up}: {counted:?}");
    assert!((1..MOVED / 20).contains(&tablet_sent), "the tablet's acknowledgements: {counted:?}");
    assert!((1..MOVED / 20).contains(&laptop_received), "the laptop's acknowledgements: {counted:?}");
    assert_eq!(counted.len(), 2, "{counted:?}");
}

#[tokio::test]
async fn what_the_box_answers_itself_and_what_passes_between_groups_is_not_counted() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let (tablet, _laptop) = (plug_tablet(&bed).await, plug_laptop(&bed).await);

    assert!(bed.ping(&tablet, HOME).await, "the box");
    assert!(bed.ping(&tablet, "192.168.43.10").await, "the laptop, routed from Home's subnet to Visitors'");

    assert_eq!(core.device_counters().await.unwrap(), []);
}

#[tokio::test]
async fn a_device_in_no_list_is_counted_in_the_default_group() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let stranger = bed.plug_client(3, "stranger", STRANGER, "192.168.43.19/24", VISITORS).await;

    let down = bed.transfer(&stranger, Direction::Download, MOVED).await;

    let counted = core.device_counters().await.unwrap();
    assert!(is_about(of(&counted, STRANGER, "visitors").1, down), "{down}: {counted:?}");
}

#[tokio::test]
async fn a_device_that_moves_counts_in_its_new_group_and_keeps_what_it_used_in_the_old() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let tablet = plug_tablet(&bed).await;
    bed.transfer(&tablet, Direction::Download, MOVED).await;
    let before = of(&core.device_counters().await.unwrap(), TABLET, "home");

    core.apply_reachability(reachability(&[], &[LAPTOP, TABLET])).await.unwrap();
    let down = bed.transfer(&tablet, Direction::Download, MOVED).await;

    let counted = core.device_counters().await.unwrap();
    assert_eq!(of(&counted, TABLET, "home"), before, "{counted:?}");
    assert!(is_about(of(&counted, TABLET, "visitors").1, down), "{down}: {counted:?}");
}

#[tokio::test]
async fn the_counts_outlive_new_rules_and_a_restart_of_the_hal_and_are_no_drift() {
    let bed = Testbed::start().await;
    bed.read_back_every(2).await;
    let core = the_box(&bed).await;
    let tablet = plug_tablet(&bed).await;
    bed.transfer(&tablet, Direction::Download, MOVED).await;
    let before = core.device_counters().await.unwrap();
    assert!(of(&before, TABLET, "home").1 >= MOVED, "{before:?}");

    // Another group's rules load every rule again.
    let mut changed = reachability(&[TABLET], &[LAPTOP]);
    changed.groups[1].management = false;
    core.apply_reachability(changed).await.unwrap();
    assert_eq!(core.device_counters().await.unwrap(), before, "after new rules");

    let seen = core.heard_after(0).len();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let drifts: Vec<_> = core.heard_after(seen).into_iter().filter(|o| o.drift.is_some()).collect();
    assert!(drifts.is_empty(), "{drifts:?}");

    bed.restart_hal().await;
    let core = bed.core();
    core.connect().await.unwrap();
    assert!(core.device_counters().await.is_err(), "before the groups are handed");
    hand_every_area(&core).await;
    assert_eq!(core.device_counters().await.unwrap(), before, "after the HAL's restart");
}
