//! Drift: someone changes the box behind the HAL's back, and the HAL puts it back as the core
//! handed it and reports one `drift` for the area. A hand edit of the firewall is put back at once,
//! whatever the HAL's period; the rest at the HAL's next readback, every 30 s. Most tests here have
//! the HAL read back every 2 s, so they don't wait 30 s each; the routing rule's waits out the real
//! period. Nothing drifts while nobody changes anything.
//!
//! Each test checks the drift's `area`, that it was `repaired`, and real traffic, never its
//! `detail`, which is the HAL's own words. What is done by hand is the testbed's Debian HAL part.

use std::time::{Duration, Instant};

use wrenway_behaviour::{Client, Core, Direction, INTERNET, ISP_DNS, Testbed, everyone_at_home};
use wrenway_hal::{Dhcp, Drift, GroupRateLimit, Hal, InternetOff, InternetOffGroup, Networks, RateLimits};

use super::{
    reachability::{LAN, at, expect, household, tcp},
    resolver::resolves_through,
};

/// How often the HAL reads back here, unless a test waits out the real period.
pub(super) const SOON: u64 = 2;

/// How long a drift the HAL reads back on its own takes at most to be put back and reported: its
/// period, then the convergence.
pub(super) fn within(period: u64) -> Duration {
    Duration::from_secs(period + 10)
}

/// A firewall edited by hand is put back at once: a second of quiet, then the convergence.
const AT_ONCE: Duration = Duration::from_secs(5);

const TABLET: &str = "02:00:00:00:00:01";
const LAPTOP: &str = "02:00:00:00:00:02";

/// The box with the ISP on port 1 as the WAN, ports 2 and 3 served, and `reachability` handed as
/// the core hands it, its HAL reading back every `period` seconds when given one.
async fn the_box(bed: &Testbed, core: &Core, period: Option<u64>, reachability: wrenway_hal::Reachability) {
    if let Some(seconds) = period {
        bed.read_back_every(seconds).await;
    }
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
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
}

/// The drift in `area` the core hears after the first `since` observations, within `within`.
pub(super) async fn drift(core: &Core, since: usize, area: &str, within: Duration) -> Drift {
    let heard = core
        .heard(since, within, |o| o.drift.as_ref().is_some_and(|d| d.area == area))
        .await
        .unwrap_or_else(|e| panic!("no drift in {area}: {e}"));
    heard.drift.unwrap()
}

/// Waits up to ten seconds for `client` to answer from `to` again.
pub(super) async fn answers_again(bed: &Testbed, client: &Client, to: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if bed.ping(client, to).await {
            return true;
        }
    }
    false
}

#[tokio::test]
async fn a_flushed_firewall_is_put_back_at_once_and_reported() {
    let bed = Testbed::start().await;
    let core = bed.core();
    // The HAL's own period: the firewall doesn't wait for it.
    the_box(&bed, &core, None, household(&[LAPTOP, TABLET], &[], &[], &[TABLET])).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;
    let laptop = bed.plug_client(3, "laptop", LAPTOP, &format!("{}/24", at(11)), LAN).await;

    let since = core.heard_so_far();
    bed.flush_firewall_by_hand().await;
    let drift = drift(&core, since, "reachability", AT_ONCE).await;

    assert!(drift.repaired, "{drift:?}");
    expect(
        &bed,
        vec![
            (&tablet, "the paused tablet to the internet", tcp(format!("{INTERNET}:7")), false),
            (&laptop, "the laptop to the internet, through NAT", tcp(format!("{INTERNET}:7")), true),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_group_whose_internet_was_turned_on_by_hand_loses_it_again_at_once() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, None, household(&[TABLET], &[], &[], &[])).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;
    core.apply_internet_off(InternetOff { groups: vec![InternetOffGroup { id: "home".into(), until: None }] })
        .await
        .unwrap();

    let since = core.heard_so_far();
    bed.internet_back_on_by_hand().await;
    let drift = drift(&core, since, "internet_off", AT_ONCE).await;

    assert!(drift.repaired, "{drift:?}");
    expect(&bed, vec![(&tablet, "the tablet to the internet", tcp(format!("{INTERNET}:7")), false)]).await;
}

#[tokio::test]
async fn a_routing_rule_added_by_hand_is_removed_within_the_hals_own_30_s() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, None, everyone_at_home()).await;
    let laptop = bed.plug_client(2, "laptop", LAPTOP, &format!("{}/24", at(11)), LAN).await;

    let since = core.heard_so_far();
    bed.black_hole_rule_by_hand().await;
    let drift = drift(&core, since, "networks", within(30)).await;

    assert!(drift.repaired, "{drift:?}");
    expect(&bed, vec![(&laptop, "the laptop to the internet", tcp(format!("{INTERNET}:7")), true)]).await;
}

