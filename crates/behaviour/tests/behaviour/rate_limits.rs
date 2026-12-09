//! Rate limits: each throttled device is held to its own limit, in each direction, measured as real
//! TCP throughput to and from the fake internet; a device that isn't throttled is not limited; a new
//! limit holds at once; and lifting the limit, as a promotion out of Untrusted does, frees the device.
//!
//! Throughput on a shared computer varies, so the margins are wide: a throttled device is held under
//! its limit with room to spare, and a free one is many times faster than any limit here.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, Direction, Testbed, everyone_at_home};
use wrenway_hal::{Dhcp, GroupRateLimit, Hal, Networks, RateLimits};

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
            download_kbps: down,
            upload_kbps: up,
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
