//! Rate limits: each throttled device is held to its own limit, in each direction, measured as real
//! TCP throughput to and from the fake internet; a device that isn't throttled is not limited; a new
//! limit holds at once; and lifting the limit, as a promotion out of Untrusted does, frees the device.
//!
//! A limit on uploads alone (#454) leaves downloads, traffic to other devices and other groups free, and
//! one on downloads alone (#472) uploads, traffic from other devices and other groups.
//!
//! Throughput on a shared computer varies, so the margins are wide: a throttled device is held under
//! its limit with room to spare, and a free one is many times faster than any limit here.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, Direction, Testbed, everyone_at_home};
use wrenway_hal::{Dhcp, GroupRateLimit, Hal, Networks, RateLimits};

use crate::group_subnets::{HOME, VISITORS, dhcp, in_subnet_of, networks, reachability};

/// The LAN the core picked: the appliance's own address on it.
const LAN: &str = "192.168.37.1";

/// Untrusted's limits here, in kilobits per second.
const DOWN: u32 = 4000;
const UP: u32 = 2000;

/// How far over its limit a throttled device may measure, as a share of the limit.
const OVER: f64 = 1.3;

/// How many times its limit a device that isn't throttled measures at least.
const FREE: u64 = 8;

/// Untrusted, throttling `devices` at `down` and `up` kbit/s.
fn untrusted(devices: &[&str], down: u32, up: u32) -> RateLimits {
    RateLimits {
        groups: vec![GroupRateLimit {
            id: "untrusted".into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
            download_kbps: Some(down),
            upload_kbps: Some(up),
        }],
    }
}

/// The box with the ISP on port 1 as the WAN, ports 2 and 3 served, everyone reaching the
/// internet, and `rate_limits` handed as the core hands it.
async fn the_box(bed: &Testbed, core: &Core, rate_limits: RateLimits) {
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
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_rate_limits(rate_limits).await.expect("the rate limits area converges");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
}

/// A client with `hardware_address` at `192.168.37.<host>` on `port`.
async fn plug(bed: &Testbed, port: u32, name: &str, hardware_address: &str, host: u8) -> Client {
    bed.plug_client(port, name, hardware_address, &format!("192.168.37.{host}/24"), LAN).await
}

fn held_to(measured: u64, limit: u32) -> bool {
    measured as f64 <= f64::from(limit) * OVER
}

fn free_of(measured: u64, limit: u32) -> bool {
    measured >= FREE * u64::from(limit)
}

#[tokio::test]
async fn each_throttled_device_is_held_to_its_own_limit_in_each_direction_and_the_others_are_not() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let (tablet, phone) = ("02:00:00:00:00:21", "02:00:00:00:00:22");
    the_box(&bed, &core, untrusted(&[tablet, phone], DOWN, UP)).await;
    let switch = bed.plug_switch(2).await;
    let tablet = bed.plug_client_into(&switch, "tablet", tablet, "192.168.37.21/24", LAN).await;
    let phone = bed.plug_client_into(&switch, "phone", phone, "192.168.37.22/24", LAN).await;
    let laptop = plug(&bed, 3, "laptop", "02:00:00:00:00:31", 31).await;

    let down = bed.throughput(&[&tablet, &phone, &laptop], Direction::Download).await;
    let up = bed.throughput(&[&tablet, &phone, &laptop], Direction::Upload).await;

    let measured = format!("down {down:?}, up {up:?} kbit/s for the tablet, the phone and the laptop");
    for (direction, measured_now, limit) in [("down", &down, DOWN), ("up", &up, UP)] {
        let [tablet, phone, laptop] = measured_now[..] else { unreachable!() };
        assert!(held_to(tablet, limit) && held_to(phone, limit), "{direction}: each is held to {limit}: {measured}");
        assert!(
            (tablet + phone) as f64 > f64::from(limit) * OVER,
            "{direction}: each has a limit of its own, not one shared: {measured}"
        );
        assert!(free_of(laptop, limit), "{direction}: the laptop isn't throttled: {measured}");
    }
}

