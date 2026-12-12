//! Presence: which hardware addresses are on the LAN, as the box sees them. A client that talks to
//! the box is online, at the address it answered at, and a core that connects again hears so first;
//! one that leaves is offline within a minute; and a silent one that still answers the box stays
//! online.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, Testbed};
use wrenway_hal::{Dhcp, Hal, Observation, Presence};

use crate::networks::{LAN, networks};

const TABLET: &str = "02:00:00:00:00:01";

/// Shortened presence timings for the behaviour suite (2 s reachable, 3 s grace instead of the
/// production 10 s / 15 s): a departed device is probed, fails and clears grace within ~14 s.
const REACHABLE_MS: u32 = 2_000;
const GRACE_SECONDS: u64 = 3;
const OFFLINE_WITHIN: Duration = Duration::from_secs(20);

/// The box, converged, with a tablet at a fixed address on port 2 that has said nothing yet.
async fn the_box() -> (Testbed, Core, Client) {
    let bed = Testbed::start().await;
    bed.presence_timing(REACHABLE_MS, GRACE_SECONDS).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, "192.168.37.10/24", LAN).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(None)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    (bed, core, tablet)
}

fn presence(observation: &Observation, online: bool) -> bool {
    let tablet = match online {
        true => Presence::online(TABLET, Some("192.168.37.10".into())),
        false => Presence::offline(TABLET),
    };
    observation.presence == Some(tablet)
}

/// The tablet talks to the box, and the core hears it is online, at its fixed address.
async fn talks(bed: &Testbed, core: &Core, tablet: &Client) {
    let since = core.heard_so_far();
    assert!(bed.ping(tablet, LAN).await, "the box answers the tablet");
    core.heard(since, Duration::from_secs(15), |o| presence(o, true))
        .await
        .unwrap_or_else(|e| panic!("the core never heard the tablet is online: {e}"));
}

#[tokio::test]
async fn a_client_that_talks_to_the_box_is_online_at_its_address_and_a_core_that_connects_again_hears_so_first() {
    let (bed, core, tablet) = the_box().await;
    let before = core.heard(0, Duration::from_secs(3), |o| o.presence.is_some()).await;

    talks(&bed, &core, &tablet).await;
    let restarted = core.heard_so_far();
    bed.restart_hal().await;
    core.connect().await.unwrap();
    let again = core.heard(restarted, Duration::from_secs(15), |o| presence(o, true)).await;

    assert!(before.is_err(), "nothing is online before it talks: {before:?}");
    assert!(again.is_ok(), "after the HAL restarts: {again:?}");
}

#[tokio::test]
async fn a_client_that_leaves_is_offline_within_a_minute() {
    let (bed, core, tablet) = the_box().await;
    talks(&bed, &core, &tablet).await;

    let left = core.heard_so_far();
    bed.leave(&tablet).await;
    let offline = core.heard(left, OFFLINE_WITHIN, |o| presence(o, false)).await;

    assert!(offline.is_ok(), "the tablet left, and the core heard nothing within {OFFLINE_WITHIN:?}");
}

#[tokio::test]
async fn a_silent_client_that_still_answers_stays_online() {
    let (bed, core, tablet) = the_box().await;
    talks(&bed, &core, &tablet).await;

    // As long as a client that left may take to be offline, and a bit more, saying nothing.
    let silent = core.heard_so_far();
    let offline = core.heard(silent, OFFLINE_WITHIN + Duration::from_secs(4), |o| presence(o, false)).await;

    assert!(offline.is_err(), "the core heard the silent tablet went offline");
}
