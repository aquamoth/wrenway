//! A chain of OpenWrt switches (#221), proven in the lab: two OpenWrt 25.12 switch builds at their
//! first-boot settings, the first's `lan4` cabled to the box's trunk port 2, the second's `lan4` to
//! the first's `lan2`, a laptop in Home on the first's `lan1` and a desktop in Visitors on the
//! second's `lan1`. The suite plays the core: it locates each by the core's bursts, sent from the
//! box, reading every switch's ports' sent-packet counters with the core's own OpenWrt driver and
//! telling where a burst stood out with the core's own reckoning; and it adopts the switches with
//! that driver, out of band, step by step in the core's order.
//!
//! Before anything is adopted, the bursts place each as cabled: the second switch and the desktop
//! behind the first's `lan2`, the laptop on its `lan1`, the desktop on the second's `lan1`. Adopted
//! nearest the router first, the map stays so after each adoption, the second is still reached at
//! its first-boot address through the box's relay, its management then takes its lease on the
//! Infrastructure VLAN through the first's trunk, and each client stays served from its group's
//! subnet. Adopted the other way round, the second's management never reaches the box: the first,
//! at its first-boot settings, carries its LAN's VLAN alone, and drops the Infrastructure VLAN's
//! frames. That is why the core adopts a chain nearest the router first.

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use wrenway_adoption::{Credentials, Driver, PortRole, Reach, Watch, http::Connector};
use wrenway_behaviour::{OPENWRT_HARDWARE, OPENWRT_UPLINK, OpenWrtSwitch, Testbed};
use wrenway_core::locating::{self, Counters, StoodOut};
use wrenway_hal::{Hal, varlink::Endpoint};

use crate::{
    group_subnets::{HOME, VISITORS, in_subnet_of},
    openwrt::{
        AT, INFRASTRUCTURE, PASSWORD, a_box, adopt_up_to_management, driver, factory_creds, infrastructure_address,
        plan_for,
    },
};

/// The second switch's bridge.
const SECOND: &str = "02:00:00:00:00:41";
/// A laptop in Home, on the first switch's `lan1`.
const LAPTOP: &str = "02:00:00:00:00:01";
/// A desktop in Visitors, on the second switch's `lan1`.
const DESKTOP: &str = "02:00:00:00:00:02";
/// OpenWrt's first-boot address, both switches' until adopted.
const FACTORY: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);
/// Long enough for every adoption here: none is undone.
const ROLLBACK: Duration = Duration::from_secs(300);

/// The chain, each client with its address.
struct Chain {
    bed: Testbed,
    core: wrenway_behaviour::Core,
    first: OpenWrtSwitch,
    second: OpenWrtSwitch,
    laptop: (wrenway_behaviour::Client, String),
    desktop: (wrenway_behaviour::Client, String),
}

/// The box, the two switches at their first-boot settings, chained, and a client on each, served
/// from its group's subnet.
async fn a_chain() -> Chain {
    let (bed, core) = a_box(&[LAPTOP], &[DESKTOP], &[OPENWRT_HARDWARE, SECOND]).await;
    let first = bed.plug_openwrt(2).await;
    let second = bed.plug_openwrt_behind(&first, 2, SECOND).await;
    let laptop = bed.plug_dhcp_client_into_openwrt(&first, 1, "laptop", LAPTOP).await;
    let desktop = bed.plug_dhcp_client_into_openwrt(&second, 1, "desktop", DESKTOP).await;
    let laptops = bed.ask_for_address(&laptop).await.expect("the laptop's address");
    assert!(in_subnet_of(&laptops, HOME), "{laptops}: in Home's subnet");
    let desktops = bed.ask_for_address(&desktop).await.expect("the desktop's address");
    assert!(in_subnet_of(&desktops, VISITORS), "{desktops}: in Visitors' subnet");
    Chain { bed, core, first, second, laptop: (laptop, laptops), desktop: (desktop, desktops) }
}