#[tokio::test]
async fn a_new_limit_holds_at_once_and_lifting_it_frees_the_device() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let address = "02:00:00:00:00:21";
    the_box(&bed, &core, untrusted(&[address], DOWN, UP)).await;
    let tablet = plug(&bed, 2, "tablet", address, 21).await;
    let first = bed.throughput(&[&tablet], Direction::Download).await[0];

    core.apply_rate_limits(untrusted(&[address], DOWN / 4, UP / 4)).await.expect("the new limit");
    let slower = (
        bed.throughput(&[&tablet], Direction::Download).await[0],
        bed.throughput(&[&tablet], Direction::Upload).await[0],
    );
    // Promoted out of Untrusted: the group stays, without the device.
    core.apply_rate_limits(untrusted(&[], DOWN, UP)).await.expect("the promotion");
    let promoted = (
        bed.throughput(&[&tablet], Direction::Download).await[0],
        bed.throughput(&[&tablet], Direction::Upload).await[0],
    );

    assert!(held_to(first, DOWN), "{first} kbit/s down at first");
    assert!(held_to(slower.0, DOWN / 4) && held_to(slower.1, UP / 4), "{slower:?} kbit/s down and up at a quarter");
    assert!(free_of(promoted.0, DOWN) && free_of(promoted.1, UP), "{promoted:?} kbit/s down and up once promoted");
}

#[tokio::test]
async fn a_reapply_or_a_restart_of_the_hal_keeps_the_limit() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let address = "02:00:00:00:00:21";
    let limits = untrusted(&[address], DOWN, UP);
    the_box(&bed, &core, limits.clone()).await;
    let tablet = plug(&bed, 2, "tablet", address, 21).await;

    core.apply_rate_limits(limits.clone()).await.expect("the same limits again");
    let again = bed.throughput(&[&tablet], Direction::Upload).await[0];
    // After a restart the HAL remembers nothing, and the core hands every area over again.
    bed.restart_hal().await;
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
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_rate_limits(limits).await.expect("the limits after a restart");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let restarted = (
        bed.throughput(&[&tablet], Direction::Download).await[0],
        bed.throughput(&[&tablet], Direction::Upload).await[0],
    );

    assert!(held_to(again, UP), "{again} kbit/s up after a reapply");
    assert!(held_to(restarted.0, DOWN) && held_to(restarted.1, UP), "{restarted:?} kbit/s down and up after a restart");
}

const THERMOSTAT: &str = "02:00:00:00:00:21";
const CAMERA: &str = "02:00:00:00:00:22";
const LAPTOP: &str = "02:00:00:00:00:31";

/// Home's limits, with the thermostat and the camera in it.
fn home(download_kbps: Option<u32>, upload_kbps: Option<u32>) -> RateLimits {
    let devices = vec![THERMOSTAT.into(), CAMERA.into()];
    RateLimits { groups: vec![GroupRateLimit { id: "home".into(), devices, download_kbps, upload_kbps }] }
}

/// The box with a group subnet each for Home and Visitors and `rate_limits`; then the thermostat and the
/// camera, in Home behind one switch, and the laptop, in Visitors; and the laptop's address.
async fn two_groups(bed: &Testbed, core: &Core, rate_limits: RateLimits) -> ([Client; 3], String) {
    bed.plug_isp(1).await;
    core.connect().await.unwrap();
    core.apply_networks(networks()).await.unwrap();
    core.apply_reachability(reachability(&[THERMOSTAT, CAMERA], &[LAPTOP])).await.unwrap();
    core.apply_rate_limits(rate_limits).await.expect("the rate limits area converges");
    core.apply_dhcp(dhcp(&[THERMOSTAT, CAMERA], &[LAPTOP])).await.unwrap();
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
    let switch = bed.plug_switch(2).await;
    let thermostat = bed.plug_dhcp_client_into(&switch, "thermostat", THERMOSTAT).await;
    let camera = bed.plug_dhcp_client_into(&switch, "camera", CAMERA).await;
    let laptop = bed.plug_dhcp_client(3, "laptop", LAPTOP).await;
    for device in [&thermostat, &camera] {
        let address = bed.ask_for_address(device).await.expect("an address");
        assert!(in_subnet_of(&address, HOME), "{address}");
    }
    let laptops = bed.ask_for_address(&laptop).await.expect("an address");
    assert!(in_subnet_of(&laptops, VISITORS), "{laptops}");
    ([thermostat, camera, laptop], laptops)
}

