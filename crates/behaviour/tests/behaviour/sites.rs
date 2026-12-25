//! Which sites the devices use (#390): what each device of a group whose sites are counted carries with
//! each server on the internet, by the server's name. Each test moves a known number of bytes, by a name
//! the box can only have from the connection's opening or from the device's lookup.

use wrenway_behaviour::{Core, Direction, INTERNET, ISP_DNS, SPEED_SERVER, Testbed};
use wrenway_hal::{Hal, NameFilter, NameFilters, Reachability, ServerCounters};

use crate::counters::{HOME, LAPTOP, MOVED, TABLET, is_about, plug_laptop, plug_tablet, reachability, the_box};

/// The box, with the sites of `counting` counted, and `home` in Home. Answers once it counts.
async fn counts(core: &Core, home: &[&str], visitors: &[&str], counting: &[&str]) {
    let Reachability { mut groups, .. } = reachability(home, visitors);
    groups.iter_mut().for_each(|g| g.sites = counting.contains(&g.id.as_str()));
    core.apply_reachability(Reachability { groups, ..reachability(home, visitors) }).await.unwrap();
    assert_eq!(core.server_counters().await.unwrap(), [], "nothing yet");
}

/// What `hardware_address` sent to and received from `server` in Home.
fn of(counted: &[ServerCounters], hardware_address: &str, server: &str) -> (u64, u64) {
    let is_it = |c: &&ServerCounters| c.hardware_address == hardware_address && c.server == server && c.group == "home";
    counted.iter().find(is_it).map_or((0, 0), |c| (c.sent_bytes, c.received_bytes))
}

#[tokio::test]
async fn a_server_is_told_by_the_name_in_the_opening_or_the_lookup_and_only_in_a_group_that_counts() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let (tablet, laptop) = (plug_tablet(&bed).await, plug_laptop(&bed).await);
    counts(&core, &[TABLET], &[LAPTOP], &["home"]).await;

    bed.look_up(&tablet, HOME, SPEED_SERVER).await.unwrap();
    let down = bed.transfer(&tablet, Direction::Download, MOVED).await;
    bed.send_over_https(&tablet, "video.example.org", MOVED).await;
    bed.look_up(&laptop, "192.168.43.1", SPEED_SERVER).await.unwrap();
    bed.transfer(&laptop, Direction::Download, MOVED).await;

    let counted = core.server_counters().await.unwrap();
    let (looked_up_sent, looked_up) = of(&counted, TABLET, SPEED_SERVER);
    assert!(is_about(looked_up, down), "the tablet downloaded {down}: {counted:?}");
    assert!((1..MOVED / 20).contains(&looked_up_sent), "its acknowledgements: {counted:?}");
    let (opened_sent, opened) = of(&counted, TABLET, "video.example.org");
    assert!(is_about(opened_sent, MOVED) && is_about(opened, MOVED), "both ways: {counted:?}");
    assert_eq!(counted.len(), 2, "nothing of the laptop's, and nothing of the lookups: {counted:?}");

    let again = core.server_counters().await.unwrap();
    assert!(again.iter().all(|c| c.received_bytes < 1000), "told once: {again:?}");
}

#[tokio::test]
async fn a_name_looked_up_at_a_server_on_the_internet_is_known_too_and_a_server_nobody_named_goes_by_its_address() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let tablet = plug_tablet(&bed).await;
    counts(&core, &[TABLET], &[], &["home"]).await;

    let nameless = bed.transfer(&tablet, Direction::Download, MOVED).await;
    let counted = core.server_counters().await.unwrap();
    assert!(is_about(of(&counted, TABLET, INTERNET).1, nameless), "{counted:?}");

    bed.look_up(&tablet, ISP_DNS[0], SPEED_SERVER).await.unwrap();
    let named = bed.transfer(&tablet, Direction::Download, MOVED).await;
    let counted = core.server_counters().await.unwrap();
    assert!(is_about(of(&counted, TABLET, SPEED_SERVER).1, named), "{counted:?}");
}

#[tokio::test]
async fn a_filtered_groups_lookups_are_known_too_whichever_resolver_its_device_asks() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let tablet = plug_tablet(&bed).await;
    let filter = NameFilter { groups: vec!["home".into()], refused: "bad.example.com".into(), ..NameFilter::default() };
    core.apply_name_filters(NameFilters { filters: vec![filter] }).await.unwrap();
    counts(&core, &[TABLET], &[], &["home"]).await;

    for asked in [HOME, ISP_DNS[0]] {
        bed.look_up(&tablet, asked, SPEED_SERVER).await.unwrap();
        let down = bed.transfer(&tablet, Direction::Download, MOVED).await;
        let counted = core.server_counters().await.unwrap();
        assert!(is_about(of(&counted, TABLET, SPEED_SERVER).1, down), "asked {asked}: {counted:?}");
    }
}

#[tokio::test]
async fn what_a_device_carried_before_its_groups_sites_were_counted_or_once_they_arent_is_never_told() {
    let bed = Testbed::start().await;
    let core = the_box(&bed).await;
    let (tablet, laptop) = (plug_tablet(&bed).await, plug_laptop(&bed).await);
    bed.transfer(&tablet, Direction::Download, MOVED).await;

    counts(&core, &[TABLET, LAPTOP], &[], &["home"]).await;
    bed.look_up(&laptop, "192.168.43.1", SPEED_SERVER).await.unwrap();
    let down = bed.transfer(&laptop, Direction::Download, MOVED).await;
    let counted = core.server_counters().await.unwrap();
    assert!(is_about(of(&counted, LAPTOP, SPEED_SERVER).1, down), "{counted:?}");
    assert!(counted.iter().all(|c| c.hardware_address == LAPTOP), "the tablet's came before: {counted:?}");

    counts(&core, &[TABLET, LAPTOP], &[], &[]).await;
    bed.transfer(&tablet, Direction::Download, MOVED).await;
    assert_eq!(core.server_counters().await.unwrap(), []);
}