#[tokio::test]
async fn nothing_drifts_untouched_and_a_networkd_file_put_there_by_hand_is_removed() {
    let bed = Testbed::start().await;
    let core = bed.core();
    // With its sites counted, for the rules that copy.
    let mut reachability = everyone_at_home();
    reachability.groups.iter_mut().for_each(|group| group.sites = true);
    the_box(&bed, &core, Some(SOON), reachability).await;
    let laptop = bed.plug_client(3, "laptop", LAPTOP, &format!("{}/24", at(11)), LAN).await;
    assert!(answers_again(&bed, &laptop, LAN).await, "the laptop reaches the box");

    // A few readbacks with nobody changing anything.
    let untouched = core.heard_so_far();
    tokio::time::sleep(Duration::from_secs(3 * SOON)).await;
    let quiet = core.heard(untouched, Duration::ZERO, |o| o.drift.is_some()).await;
    let since = core.heard_so_far();
    bed.port_out_of_the_bridge_by_hand(3).await;
    let drift = drift(&core, since, "networks", within(SOON)).await;

    assert!(quiet.is_err(), "no drift while nobody changed anything: {quiet:?}");
    assert!(drift.repaired, "{drift:?}");
    assert!(answers_again(&bed, &laptop, LAN).await, "the laptop reaches the box again");
}

#[tokio::test]
async fn a_dhcp_server_stopped_by_hand_is_started_again() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, Some(SOON), everyone_at_home()).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;

    let since = core.heard_so_far();
    bed.stop_dhcp_server_by_hand().await;
    let drift = drift(&core, since, "dhcp", within(SOON)).await;

    assert!(drift.repaired, "{drift:?}");
    assert!(bed.ask_for_address(&tablet).await.is_some(), "the tablet gets an address");
}

#[tokio::test]
async fn the_resolvers_forwarders_changed_by_hand_or_in_its_file_are_put_back() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, Some(SOON), everyone_at_home()).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;
    resolves_through(&bed, &tablet, 0).await;

    let since = core.heard_so_far();
    bed.forward_by_hand(ISP_DNS[1]).await;
    let by_hand = drift(&core, since, "standing", within(SOON)).await;
    resolves_through(&bed, &tablet, 0).await;
    let since = core.heard_so_far();
    bed.forward_in_resolver_file_by_hand(ISP_DNS[1]).await;
    let in_its_file = drift(&core, since, "standing", within(SOON)).await;
    resolves_through(&bed, &tablet, 0).await;

    assert!(by_hand.repaired && in_its_file.repaired, "{by_hand:?}, {in_its_file:?}");
}

#[tokio::test]
async fn rate_limits_deleted_by_hand_hold_again() {
    const DOWN: u32 = 4000;
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, Some(SOON), everyone_at_home()).await;
    let limits = RateLimits {
        groups: vec![GroupRateLimit {
            id: "untrusted".into(),
            devices: vec![TABLET.into()],
            download_kbps: Some(DOWN),
            upload_kbps: Some(DOWN),
        }],
    };
    core.apply_rate_limits(limits).await.expect("the rate limits converge");
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;

    let since = core.heard_so_far();
    bed.unshape_by_hand().await;
    let drift = drift(&core, since, "rate_limits", within(SOON)).await;
    let down = bed.throughput(&[&tablet], Direction::Download).await[0];

    assert!(drift.repaired, "{drift:?}");
    assert!(down as f64 <= f64::from(DOWN) * 1.3, "{down} kbit/s down, held to {DOWN} again");
}
