//! Name filters: a device in a filtered group is told there is no such name for each its filter refuses,
//! whichever address it asks and whether it is on the LAN untagged or on its group's VLAN, and it reaches no
//! resolver but the box's: not over TLS, nor at the filter's unreachable addresses. Everyone else is answered
//! as ever. A restart of the HAL, a crash of the resolver and a line that is down open nothing, and a filter
//! that can't be carried changes nothing.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, EXAMPLE_AT, INTERNET, ISP_DNS, Testbed};
use wrenway_hal::{GroupNetwork, Hal, NameFilter, NameFilters, NameInstead, Networks};

use crate::{
    group_subnets::{HOME, VISITORS, dhcp, networks, reachability},
    networks::LAN,
};

const TABLET: &str = "02:00:00:00:00:01";
const PHONE: &str = "02:00:00:00:00:02";
const LAPTOP: &str = "02:00:00:00:00:03";

fn all(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

/// A filter for `groups`, with a long list as a real one is.
fn filter(groups: &[&str]) -> NameFilters {
    let mut refused: Vec<String> = (0..20_000).map(|n| format!("site-{n}.example.net")).collect();
    refused.extend(all(&["bad.example.com", "github.com"]));
    refused.sort();
    NameFilters {
        filters: vec![NameFilter {
            groups: all(groups),
            refused: refused.join("\n"),
            allowed: all(&["ok.bad.example.com"]),
            instead: vec![NameInstead { names: all(&["search.example.com"]), by: "safe.example.com".into() }],
            unreachable: vec![],
        }],
    }
}

/// The box with the ISP on port 1, the tablet on port 2 in Home and the phone on port 3 a visitor's, each with
/// its address, and `filters` handed as the core hands them.
async fn the_box(networks: Networks, filters: NameFilters) -> (Testbed, Core, Client, Client) {
    let bed = Testbed::start().await;
    let core = online(&bed, networks, filters).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let phone = bed.plug_dhcp_client(3, "phone", PHONE).await;
    for client in [&tablet, &phone] {
        bed.ask_for_address(client).await.expect("an address");
    }
    (bed, core, tablet, phone)
}

/// The box with the ISP on port 1 and every area handed, once the WAN has its lease.
async fn online(bed: &Testbed, networks: Networks, filters: NameFilters) -> Core {
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    hand(&core, networks, filters).await;
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");
    core
}

/// Every area, in the order the core hands them.
async fn hand(core: &Core, networks: Networks, filters: NameFilters) {
    core.apply_networks(networks).await.unwrap();
    core.apply_name_filters(filters).await.expect("the name filters converge");
    core.apply_reachability(reachability(&[TABLET, LAPTOP], &[PHONE])).await.unwrap();
    core.apply_dhcp(dhcp(&[TABLET, LAPTOP], &[PHONE])).await.unwrap();
}

/// What a lookup is to come to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Is {
    /// There is no such name.
    Refused,
    /// This address.
    At(&'static str),
    /// Nobody answers.
    Unanswered,
}

/// Any name under `example.com`, answered as ever.
const EXAMPLE: Is = Is::At(EXAMPLE_AT[0]);

/// Looks each name up at the resolver named, all at once, and checks what each comes to.
async fn look_ups(bed: &Testbed, when: &str, expected: &[(&Client, &str, &str, Is)]) {
    let answers = expected.iter().map(|(client, at, name, _)| bed.look_up(client, at, name));
    let answers = futures_util::future::join_all(answers).await;
    let wrong: Vec<String> = expected
        .iter()
        .zip(answers)
        .filter(|((.., is), answer)| match is {
            Is::Refused => *answer != Err("NXDOMAIN".into()),
            Is::At(address) => *answer != Ok(vec![address.parse().unwrap()]),
            Is::Unanswered => !answer.as_ref().is_err_and(|why| why != "NXDOMAIN"),
        })
        .map(|((client, at, name, is), answer)| format!("{client:?} for {name} at {at}: {answer:?}, not {is:?}"))
        .collect();
    assert!(wrong.is_empty(), "{when}:\n{}", wrong.join("\n"));
}

/// Whether `client` talks with what is at the internet's `port`: a refusal is none.
async fn talks(bed: &Testbed, client: &Client, port: u16) -> bool {
    bed.connect(client, &format!("{INTERNET}:{port}")).await.exchange("hello").await.is_ok()
}

#[tokio::test]
async fn a_filtered_group_is_refused_its_names_whichever_resolver_it_asks_and_everyone_else_is_answered_as_ever() {
    let (bed, core, tablet, phone) = the_box(networks(), filter(&["home"])).await;

    let mut expected = vec![
        (&tablet, HOME, "site-19999.example.net", Is::Refused),
        (&tablet, HOME, "www.ok.bad.example.com", EXAMPLE),
        (&tablet, HOME, "router.home.arpa", Is::At(HOME)),
        (&tablet, HOME, "search.example.com", EXAMPLE),
        (&phone, INTERNET, "www.example.com", Is::Unanswered),
    ];
    // The box at each of its addresses, a DNS server of the ISP's, and an address where no resolver is.
    for at in [HOME, LAN, VISITORS, ISP_DNS[0], INTERNET] {
        expected.push((&tablet, at, "bad.example.com", Is::Refused));
        expected.push((&tablet, at, "www.bad.example.com", Is::Refused));
        expected.push((&tablet, at, "www.example.com", EXAMPLE));
    }
    for at in [VISITORS, LAN, ISP_DNS[0]] {
        expected.push((&phone, at, "bad.example.com", EXAMPLE));
    }
    look_ups(&bed, "with Home filtered", &expected).await;

    // Answered as another: the other is what is asked upstream.
    let asked = bed.asked_upstream().await;
    assert!(asked.contains(&"safe.example.com".to_string()), "{asked:?}");
    assert!(!asked.contains(&"search.example.com".to_string()), "{asked:?}");

    // What a VPN's plugin hands on from a device that asks through its tunnel is the box's own (#470).
    for tcp in [false, true] {
        let ask = async |at, name| bed.look_up_from_the_box(at, name, tcp).await;
        let ever = Ok(vec![EXAMPLE_AT[0].parse().unwrap()]);
        assert_eq!(ask(HOME, "bad.example.com").await, Err("NXDOMAIN".into()), "TCP: {tcp}");
        assert_eq!(ask(HOME, "www.example.com").await, ever, "TCP: {tcp}");
        assert_eq!(ask(VISITORS, "bad.example.com").await, ever, "TCP: {tcp}");
        assert_eq!(ask("127.0.0.1", "bad.example.com").await, ever, "the box's own, TCP: {tcp}");
    }

    // Chosen for the other group instead, and then for none.
    core.apply_name_filters(filter(&["visitors"])).await.unwrap();
    let bad =
        |tablets, phones| [(&tablet, HOME, "bad.example.com", tablets), (&phone, VISITORS, "bad.example.com", phones)];
    look_ups(&bed, "with Visitors filtered", &bad(EXAMPLE, Is::Refused)).await;
    core.apply_name_filters(NameFilters::default()).await.unwrap();
    look_ups(&bed, "with nobody filtered", &bad(EXAMPLE, EXAMPLE)).await;
}

#[tokio::test]
async fn two_filters_answer_each_of_their_groups_by_its_own() {
    let mut filters = filter(&["home"]);
    filters.filters.push(NameFilter {
        groups: all(&["visitors"]),
        refused: "example.com".into(),
        allowed: all(&["search.example.com"]),
        instead: vec![NameInstead { names: all(&["bad.example.com"]), by: "other.example.com".into() }],
        ..NameFilter::default()
    });
    let (bed, core, tablet, phone) = the_box(networks(), filters).await;

    let expected = [
        (&tablet, HOME, "bad.example.com", Is::Refused),
        (&tablet, HOME, "search.example.com", EXAMPLE),
        (&tablet, HOME, "www.example.com", EXAMPLE),
        (&phone, VISITORS, "bad.example.com", EXAMPLE),
        (&phone, VISITORS, "search.example.com", EXAMPLE),
        (&phone, VISITORS, "www.example.com", Is::Refused),
    ];
    look_ups(&bed, "each by its own", &expected).await;

    let asked = bed.asked_upstream().await;
    for name in ["safe.example.com", "other.example.com", "search.example.com"] {
        assert!(asked.contains(&name.to_string()), "{name}: {asked:?}");
    }
    assert!(!asked.contains(&"bad.example.com".to_string()), "{asked:?}");
    drop(core);
}

#[tokio::test]
async fn a_filtered_group_reaches_no_resolver_over_tls_nor_an_unreachable_address_open_connections_included() {
    let (bed, core, tablet, phone) = the_box(networks(), NameFilters::default()).await;
    let over_tls = async || (talks(&bed, &tablet, 853).await, talks(&bed, &phone, 853).await);
    let elsewhere = async || (talks(&bed, &tablet, 7).await, talks(&bed, &phone, 7).await);
    let mut open = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    assert_eq!(open.exchange("before").await.map(drop), Ok(()));
    assert_eq!((over_tls().await, elsewhere().await), ((true, true), (true, true)), "with no filter");

    core.apply_name_filters(filter(&["home"])).await.unwrap();
    assert_eq!((over_tls().await, elsewhere().await), ((false, true), (true, true)), "closed for Home alone");
    let mut there = filter(&["home"]);
    there.filters[0].unreachable = all(&[INTERNET]);
    core.apply_name_filters(there).await.unwrap();

    assert_eq!(elsewhere().await, (false, true));
    assert!(open.exchange("after").await.is_err(), "an open connection to it is cut");
}

#[tokio::test]
async fn a_filter_holds_on_the_groups_vlan_and_for_the_group_whose_subnet_is_the_lans() {
    // Home's subnet is the LAN's own, as on a router set up since #203.
    let mut networks = Networks { trunks: vec![3], ..networks() };
    networks.groups[0] = GroupNetwork { address: LAN.into(), ..networks.groups[0].clone() };
    let bed = Testbed::start().await;
    let core = online(&bed, networks, filter(&["home"])).await;
    let switch = bed.plug_vlan_switch(3, &[10, 20]).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let laptop = bed.plug_dhcp_client_on_vlan(&switch, "laptop", LAPTOP, 10).await;
    let phone = bed.plug_dhcp_client_on_vlan(&switch, "phone", PHONE, 20).await;
    for client in [&tablet, &laptop, &phone] {
        bed.ask_for_address(client).await.expect("an address");
    }

    let mut expected = vec![(&laptop, LAN, "router.home.arpa", Is::At(LAN))];
    for at in [LAN, ISP_DNS[0]] {
        expected.push((&tablet, at, "bad.example.com", Is::Refused));
        expected.push((&laptop, at, "bad.example.com", Is::Refused));
        expected.push((&laptop, at, "www.example.com", EXAMPLE));
        expected.push((&phone, at, "bad.example.com", EXAMPLE));
    }
    look_ups(&bed, "the tablet untagged, the laptop and the phone tagged", &expected).await;
    drop(core);
}

#[tokio::test]
async fn a_restart_of_the_hal_a_crash_of_the_resolver_and_a_line_that_is_down_open_nothing() {
    let (bed, core, tablet, phone) = the_box(networks(), filter(&["home"])).await;
    let holds = async |when: &str| {
        let bad = |at| (&tablet, at, "bad.example.com", Is::Refused);
        look_ups(&bed, when, &[bad(HOME), bad(ISP_DNS[0])]).await;
    };

    bed.restart_hal().await;
    core.connect().await.unwrap();
    holds("before the core hands anything").await;
    core.apply_networks(networks()).await.unwrap();
    holds("before the core hands the filters again").await;
    hand(&core, networks(), filter(&["home"])).await;
    holds("once it did").await;

    bed.crash_resolver().await;
    let answers = async || bed.look_up(&phone, VISITORS, "www.example.com").await.is_ok();
    for attempt in 0.. {
        if answers().await {
            break;
        }
        assert!(attempt < 50, "the resolver never came back");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    holds("after the resolver crashed").await;

    bed.unplug_isp().await;
    holds("with no internet").await;
}

#[tokio::test]
async fn a_filter_the_box_cant_carry_changes_nothing_and_the_others_are_answered_on() {
    let (bed, core, tablet, phone) = the_box(networks(), filter(&["home"])).await;
    let mut broken = filter(&["home", "visitors"]);
    broken.filters[0].allowed = all(&["example.com\" always_null"]);

    assert!(core.apply_name_filters(broken.clone()).await.is_err());

    let expected = [(&tablet, HOME, "bad.example.com", Is::Refused), (&phone, VISITORS, "bad.example.com", EXAMPLE)];
    look_ups(&bed, "the last one stands", &expected).await;

    // A HAL that is started again has it from the run before.
    bed.restart_hal().await;
    core.connect().await.unwrap();
    core.apply_networks(networks()).await.unwrap();
    assert!(core.apply_name_filters(broken).await.is_err());
    core.apply_reachability(reachability(&[TABLET, LAPTOP], &[PHONE])).await.unwrap();
    look_ups(&bed, "after the HAL started again", &expected).await;
}
