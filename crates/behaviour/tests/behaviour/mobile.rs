//! A phone plugged into the box that shares its mobile internet (#507): the home goes over to it and back,
//! what is open on the line it leaves goes on for as long as the core says and is ended then, a phone
//! nobody uses is left alone, and one that is on the home's own network too is told.

use std::time::{Duration, Instant};

use wrenway_behaviour::{Core, Flow, INTERNET, PHONE, PHONE_LEASES, Testbed, everyone_at_home};
use wrenway_hal::{Dhcp, GroupRateLimit, Hal, MOBILE_FROM, MobileConnection, Networks, RateLimits, Reachability};

use crate::networks::{LAN, lease_on, networks, no_lease_on};

const TABLET: &str = "02:00:00:00:00:01";
const PHONE_AT_HOME: &str = "02:00:00:00:00:02";

/// The box with its internet port on 1 and the LAN on the rest.
async fn the_box(bed: &Testbed) -> Core {
    bed.expects_a_phone().await;
    bed.internet_check_every(2, 1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(Some(1))).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    core
}

/// The phone, as the HAL told of it among the observations after the first `since`, once it is as `wanted`.
async fn phone_that(core: &Core, since: usize, wanted: impl Fn(&MobileConnection) -> bool) -> MobileConnection {
    let phone = |o: &wrenway_hal::Observation| {
        o.mobile.as_ref().and_then(|m| m.connections.iter().find(|c| wanted(c))).cloned()
    };
    let heard = core.heard(since, Duration::from_secs(20), |o| phone(o).is_some()).await;
    phone(&heard.expect("the HAL tells of the phone")).unwrap()
}

fn on(wan: u32, leaving: Option<u32>) -> Networks {
    Networks { leaving, ..networks(Some(wan)) }
}

/// The connection ends, rather than wait for an answer that never comes.
async fn ends(flow: &mut Flow) -> bool {
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        match flow.exchange("still there?").await {
            Err(why) if why != "no answer within 2 s" => return true,
            _ => {}
        }
    }
    false
}

#[tokio::test]
async fn the_home_goes_over_to_the_phone_and_back_and_what_it_leaves_behind_is_ended() {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, "192.168.37.10/24", LAN).await;
    let core = the_box(&bed).await;
    let wired = lease_on(&core, 1, 0).await;
    let internet = format!("{INTERNET}:7");
    let mut on_the_wire = bed.connect(&tablet, &internet).await;
    assert_eq!(on_the_wire.exchange("one").await, Ok(format!("one from {}", wired.address)));

    bed.plug_phone().await;
    let phone = phone_that(&core, 0, |_| true).await;
    let mobile = lease_on(&core, MOBILE_FROM, 0).await;
    assert_eq!((phone.number, phone.name.as_str(), phone.sharing), (MOBILE_FROM, PHONE, true));
    assert!(mobile.address.starts_with(PHONE_LEASES), "{mobile:?}");
    // Its internet is checked only once it is used: a check costs mobile data.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let has_internet = |o: &wrenway_hal::Observation| {
        o.upstream.as_ref().is_some_and(|u| u.port == MOBILE_FROM && u.lease.as_ref().is_some_and(|l| l.internet))
    };
    assert!(!core.heard_after(0).iter().any(has_internet), "nobody asked for the phone's internet to be checked");
    assert_eq!(on_the_wire.exchange("two").await, Ok(format!("two from {}", wired.address)), "nothing moves by itself");

    // The outage.
    bed.unplug_isp().await;
    no_lease_on(&core, 1, 0).await;
    core.apply_networks(on(MOBILE_FROM, None)).await.expect("the phone is the line in use");
    let mut on_the_phone = bed.connect(&tablet, &internet).await;
    assert_eq!(on_the_phone.exchange("three").await, Ok(format!("three from {}", mobile.address)));
    assert!(ends(&mut on_the_wire).await, "what was open on the wire is ended");
    core.heard(0, Duration::from_secs(10), has_internet).await.expect("the line in use is checked");

    // The wire is back: what is open on the phone goes on there meanwhile.
    let since = core.heard_so_far();
    bed.replug_isp(1).await;
    let wired = lease_on(&core, 1, since).await;
    core.apply_networks(on(1, Some(MOBILE_FROM))).await.expect("the wire is the line in use again");
    let mut back = bed.connect(&tablet, &internet).await;
    assert_eq!(back.exchange("four").await, Ok(format!("four from {}", wired.address)));
    assert_eq!(on_the_phone.exchange("five").await, Ok(format!("five from {}", mobile.address)));

    core.apply_networks(on(1, None)).await.expect("the phone is left");
    assert!(ends(&mut on_the_phone).await, "what was still open on the phone is ended");
    assert_eq!(back.exchange("six").await, Ok(format!("six from {}", wired.address)));

    let since = core.heard_so_far();
    bed.unplug_phone().await;
    no_lease_on(&core, MOBILE_FROM, since).await;
}

