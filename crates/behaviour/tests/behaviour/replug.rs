//! A port's NIC unplugged and plugged in again, as a USB NIC: the kernel makes a new interface with
//! the same name, with nothing of the old one's. The port stays in the handshake while its NIC is
//! gone, and nothing about it is a drift then. Once it is back the box gives it its place in the
//! bridge, its black hole and its HTB again, and the HAL reports what it had to put back as one
//! `drift`.
//!
//! The suite's host kernel keeps a `netdev` chain hooked on an interface that goes away, where
//! trixie's 6.12 deletes it. So the served port's test restarts the HAL while the NIC is gone: the
//! HAL then loads its rules without the port's chains, and must put them back once the NIC is, on
//! any kernel.

use std::time::Duration;

use wrenway_behaviour::{Core, Direction, INTERNET, Testbed};
use wrenway_hal::{Dhcp, GroupRateLimit, Hal, Networks, RateLimits, Reachability};

use super::{
    drift::{SOON, answers_again, drift, within},
    reachability::{LAN, at, expect, household, tcp},
};

const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:66";

/// The tablet's limits, in kilobits per second.
const DOWN: u32 = 4000;
const UP: u32 = 2000;

/// How far over its limit the tablet may measure, as a share of the limit.
const OVER: f64 = 1.3;

/// Everyone at home, the phone black-holed, and the tablet throttled: the core's areas, handed over
/// on a box with the ISP on port 1 as the WAN and ports 2 and 3 served.
async fn hand_over(core: &Core) {
    let mut reachability: Reachability = household(&[TABLET, PHONE], &[], &[], &[]);
    reachability.black_hole = vec![PHONE.into()];
    let limits = RateLimits {
        groups: vec![GroupRateLimit {
            id: "untrusted".into(),
            devices: vec![TABLET.into()],
            download_kbps: Some(DOWN),
            upload_kbps: Some(UP),
        }],
    };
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
    core.apply_rate_limits(limits).await.expect("the rate limits converge");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
}

/// The box, reading back every [`SOON`] seconds, with the core's areas handed over and the WAN's
/// lease in.
async fn the_box(bed: &Testbed, core: &Core) {
    bed.read_back_every(SOON).await;
    bed.plug_isp(1).await;
    core.connect().await.unwrap();
    hand_over(core).await;
    wan_lease(core, 0).await;
}

/// Waits for the WAN's lease, with the internet check passed over it, after the first `since`
/// observations. A lease is reported as soon as networkd holds it, which may be before networkd has
/// put its routes in; the check passing says they are in, so a client's probe right after it
/// isn't racing networkd.
async fn wan_lease(core: &Core, since: usize) {
    core.heard(since, Duration::from_secs(30), |o| {
        o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.as_ref().is_some_and(|l| l.internet))
    })
    .await
    .expect("the WAN's lease, with the internet over it");
}

/// Whether nothing drifted in a few readbacks after the first `since` observations.
async fn quiet(core: &Core, since: usize) -> Result<(), String> {
    tokio::time::sleep(Duration::from_secs(3 * SOON)).await;
    match core.heard(since, Duration::ZERO, |o| o.drift.is_some()).await {
        Ok(heard) => Err(format!("{:?}", heard.drift)),
        Err(_) => Ok(()),
    }
}

fn held_to(measured: u64, limit: u32) -> bool {
    measured as f64 <= f64::from(limit) * OVER
}

#[tokio::test]
async fn a_served_port_whose_nic_comes_back_gets_its_bridge_and_black_hole_back_with_a_drift() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core).await;
    let switch = bed.plug_switch(2).await;
    let tablet = bed.plug_client_into(&switch, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;
    let phone = bed.plug_client_into(&switch, "phone", PHONE, &format!("{}/24", at(66)), LAN).await;
    assert!(answers_again(&bed, &tablet, LAN).await, "the tablet reaches the box");

    let gone = core.heard_so_far();
    bed.unplug_nic(2).await;
    let while_gone = quiet(&core, gone).await;
    // A restart while the NIC is gone: the HAL loads its rules without the port's chains.
    bed.restart_hal().await;
    let handshake = core.connect().await.expect("the HAL is back");
    hand_over(&core).await;
    let restarted = core.heard_so_far();
    let after_the_restart = quiet(&core, restarted).await;
    let since = core.heard_so_far();
    bed.plug_nic_back(2, &switch).await;
    let drift = drift(&core, since, "reachability", within(SOON)).await;

    assert!(while_gone.is_ok(), "no drift while the NIC is gone: {while_gone:?}");
    assert!(after_the_restart.is_ok(), "nor after a restart: {after_the_restart:?}");
    assert_eq!(handshake.ports, [1, 2, 3], "port 2 stays in the handshake");
    assert!(drift.repaired, "{drift:?}");
    assert!(answers_again(&bed, &tablet, LAN).await, "the tablet reaches the box: port 2 is in the bridge");
    assert!(!bed.answers_arp(&phone, LAN).await, "the black hole holds on port 2 again");
    expect(&bed, vec![(&tablet, "the tablet to the internet", tcp(format!("{INTERNET}:7")), true)]).await;
    let down = bed.throughput(&[&tablet], Direction::Download).await[0];
    assert!(held_to(down, DOWN), "{down} kbit/s down, held to {DOWN}");
}

#[tokio::test]
async fn the_wans_nic_back_gets_its_htb_and_its_lease_back_with_a_drift() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;

    let gone = core.heard_so_far();
    bed.unplug_nic(1).await;
    let while_gone = quiet(&core, gone).await;
    let since = core.heard_so_far();
    bed.plug_nic_back_to_isp(1).await;
    let drift = drift(&core, since, "rate_limits", within(SOON)).await;
    wan_lease(&core, since).await;

    assert!(while_gone.is_ok(), "no drift while the NIC is gone: {while_gone:?}");
    assert!(drift.repaired, "{drift:?}");
    expect(&bed, vec![(&tablet, "the tablet to the internet", tcp(format!("{INTERNET}:7")), true)]).await;
    let up = bed.throughput(&[&tablet], Direction::Upload).await[0];
    assert!(held_to(up, UP), "{up} kbit/s up, held to {UP}");
}
