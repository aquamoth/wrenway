//! Internet off: a group whose internet is off loses it at once, its open connections included,
//! and keeps everything else the reachability area gives it: the appliance's management, DNS and
//! DHCP, and its peers. It gets the internet back at its `until` by the HAL's own timer, with no
//! call from the core, or at once when the core takes it out of the area. A HAL restart turns
//! nobody's internet on.

use std::time::{Duration, Instant};

use wrenway_behaviour::{INTERNET, Probe, Testbed};
use wrenway_hal::{Dhcp, Hal, InternetOff, InternetOffGroup, Networks, Time};

use super::reachability::{LAN, at, expect, household, tcp, the_box};

const TABLET: &str = "02:00:00:00:00:01";
const LAPTOP: &str = "02:00:00:00:00:02";
const PHONE: &str = "02:00:00:00:00:03";
/// The tablet and laptop at home, the phone a visitor's.
fn at_home() -> wrenway_hal::Reachability {
    household(&[TABLET, LAPTOP], &[], &[PHONE], &[])
}

/// Home's internet off, until `until` or until the core says.
fn home_off(until: Option<jiff::Timestamp>) -> InternetOff {
    InternetOff { groups: vec![InternetOffGroup { id: "home".into(), until: until.map(Time) }] }
}

fn internet() -> Probe {
    tcp(format!("{INTERNET}:7"))
}

#[tokio::test]
async fn a_group_loses_the_internet_at_once_open_connections_included_and_keeps_the_box_and_its_peers() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, at_home()).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    assert!(bed.ask_for_address(&tablet).await.is_some(), "the tablet gets an address");
    let switch = bed.plug_switch(3).await;
    let laptop = bed.plug_client_into(&switch, "laptop", LAPTOP, &format!("{}/24", at(11)), LAN).await;
    let phone = bed.plug_client_into(&switch, "phone", PHONE, &format!("{}/24", at(12)), LAN).await;
    let mut tablets_download = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    let mut tablets_session = bed.connect(&tablet, &format!("{LAN}:443")).await;
    let mut phones_download = bed.connect(&phone, &format!("{INTERNET}:7")).await;
    assert_eq!(tablets_download.exchange("before").await.map(drop), Ok(()));
    assert_eq!(tablets_session.exchange("before").await, Ok("before".into()));
    assert_eq!(phones_download.exchange("before").await.map(drop), Ok(()));

    let turning_off = Instant::now();
    core.apply_internet_off(home_off(None)).await.expect("the internet off area converges");
    let off_within = turning_off.elapsed();

    assert!(off_within < Duration::from_secs(1), "off within {off_within:?}");
    assert_eq!(
        tablets_download.exchange("off").await,
        Err("no answer within 2 s".into()),
        "an open connection to the internet is cut"
    );
    assert_eq!(tablets_session.exchange("off").await, Ok("off".into()), "an open session with the box isn't");
    assert_eq!(phones_download.exchange("off").await.map(drop), Ok(()), "a visitor's internet stays");
    expect(
        &bed,
        vec![
            (&tablet, "the tablet to the internet", internet(), false),
            (&laptop, "the laptop to the internet", internet(), false),
            (&tablet, "the tablet to management", tcp(format!("{LAN}:443")), true),
            (&tablet, "the tablet to DNS over TCP", tcp(format!("{LAN}:53")), true),
            (&tablet, "the tablet to DNS over UDP", Probe::Dns(LAN.into()), true),
            (&tablet, "the tablet to the laptop, at home too", tcp(format!("{}:7", at(11))), true),
            (&phone, "the visitor's phone to the internet", internet(), true),
        ],
    )
    .await;
    assert!(bed.ask_for_address(&tablet).await.is_some(), "the tablet still gets an address");
}

#[tokio::test]
async fn the_internet_comes_back_at_its_time_with_no_call_from_the_core() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, at_home()).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;

    let handed = Instant::now();
    let until = jiff::Timestamp::now() + Duration::from_secs(3);
    core.apply_internet_off(home_off(Some(until))).await.expect("the internet off area converges");
    expect(&bed, vec![(&tablet, "the tablet before its time", internet(), false)]).await;
    tokio::time::sleep(Duration::from_secs(4).saturating_sub(handed.elapsed())).await;

    expect(&bed, vec![(&tablet, "the tablet within a second of its time", internet(), true)]).await;
}

#[tokio::test]
async fn a_time_that_has_passed_or_a_group_taken_out_turns_the_internet_on_at_once() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, at_home()).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;

    let passed = jiff::Timestamp::now() - Duration::from_secs(60);
    core.apply_internet_off(home_off(Some(passed))).await.unwrap();
    expect(&bed, vec![(&tablet, "the tablet, its time passed", internet(), true)]).await;

    core.apply_internet_off(home_off(None)).await.unwrap();
    expect(&bed, vec![(&tablet, "the tablet, off", internet(), false)]).await;
    let turning_on = Instant::now();
    core.apply_internet_off(InternetOff::default()).await.unwrap();
    let on_within = turning_on.elapsed();
    let mut new_download = bed.connect(&tablet, &format!("{INTERNET}:7")).await;

    assert!(on_within < Duration::from_secs(1), "on within {on_within:?}");
    assert_eq!(new_download.exchange("on").await.map(drop), Ok(()), "the tablet, taken out");
}

#[tokio::test]
async fn a_restart_of_the_hal_turns_nobodys_internet_on() {
    let bed = Testbed::start().await;
    let core = bed.core();
    the_box(&bed, &core, at_home()).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, &format!("{}/24", at(10)), LAN).await;
    let phone = bed.plug_client(3, "phone", PHONE, &format!("{}/24", at(12)), LAN).await;
    core.apply_internet_off(home_off(None)).await.unwrap();
    let still_off = |when: &'static str| vec![(&tablet, when, internet(), false), (&phone, when, internet(), true)];

    // After a restart the HAL remembers nothing, and the core hands every area over again, the
    // internet off area after the reachability area.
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
    core.apply_reachability(at_home()).await.unwrap();
    expect(&bed, still_off("after a restart, before the internet off area")).await;
    core.apply_internet_off(home_off(None)).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();

    expect(&bed, still_off("after a restart")).await;
}