/// What a burst is sent toward: a switch at its first-boot address, through the box's relay to it,
/// or an address, with datagrams from the box.
enum Toward<'a> {
    Relayed(&'a OpenWrtSwitch),
    Address(&'a str),
}

impl Chain {
    /// A watch on `switch`'s ports' counters, signed in out of band (`None` for factory settings,
    /// `Some(password)` after adoption).
    async fn watch(&self, switch: &OpenWrtSwitch, password: Option<&str>) -> Box<dyn Watch> {
        let driver = driver(switch, ROLLBACK);
        let creds = Credentials {
            trusted: true,
            at_factory: password.is_none(),
            admin_password: password.map(Into::into),
            ..Credentials::default()
        };
        driver
            .watch(&Reach::direct(AT), &creds)
            .await
            .unwrap_or_else(|e| panic!("its counters: {e:?}"))
            .expect("OpenWrt watches counters")
    }

    /// `switch` at its first-boot address, through the relay the box opens to it alone, once the
    /// probe found it there, as the core finds it.
    async fn relayed(&self, switch: &OpenWrtSwitch) -> Reach {
        let answers = self.core.probe_factory(FACTORY.to_string()).await.expect("the probe");
        assert!(
            answers.iter().any(|a| a.hardware_address.eq_ignore_ascii_case(&switch.hardware_address)),
            "{} answers at its first-boot address: {answers:?}",
            switch.hardware_address
        );
        let relay =
            self.core.relay(switch.hardware_address.clone(), FACTORY.to_string(), 443).await.expect("a relay to it");
        let endpoint: Endpoint = self.core.relay_endpoint(&relay).expect("the relay's socket");
        Reach { at: FACTORY, connector: Connector::relayed(FACTORY, endpoint), pin: None }
    }

    /// Where a burst toward `toward` stood out on each watched switch, as the core's locating sends
    /// it and reckons it: every switch's counters read before, after it, and after as long again
    /// with nothing sent; each switch's uplink, its `lan4`, left out.
    async fn burst(&self, watched: &mut [&mut Box<dyn Watch>], toward: Toward<'_>) -> Vec<StoodOut> {
        let before = read_all(watched).await;
        let started = tokio::time::Instant::now();
        match toward {
            Toward::Relayed(switch) => driver(switch, ROLLBACK).burst(&self.relayed(switch).await).await,
            Toward::Address(address) => self.bed.burst_from_the_box(address, locating::POKES).await,
        }
        let took = started.elapsed().max(Duration::from_millis(100));
        let after = read_all(watched).await;
        tokio::time::sleep(took).await;
        let quiet = read_all(watched).await;
        (0..watched.len()).map(|i| locating::located(&before[i], &after[i], &quiet[i], Some(OPENWRT_UPLINK))).collect()
    }
}

async fn read_all(watched: &mut [&mut Box<dyn Watch>]) -> Vec<Counters> {
    let mut all = Vec::new();
    for watch in watched.iter_mut() {
        all.push(watch.counters().await.unwrap_or_else(|e| panic!("its counters: {e:?}")));
    }
    all
}

/// The first switch's ports once it is adopted: its clients' ports untagged, its `lan2` a trunk to
/// the second, and its uplink a trunk.
fn first_roles() -> BTreeMap<u32, PortRole> {
    BTreeMap::from([
        (1, PortRole::Untagged),
        (2, PortRole::Trunk),
        (3, PortRole::Untagged),
        (OPENWRT_UPLINK, PortRole::Trunk),
    ])
}

/// The second switch's ports once it is adopted: its clients' ports untagged, its uplink a trunk.
fn second_roles() -> BTreeMap<u32, PortRole> {
    BTreeMap::from([
        (1, PortRole::Untagged),
        (2, PortRole::Untagged),
        (3, PortRole::Untagged),
        (OPENWRT_UPLINK, PortRole::Trunk),
    ])
}

#[tokio::test]
async fn a_chain_of_fresh_openwrt_switches_is_located_as_cabled_and_adopted_nearest_the_router_first() {
    let chain = a_chain().await;
    let (first, second) = (&chain.first, &chain.second);
    let (laptops, desktops) = (chain.laptop.1.clone(), chain.desktop.1.clone());

    // Before anything is adopted: each switch read out of band with its first-boot password, none.
    let (mut one, mut two) = (chain.watch(first, None).await, chain.watch(second, None).await);
    let toward_second = chain.burst(&mut [&mut one, &mut two], Toward::Relayed(second)).await;
    assert_eq!(toward_second[0], StoodOut::Port(2), "the second switch behind the first's lan2");
    let toward_laptop = chain.burst(&mut [&mut one, &mut two], Toward::Address(&laptops)).await;
    assert_eq!(toward_laptop, [StoodOut::Port(1), StoodOut::Nothing], "the laptop on the first's lan1");
    let toward_desktop = chain.burst(&mut [&mut one, &mut two], Toward::Address(&desktops)).await;
    assert_eq!(toward_desktop, [StoodOut::Port(2), StoodOut::Port(1)], "the desktop on the second's lan1");

    // The first, nearest the router.
    let first_plan = plan_for(first_roles());
    let mut session = driver(first, ROLLBACK).session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &first_plan).await;
    let firsts = infrastructure_address(first, Duration::from_secs(60)).await.expect("the first's lease");
    assert!(in_subnet_of(&firsts, INFRASTRUCTURE), "{firsts}: in the Infrastructure subnet");
    session.run_step("save", &first_plan, AT).await.expect("the first saved");

    // The second, still at its first-boot settings, is reached through the first's trunk, untagged,
    // at its first-boot address through the box's relay, and still located behind the first's lan2.
    let survey = driver(second, ROLLBACK)
        .read(&chain.relayed(second).await, &factory_creds())
        .await
        .survey
        .expect("its ubus through the relay");
    assert_eq!(survey.fresh, Ok(()), "the second at its first-boot settings");
    let mut one = chain.watch(first, Some(PASSWORD)).await;
    let toward_second = chain.burst(&mut [&mut one, &mut two], Toward::Relayed(second)).await;
    assert_eq!(toward_second[0], StoodOut::Port(2), "the second still behind the first's lan2");
    let toward_desktop = chain.burst(&mut [&mut one, &mut two], Toward::Address(&desktops)).await;
    assert_eq!(toward_desktop, [StoodOut::Port(2), StoodOut::Port(1)], "the desktop still on the second's lan1");
    let toward_laptop = chain.burst(&mut [&mut one, &mut two], Toward::Address(&laptops)).await;
    assert_eq!(toward_laptop, [StoodOut::Port(1), StoodOut::Nothing], "the laptop still on the first's lan1");
    for (client, subnet) in [(&chain.laptop.0, HOME), (&chain.desktop.0, VISITORS)] {
        let address = chain.bed.ask_for_address(client).await.expect("an address again");
        assert!(in_subnet_of(&address, subnet), "{address}: still served from its group's subnet");
    }

    // Then the second: its management takes its lease on the Infrastructure VLAN, tagged through the
    // first's trunk.
    let second_plan = plan_for(second_roles());
    let mut session = driver(second, ROLLBACK).session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &second_plan).await;
    let seconds = infrastructure_address(second, Duration::from_secs(60))
        .await
        .expect("the second's lease on the Infrastructure VLAN, through the first's trunk");
    assert!(in_subnet_of(&seconds, INFRASTRUCTURE), "{seconds}: in the Infrastructure subnet");
    session.run_step("save", &second_plan, AT).await.expect("the second saved");

    // Both adopted: the map stays as cabled, now with the second at its lease, and each client is
    // served from its group's subnet.
    let mut two = chain.watch(second, Some(PASSWORD)).await;
    let toward_second = chain.burst(&mut [&mut one, &mut two], Toward::Address(&seconds)).await;
    assert_eq!(toward_second[0], StoodOut::Port(2), "the second, at its lease, behind the first's lan2");
    let toward_desktop = chain.burst(&mut [&mut one, &mut two], Toward::Address(&desktops)).await;
    assert_eq!(toward_desktop, [StoodOut::Port(2), StoodOut::Port(1)], "the desktop on the second's lan1");
    let toward_laptop = chain.burst(&mut [&mut one, &mut two], Toward::Address(&laptops)).await;
    assert_eq!(toward_laptop, [StoodOut::Port(1), StoodOut::Nothing], "the laptop on the first's lan1");
    for (client, subnet) in [(&chain.laptop.0, HOME), (&chain.desktop.0, VISITORS)] {
        let address = chain.bed.ask_for_address(client).await.expect("an address again");
        assert!(in_subnet_of(&address, subnet), "{address}: served from its group's subnet");
    }
}

#[tokio::test]
async fn adopted_farthest_first_the_switch_behind_a_fresh_one_never_reaches_the_infrastructure_vlan() {
    let chain = a_chain().await;
    let mut session = driver(&chain.second, ROLLBACK).session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &plan_for(second_roles())).await;
    // The first, at its first-boot settings, has its LAN's VLAN alone: the Infrastructure VLAN's
    // frames go no further.
    let address = infrastructure_address(&chain.second, Duration::from_secs(30)).await;
    assert_eq!(address, None, "the second's management reached the box through a fresh switch");
}