/// So low that the acknowledgements of a transfer the other way would fill it, and slow that transfer.
const LOW: u32 = 500;

#[tokio::test]
async fn a_limit_on_uploads_alone_holds_each_device_changes_and_goes_and_limits_nothing_else() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let ([thermostat, camera, laptop], laptops) = two_groups(&bed, &core, home(None, Some(UP))).await;

    let up = bed.throughput(&[&thermostat, &camera, &laptop], Direction::Upload).await;
    core.apply_rate_limits(home(None, Some(LOW))).await.expect("the lower limit");
    let lower = bed.throughput(&[&thermostat, &camera], Direction::Upload).await;
    let down = bed.throughput(&[&thermostat, &laptop], Direction::Download).await;
    let local = bed.throughput_between(&thermostat, &laptop, &laptops, Direction::Upload).await;
    core.apply_rate_limits(RateLimits::default()).await.expect("no limit");
    let removed = bed.throughput(&[&thermostat], Direction::Upload).await[0];

    assert!(held_to(up[0], UP) && held_to(up[1], UP), "each is held to {UP} up: {up:?} kbit/s");
    assert!((up[0] + up[1]) as f64 > f64::from(UP) * OVER, "each has a limit of its own: {up:?} kbit/s");
    assert!(free_of(up[2], UP), "another group isn't limited: {up:?} kbit/s");
    assert!(held_to(lower[0], LOW) && held_to(lower[1], LOW), "each is held to {LOW} up: {lower:?} kbit/s");
    assert!(lower.iter().all(|kbps| *kbps > u64::from(LOW) / 2), "and gets about that much: {lower:?} kbit/s");
    assert!(down[0] * 5 >= down[1], "it downloads about as fast as one that isn't limited: {down:?} kbit/s");
    assert!(free_of(local, UP), "{local} kbit/s to another group's subnet, not limited");
    assert!(free_of(removed, UP), "{removed} kbit/s up once the limit is gone");
}

#[tokio::test]
async fn a_limit_on_downloads_alone_holds_each_device_changes_and_goes_and_limits_nothing_else() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let ([thermostat, camera, laptop], laptops) = two_groups(&bed, &core, home(Some(DOWN), None)).await;

    let down = bed.throughput(&[&thermostat, &camera, &laptop], Direction::Download).await;
    core.apply_rate_limits(home(Some(LOW), None)).await.expect("the lower limit");
    let lower = bed.throughput(&[&thermostat, &camera], Direction::Download).await;
    let up = bed.throughput(&[&thermostat, &laptop], Direction::Upload).await;
    let local = bed.throughput_between(&thermostat, &laptop, &laptops, Direction::Download).await;
    core.apply_rate_limits(RateLimits::default()).await.expect("no limit");
    let removed = bed.throughput(&[&thermostat], Direction::Download).await[0];

    assert!(held_to(down[0], DOWN) && held_to(down[1], DOWN), "each is held to {DOWN} down: {down:?} kbit/s");
    assert!((down[0] + down[1]) as f64 > f64::from(DOWN) * OVER, "each has a limit of its own: {down:?} kbit/s");
    assert!(free_of(down[2], DOWN), "another group isn't limited: {down:?} kbit/s");
    assert!(held_to(lower[0], LOW) && held_to(lower[1], LOW), "each is held to {LOW} down: {lower:?} kbit/s");
    assert!(lower.iter().all(|kbps| *kbps > u64::from(LOW) / 2), "and gets about that much: {lower:?} kbit/s");
    assert!(up[0] * 5 >= up[1], "it uploads about as fast as one that isn't limited: {up:?} kbit/s");
    assert!(free_of(local, DOWN), "{local} kbit/s from another group's subnet, not limited");
    assert!(free_of(removed, DOWN), "{removed} kbit/s down once the limit is gone");
}