/// `line` gets there within 30 seconds, however slowly, on a flow with nothing else on its way.
async fn sent(flow: &mut Flow, line: &str) -> bool {
    let mut answer = flow.exchange(line).await;
    for _ in 0..15 {
        match answer {
            Err(why) if why == "no answer within 2 s" => answer = flow.exchange("").await,
            _ => return answer.is_ok(),
        }
    }
    false
}

/// A limit on uploads holds on what is still open on the phone while the home is back on the wire.
#[tokio::test]
async fn an_upload_limit_holds_on_the_phone_the_home_is_leaving_too() {
    // At 200 kbit/s, some 25 kB a second, it takes four.
    let video = "x".repeat(100_000);
    let limits = |upload_kbps| RateLimits {
        groups: vec![GroupRateLimit {
            id: "home".into(),
            devices: vec![TABLET.into()],
            download_kbps: None,
            upload_kbps,
        }],
    };
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_client(2, "tablet", TABLET, "192.168.37.10/24", LAN).await;
    let core = the_box(&bed).await;
    lease_on(&core, 1, 0).await;
    bed.plug_phone().await;
    let mobile = lease_on(&core, MOBILE_FROM, 0).await;
    core.apply_networks(on(MOBILE_FROM, None)).await.unwrap();
    let mut camera = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    let answer = Ok(format!("{video} from {}", mobile.address));
    assert!(camera.exchange(&video).await == answer, "without a limit it is there at once");
    let mut on_the_phone = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    assert_eq!(on_the_phone.exchange("one").await, Ok(format!("one from {}", mobile.address)));

    core.apply_networks(on(1, Some(MOBILE_FROM))).await.unwrap();
    assert!(camera.exchange(&video).await == answer, "and it goes on over the phone");
    core.apply_rate_limits(limits(Some(200))).await.expect("the rate limits area converges");

    assert_eq!(camera.exchange(&video).await.err().as_deref(), Some("no answer within 2 s"));
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(camera.exchange("more").await == answer, "it got there in its own time, over the phone");

    // At 2 Mbit/s, 250 kB a second, each megabyte takes four seconds by itself, and both together eight.
    core.apply_rate_limits(limits(Some(2000))).await.expect("the rate limits area converges");
    let megabyte = "x".repeat(1_000_000);
    let mut on_the_wire = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    let began = Instant::now();
    assert!(sent(&mut on_the_wire, &megabyte).await);
    assert!(began.elapsed() < Duration::from_secs(6), "over the wire alone: {:?}", began.elapsed());
    let mut on_the_wire = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    let began = Instant::now();
    let both = tokio::join!(sent(&mut on_the_phone, &megabyte), sent(&mut on_the_wire, &megabyte));
    assert_eq!(both, (true, true));
    assert!(began.elapsed() > Duration::from_secs(6), "over the phone and the wire at once: {:?}", began.elapsed());
    core.apply_networks(on(1, None)).await.expect("the phone is left, with no limits of its own");
}

#[tokio::test]
async fn a_phone_that_shares_the_homes_own_wifi_is_told_and_then_gets_no_internet_from_the_box() {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let phone = bed.plug_client(2, "phone", PHONE_AT_HOME, "192.168.37.20/24", LAN).await;
    let tablet = bed.plug_client(3, "tablet", TABLET, "192.168.37.10/24", LAN).await;
    let core = the_box(&bed).await;
    lease_on(&core, 1, 0).await;
    bed.plug_phone_that_is_at_home(&phone).await;
    lease_on(&core, MOBILE_FROM, 0).await;

    // It is tried, as another phone during an outage is.
    core.apply_networks(Networks { checked: vec![MOBILE_FROM], ..on(1, None) }).await.unwrap();
    let told = phone_that(&core, 0, |phone| phone.home_address.is_some()).await;
    assert_eq!(told.home_address.as_deref(), Some(PHONE_AT_HOME));

    // Tried no more, to tell what the phone gets from what the box has.
    core.apply_networks(on(1, None)).await.unwrap();
    let internet = format!("{INTERNET}:7");
    assert!(bed.connect(&phone, &internet).await.exchange("before").await.is_ok());
    let sharing = Reachability { sharing: vec![PHONE_AT_HOME.into()], ..everyone_at_home() };
    core.apply_reachability(sharing).await.expect("the reachability area converges");
    assert!(bed.connect(&phone, &internet).await.exchange("after").await.is_err(), "the phone gets none");
    assert!(bed.connect(&tablet, &internet).await.exchange("after").await.is_ok(), "the others do");
}
