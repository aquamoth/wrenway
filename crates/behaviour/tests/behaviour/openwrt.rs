//! Adopting an OpenWrt switch (#209), proven in the lab: OpenWrt 25.12's switch build, booted as a
//! four-port switch at its first-boot settings ([`Testbed::plug_openwrt`]), its `lan4` cabled to the
//! box's trunk port. The suite plays the core: it hands the box the Infrastructure network and the
//! group subnets, and adopts the switch with the core's own OpenWrt driver, step by step in the
//! core's order, over the switch's ubus out of band, over HTTPS. Once adopted, the switch takes its
//! management address by DHCP on the Infrastructure VLAN, through the box, and a client behind it is
//! served from its group's subnet and reaches it there, but at none of its addresses on its own
//! port, IPv6 link-local included (#216); a device on the Infrastructure VLAN behind it reaches it
//! directly. An adoption that fails once the switch applied its changes, and is never saved, leaves
//! it at its first-boot settings: OpenWrt puts every change back by itself, and the undo sets its
//! root password back to none.

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_adoption::{
    AdoptionPlan, Credentials, DeviceKind, Driver, PortRole, PortsApplied, PortsPlan, Reach, ReadAuth, Session, Timing,
    WebPorts,
};
use wrenway_behaviour::{Core, OPENWRT_BRIDGE, OPENWRT_HARDWARE, OPENWRT_UPLINK, OpenWrtSwitch, Probe, Testbed};
use wrenway_driver_openwrt::{
    OpenWrt,
    hearing::ASK,
    table::{Luci, ready},
};
use wrenway_hal::{AccessGroup, DhcpGroup, GroupNetwork, Hal, Networks};

use crate::group_subnets::{HOME, VISITORS, dhcp, in_subnet_of, networks, reachability};

/// The box's address in the Infrastructure network's subnet, and its VLAN.
pub(crate) const INFRASTRUCTURE: &str = "192.168.61.1";
pub(crate) const INFRASTRUCTURE_VLAN: u16 = 99;
const HOME_VLAN: u16 = 10;
const VISITORS_VLAN: u16 = 20;
/// A tablet in Home, plugged into the switch.
const TABLET: &str = "02:00:00:00:00:01";
/// An access point's management, in the Infrastructure network, behind a trunk of the switch.
const ACCESS_POINT: &str = "02:00:00:00:00:51";
/// The root password the adoption gives it, as the core would pick one.
pub(crate) const PASSWORD: &str = "k7mq2xv9pt4hn3wa";
/// Its ubus, reached out of band on the host's loopback.
pub(crate) const AT: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// The box with the ISP on port 1, Home and Visitors on their VLANs, the Infrastructure network,
/// port 2 a trunk; the switch's bridge served from the Infrastructure subnet, and Home reaching it.
pub(crate) async fn the_box() -> (Testbed, Core) {
    a_box(&[TABLET], &[], &[OPENWRT_HARDWARE, ACCESS_POINT]).await
}

/// The box with the ISP on port 1, Home and Visitors on their VLANs, the Infrastructure network,
/// port 2 a trunk: `home` and `visitors` served from their groups' subnets, `infrastructure` from the
/// Infrastructure subnet, and Home reaching it.
pub(crate) async fn a_box(home: &[&str], visitors: &[&str], infrastructure: &[&str]) -> (Testbed, Core) {
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    let mut networks = networks();
    networks.groups.push(GroupNetwork {
        id: "infrastructure".into(),
        address: INFRASTRUCTURE.into(),
        prefix: 24,
        vlan: Some(INFRASTRUCTURE_VLAN),
    });
    core.apply_networks(Networks { trunks: vec![2], ..networks }).await.expect("the networks area converges");
    let infrastructure: Vec<String> = infrastructure.iter().map(|d| d.to_string()).collect();
    let mut rules = reachability(home, visitors);
    rules.groups[0].reaches.push("infrastructure".into());
    rules.groups.push(AccessGroup {
        id: "infrastructure".into(),
        devices: infrastructure.clone(),
        reaches: vec![],
        internet: true,
        management: false,
        captive: false,
        sites: false,
    });
    core.apply_reachability(rules).await.unwrap();
    let mut served = dhcp(home, visitors);
    served.groups.push(DhcpGroup { id: "infrastructure".into(), devices: infrastructure });
    core.apply_dhcp(served).await.unwrap();
    (bed, core)
}

/// The core's OpenWrt driver for `switch`, which puts its changes back unless they are saved within
/// `rollback`.
pub(crate) fn driver(switch: &OpenWrtSwitch, rollback: Duration) -> OpenWrt {
    // Over HTTPS alone, as the switch build serves it (`luci-ssl`): its plain HTTP isn't reached, so
    // a driver that fell back to it would fail.
    let closed = std::net::TcpListener::bind((AT, 0)).unwrap().local_addr().unwrap().port();
    OpenWrt { web: WebPorts { http: closed, https: switch.https_port }, timing: Timing::REAL, rollback }
}

/// Its ports 1 and 2 untagged, 3 disabled, and its uplink a trunk.
pub(crate) fn roles() -> BTreeMap<u32, PortRole> {
    BTreeMap::from([
        (1, PortRole::Untagged),
        (2, PortRole::Untagged),
        (3, PortRole::Disabled),
        (OPENWRT_UPLINK, PortRole::Trunk),
    ])
}

/// Builds an [`AdoptionPlan`] for adopting an OpenWrt switch/AP with `roles`.
pub(crate) fn plan_for(roles: BTreeMap<u32, PortRole>) -> AdoptionPlan {
    let vlans = [HOME_VLAN, VISITORS_VLAN, INFRASTRUCTURE_VLAN];
    let named: Vec<(u16, String)> =
        vlans.iter().map(|v| (*v, wrenway_core::adoption::vlan_name(*v, INFRASTRUCTURE_VLAN))).collect();
    AdoptionPlan {
        hardware_address: OPENWRT_HARDWARE.into(),
        station: INFRASTRUCTURE.parse().unwrap(),
        infrastructure_vlan: INFRASTRUCTURE_VLAN,
        vlans: named,
        port_roles: roles,
        admin_password: PASSWORD.into(),
        snmp_community: None,
        started: jiff::Timestamp::UNIX_EPOCH,
        label_password: None,
    }
}

/// Every step of the adoption up to its management, in the core's order, each one passing.
pub(crate) async fn adopt_up_to_management(session: &mut dyn Session, plan: &AdoptionPlan) {
    for step in ["inspect", "vlans", "ports", "password", "management"] {
        session.run_step(step, plan, AT).await.unwrap_or_else(|e| panic!("step {step}: {e}"));
    }
}

/// Factory credentials for surveying a switch at its first-boot settings.
pub(crate) fn factory_creds() -> Credentials {
    Credentials { trusted: true, at_factory: true, ..Credentials::default() }
}

/// Its address on the Infrastructure VLAN once it has one, waiting up to `within`.
pub(crate) async fn infrastructure_address(switch: &OpenWrtSwitch, within: Duration) -> Option<String> {
    let deadline = Instant::now() + within;
    loop {
        if let Some(address) = switch.address_on(&format!("{OPENWRT_BRIDGE}.{INFRASTRUCTURE_VLAN}")).await {
            return Some(address);
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test]
async fn an_openwrt_switch_at_its_first_boot_is_adopted_and_a_client_behind_it_is_served_from_its_group() {
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt(2).await;
    let driver = driver(&switch, Duration::from_secs(120));
    let read = driver.read(&Reach::direct(AT), &factory_creds()).await;
    let survey = read.survey.expect("its ubus answers");
    assert_eq!(survey.fresh, Ok(()), "at its first-boot settings");
    assert!(survey.firmware.as_deref().is_some_and(|f| f.starts_with("25.12.6 ")), "{:?}", survey.firmware);

    let plan = plan_for(roles());
    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &plan).await;
    let address = infrastructure_address(&switch, Duration::from_secs(60))
        .await
        .expect("its lease on the Infrastructure VLAN, through the box");
    assert!(in_subnet_of(&address, INFRASTRUCTURE), "{address}: in the Infrastructure subnet");

    // Home's tablet behind it, on its port 1, untagged: served from Home's subnet, and it reaches the
    // switch's ubus at its new address, through the box.
    let tablet = bed.plug_dhcp_client_into_openwrt(&switch, 1, "tablet", TABLET).await;
    let tablets = bed.ask_for_address(&tablet).await.expect("the tablet's address");
    assert!(in_subnet_of(&tablets, HOME), "{tablets}: in Home's subnet");
    assert!(!in_subnet_of(&tablets, VISITORS));
    assert_eq!(bed.answered(&[(&tablet, Probe::Tcp(format!("{address}:80")))]).await, [true]);

    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.expect("saved");
    assert_eq!(switch.setting("network.lan.proto").await.as_deref(), Some("dhcp"));
    assert_eq!(switch.setting("network.lan.device").await.as_deref(), Some("switch.99"));
    assert_eq!(switch.setting("dhcp.lan").await, None, "a switch has no DHCP server");
    let read = driver.read(&Reach::direct(AT), &factory_creds()).await;
    assert!(matches!(read.auth, ReadAuth::Refused(_)), "adopted: root has a password: {read:?}");
}

/// Adopted, an OpenWrt with its forwarding-table reader installed (#214) is read by its forwarding
/// table, as LuCI's Custom Commands runs `bridge -j fdb show`: the tablet on its lan1, the box on its
/// uplink.
#[tokio::test]
async fn an_adopted_openwrt_with_its_reader_tells_who_is_behind_which_port_from_its_forwarding_table() {
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt_with_reader(2).await;
    let driver = driver(&switch, Duration::from_secs(120));
    let plan = plan_for(roles());
    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &plan).await;
    infrastructure_address(&switch, Duration::from_secs(60)).await.expect("its lease on the Infrastructure VLAN");
    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.expect("saved");

    let tablet = bed.plug_dhcp_client_into_openwrt(&switch, 1, "tablet", TABLET).await;
    bed.ask_for_address(&tablet).await.expect("the tablet's address");
    let adopted = Credentials { trusted: true, admin_password: Some(PASSWORD.into()), ..Credentials::default() };
    let read = driver.read(&Reach::direct(AT), &adopted).await;
    assert_eq!(read.auth, ReadAuth::Own);
    let reading = read.reading.expect("its reading");
    assert!(reading.forwarding_table, "{reading:?}");
    let on = |port: u32| -> Vec<&str> {
        reading.learned.iter().filter(|l| l.port == port).map(|l| l.hardware_address.as_str()).collect()
    };
    assert_eq!(on(1), [TABLET], "the tablet on its lan1: {reading:?}");
    assert!(!on(OPENWRT_UPLINK).is_empty(), "the box on its uplink: {reading:?}");
    let line = switch.setting("luci.wrenway_fdb.command").await;
    assert_eq!(line.as_deref(), Some(wrenway_driver_openwrt::table::LINE), "kept for LuCI's Custom Commands");

    // The Wi-Fi measurement (#421) runs there too, with its argument. This one has no radio, so it only ends.
    let ubus = ready(&driver, &Reach::direct(AT), PASSWORD, &[], &ASK).await.expect("its command kept");
    let mut luci = Luci::sign_in(&ubus, AT, PASSWORD).await.expect("signed in to LuCI");
    let told = luci.run(&ASK, TABLET).await.expect("it runs");
    assert!(told.starts_with("done ") && told.lines().count() == 1, "{told:?}");
}

#[tokio::test]
async fn an_adoption_never_saved_leaves_an_openwrt_switch_at_its_first_boot_settings() {
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt(2).await;
    let rollback = Duration::from_secs(10);
    let driver = driver(&switch, rollback);
    let plan = plan_for(roles());
    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &plan).await;
    assert_eq!(switch.setting("network.lan.proto").await.as_deref(), Some("dhcp"), "applied");

    // The router never reaches it: no save, and the undo.
    assert!(session.undo(AT).await, "undone");
    let deadline = Instant::now() + rollback + Duration::from_secs(30);
    while switch.setting("network.lan.proto").await.as_deref() != Some("static") {
        assert!(Instant::now() < deadline, "its changes weren't put back");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(switch.setting("network.lan.device").await, Some(format!("{OPENWRT_BRIDGE}.1")), "the LAN's VLAN");
    assert_eq!(switch.setting("network.lan_vlan.ports").await.as_deref(), Some("lan1 lan2 lan3 lan4"));
    assert_eq!(switch.setting("network.wrenway_vlan99").await, None, "no bridge VLAN");
    let survey = driver.read(&Reach::direct(AT), &factory_creds()).await.survey.expect("its ubus answers");
    assert_eq!(survey.fresh, Ok(()), "at its first-boot settings again, root's password none");
}

/// Once adopted, an OpenWrt switch is reached on the Infrastructure VLAN alone (#216). Its bridge
/// keeps an IPv6 link-local address, OpenWrt makes the bridge itself a member of every bridge VLAN
/// (`local`, on by default), the LAN's VLAN 1 among them, and its web server and SSH listen on every
/// address. Yet a tablet on a client port reaches none of its addresses but through the box: not at
/// its link-local ones, not over IPv4 on VLAN 1, not tagged onto the Infrastructure VLAN (its port
/// isn't on it). Two things hold that, each enough alone: netifd makes the bridge a tagged member of
/// each VLAN, with no PVID, so a client port's untagged frames reach it only through `switch.1`,
/// which nothing is on once its management moved; and its firewall (the switch build has
/// `firewall4`) takes input only from the `lan` zone, whose device follows `lan` onto
/// `switch.<Infrastructure VLAN>`. An access point's management on the Infrastructure VLAN, behind a
/// trunk of the switch, reaches it there, at its address and at its link-local one, as on any switch.
#[tokio::test]
async fn an_adopted_openwrt_switch_is_reached_on_the_infrastructure_vlan_alone() {
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt(2).await;
    let driver = driver(&switch, Duration::from_secs(120));
    let mut session = driver.session(&Reach::direct(AT)).await;
    // Its port 2 a trunk too, for the access point.
    let mut roles = roles();
    roles.insert(2, PortRole::Trunk);
    let plan = plan_for(roles);
    adopt_up_to_management(&mut *session, &plan).await;
    let address = infrastructure_address(&switch, Duration::from_secs(60))
        .await
        .expect("its lease on the Infrastructure VLAN, through the box");
    session.run_step("save", &plan, AT).await.expect("saved");

    let tablet = bed.plug_dhcp_client_into_openwrt(&switch, 1, "tablet", TABLET).await;
    bed.turn_on_link_local(&tablet).await;
    let tablets = bed.ask_for_address(&tablet).await.expect("the tablet's address");
    assert!(in_subnet_of(&tablets, HOME), "{tablets}: in Home's subnet");
    let hop = bed.tag_onto(&tablet, INFRASTRUCTURE_VLAN).await;
    let access_point =
        bed.plug_dhcp_client_into_openwrt_on_vlan(&switch, 2, "ap", ACCESS_POINT, INFRASTRUCTURE_VLAN).await;
    bed.turn_on_link_local(&access_point).await;
    let aps = bed.ask_for_address(&access_point).await.expect("the access point's address");
    assert!(in_subnet_of(&aps, INFRASTRUCTURE), "{aps}: in the Infrastructure subnet");

    let addresses = switch.addresses().await;
    let management = format!("{OPENWRT_BRIDGE}.{INFRASTRUCTURE_VLAN}");
    assert!(
        !addresses.iter().any(|(device, _)| *device == format!("{OPENWRT_BRIDGE}.1")),
        "nothing on VLAN 1's interface: {addresses:?}"
    );
    let link_local: Vec<&str> =
        addresses.iter().filter(|(_, a)| a.starts_with("fe80:")).map(|(_, a)| a.as_str()).collect();
    let on_management: Vec<&str> =
        addresses.iter().filter(|(d, a)| *d == management && a.starts_with("fe80:")).map(|(_, a)| a.as_str()).collect();
    assert!(!on_management.is_empty(), "its management has a link-local address: {addresses:?}");
    // Every IPv4 address of it but its management's, and its first-boot one, each tried on the
    // tablet's own link.
    let ipv4: Vec<&str> = addresses
        .iter()
        .filter(|(d, a)| *d != management && !a.contains(':'))
        .map(|(_, a)| a.as_str())
        .chain(["192.168.1.1"])
        .collect();
    for at in &ipv4 {
        bed.route_on_link(&tablet, at).await;
    }

    // From the client port, nothing of it over IPv6: the access point's cable answers, untagged on
    // VLAN 1 behind the trunk, so the ping crosses the switch, but the switch doesn't.
    let answering = bed.answer_all_nodes(&tablet).await;
    assert!(!answering.is_empty(), "the ping to every node crosses the switch");
    assert!(!answering.iter().any(|a| link_local.contains(&a.as_str())), "it answers on VLAN 1: {answering:?}");
    // Nor its web UI and SSH at any of its addresses.
    let mut tried = Vec::new();
    for port in [22, 80, 443] {
        for at in &link_local {
            tried.push(Probe::Tcp(format!("[{at}%eth0]:{port}")));
            tried.push(Probe::Tcp(format!("[{at}%{hop}]:{port}")));
        }
        tried.extend(ipv4.iter().map(|at| Probe::Tcp(format!("{at}:{port}"))));
    }
    let probes: Vec<_> = tried.iter().map(|p| (&tablet, p.clone())).collect();
    let reached: Vec<&Probe> =
        tried.iter().zip(bed.answered(&probes).await).filter(|(_, answered)| *answered).map(|(p, _)| p).collect();
    assert!(reached.is_empty(), "the tablet reached it on its client port, at {reached:?}, of {addresses:?}");
    // Through the box, as Home reaches it.
    assert_eq!(bed.answered(&[(&tablet, Probe::Tcp(format!("{address}:443")))]).await, [true]);

    // On the Infrastructure VLAN, as any switch is.
    let mut tried = vec![Probe::Tcp(format!("{address}:443")), Probe::Tcp(format!("{address}:80"))];
    tried.extend(on_management.iter().map(|at| Probe::Tcp(format!("[{at}%eth0]:443"))));
    let probes: Vec<_> = tried.iter().map(|p| (&access_point, p.clone())).collect();
    assert_eq!(bed.answered(&probes).await, vec![true; tried.len()], "the access point reaches it at {tried:?}");
}

/// Once adopted, an OpenWrt switch follows the plan (#259): an access point plugged in behind its port
/// 2 makes that port a trunk, which the core's driver sets on it with OpenWrt's own rollback and keeps
/// once it answers again; the access point's management, on the Infrastructure VLAN behind it, gets
/// its address there. Set again, nothing is applied.
#[tokio::test]
async fn an_adopted_openwrt_switch_follows_the_plan_when_an_access_point_is_plugged_in_behind_it() {
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt_with_reader(2).await;
    let driver = driver(&switch, Duration::from_secs(120));
    let plan = plan_for(roles());
    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &plan).await;
    infrastructure_address(&switch, Duration::from_secs(60)).await.expect("its lease on the Infrastructure VLAN");
    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.expect("saved");
    let reach = Reach { pin: Some(session.pinned().expect("its certificate, pinned")), ..Reach::direct(AT) };
    let creds = Credentials { trusted: true, admin_password: Some(PASSWORD.into()), ..Credentials::default() };

    let mut roles = roles();
    roles.insert(2, PortRole::Trunk);
    let ports = PortsPlan {
        vlans: plan.vlans.clone(),
        infrastructure_vlan: INFRASTRUCTURE_VLAN,
        port_roles: roles,
        uplink: OPENWRT_UPLINK,
        poe_off: Default::default(),
    };
    assert_eq!(
        driver.configure_ports(&reach, &creds, &ports).await.expect("set"),
        Some(PortsApplied { changed: true })
    );
    assert_eq!(
        driver.read(&reach, &creds).await.reading.unwrap().guard,
        wrenway_adoption::reading::Guard::Trusted(OPENWRT_UPLINK)
    );
    let ports_99 =
        switch.setting(&format!("network.wrenway_vlan{INFRASTRUCTURE_VLAN}.ports")).await.unwrap_or_default();
    assert!(ports_99.contains("lan2:t"), "port 2 carries the Infrastructure VLAN tagged: {ports_99}");

    let access_point =
        bed.plug_dhcp_client_into_openwrt_on_vlan(&switch, 2, "ap", ACCESS_POINT, INFRASTRUCTURE_VLAN).await;
    let aps = bed.ask_for_address(&access_point).await.expect("the access point's address, through the switch");
    assert!(in_subnet_of(&aps, INFRASTRUCTURE), "{aps}: in the Infrastructure subnet");
    assert_eq!(
        driver.configure_ports(&reach, &creds, &ports).await.expect("read"),
        Some(PortsApplied { changed: false }),
        "as the plan says already"
    );
}

#[tokio::test]
async fn factory_router_bridges_its_former_wan_and_carries_a_station_vlan() {
    let (bed, _core) = a_box(&[ACCESS_POINT], &[TABLET], &[OPENWRT_HARDWARE]).await;
    // With its reader and the guard's bridge filtering installed (#214).
    let ap = bed.plug_openwrt_with_reader(2).await;
    ap.as_factory_ap().await;
    let driver = driver(&ap, Duration::from_secs(90));
    let reach = Reach::direct(AT);
    assert_eq!(driver.recognise(&reach).await.unwrap().kind, DeviceKind::AccessPoint);
    let mut session = driver.session(&reach).await;
    let plan = plan_for(BTreeMap::from([(OPENWRT_UPLINK, PortRole::Trunk), (2, PortRole::Untagged)]));
    adopt_up_to_management(&mut *session, &plan).await;
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if let Some(ip) = ap.address_on("br-lan.99").await {
            assert!(in_subnet_of(&ip, INFRASTRUCTURE));
            break;
        }
        assert!(Instant::now() < deadline, "management never reached Infrastructure");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.unwrap();
    for (setting, expected) in [
        ("network.lan.device", "br-lan.99"),
        ("dhcp.lan.ignore", "1"),
        ("dhcp.lan.ra", "disabled"),
        ("dhcp.@dnsmasq[0].interface", "loopback"),
        ("firewall.@defaults[0].forward", "DROP"),
        ("wireless.default_radio0.disabled", "1"),
    ] {
        assert_eq!(ap.setting(setting).await.as_deref(), Some(expected), "{setting}");
    }
    assert!(ap.setting("network.wan").await.is_none());
    // The guard runs at both the physical bridge and the station's group bridge.
    // A reply from the uplink must make it through both.
    let reach = Reach { pin: Some(session.pinned().expect("its certificate, pinned")), ..reach };
    let creds = Credentials { trusted: true, admin_password: Some(PASSWORD.into()), ..Credentials::default() };
    let ports = PortsPlan {
        vlans: plan.vlans,
        infrastructure_vlan: INFRASTRUCTURE_VLAN,
        port_roles: plan.port_roles,
        uplink: OPENWRT_UPLINK,
        poe_off: Default::default(),
    };
    driver.configure_ports(&reach, &creds, &ports).await.unwrap().unwrap();
    assert_eq!(
        driver.read(&reach, &creds).await.reading.unwrap().guard,
        wrenway_adoption::reading::Guard::Trusted(OPENWRT_UPLINK)
    );
    let wired = bed.plug_dhcp_client_into_openwrt(&ap, 2, "wired", ACCESS_POINT).await;
    assert!(in_subnet_of(&bed.ask_for_address(&wired).await.expect("lease through the former WAN"), HOME));
    ap.attach_station(VISITORS_VLAN).await;
    let tablet = bed.plug_dhcp_client_into_openwrt(&ap, 1, "tablet", TABLET).await;
    let ip = bed.ask_for_address(&tablet).await.expect("station address");
    assert!(in_subnet_of(&ip, VISITORS));
}

/// An access point serves no DNS once adopted, but still resolves names for itself, or it would never
/// reach the feed its packages come from (#417).
#[tokio::test]
async fn an_adopted_access_point_resolves_names_for_itself_and_for_nobody_else() {
    let (bed, _core) = the_box().await;
    let ap = bed.plug_openwrt_router(2).await;
    ap.as_factory_ap().await;
    let driver = driver(&ap, Duration::from_secs(90));
    let mut session = driver.session(&Reach::direct(AT)).await;
    let plan = plan_for(BTreeMap::from([(OPENWRT_UPLINK, PortRole::Trunk), (2, PortRole::Untagged)]));
    adopt_up_to_management(&mut *session, &plan).await;
    let deadline = Instant::now() + Duration::from_secs(60);
    let address = loop {
        if let Some(address) = ap.address_on("br-lan.99").await {
            break address;
        }
        assert!(Instant::now() < deadline, "management never reached Infrastructure");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.unwrap();

    while !ap.resolves("www.example.com").await {
        assert!(Instant::now() < deadline, "it resolves no name");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let tablet = bed.plug_dhcp_client_into_openwrt(&ap, 2, "tablet", TABLET).await;
    bed.ask_for_address(&tablet).await.expect("the tablet's address");
    assert!(bed.look_up(&tablet, &address, "www.example.com").await.is_err(), "it answers a device");
}

#[tokio::test]
async fn factory_ap_that_never_reaches_management_recovers_its_original_settings() {
    let (bed, _core) = the_box().await;
    let ap = bed.plug_openwrt(2).await;
    ap.as_factory_ap().await;
    let driver = driver(&ap, Duration::from_secs(8));
    let reach = Reach::direct(AT);
    let mut session = driver.session(&reach).await;
    let plan = plan_for(BTreeMap::from([(OPENWRT_UPLINK, PortRole::Trunk)]));
    adopt_up_to_management(&mut *session, &plan).await;
    assert!(session.undo(AT).await);
    assert_eq!(ap.setting("network.lan.device").await.as_deref(), Some("br-lan"));
    assert_eq!(ap.setting("network.wan.device").await.as_deref(), Some("lan2"));
    assert_eq!(ap.setting("dhcp.@dnsmasq[0].port").await.as_deref(), Some("53"));
    assert_eq!(driver.read(&reach, &factory_creds()).await.survey.unwrap().fresh, Ok(()));
}

async fn guard_on_openwrt(vlan: Option<u16>) {
    use crate::dhcp::{the_old_routers, what_reaches_asking};
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt_with_reader(2).await;
    let driver = driver(&switch, Duration::from_secs(120));
    let mut roles = roles();
    if vlan.is_some() {
        roles.insert(1, PortRole::Trunk);
        roles.insert(2, PortRole::Trunk);
    }
    let plan = plan_for(roles);
    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session, &plan).await;
    infrastructure_address(&switch, Duration::from_secs(60)).await.expect("its lease on the Infrastructure VLAN");
    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.expect("saved");
    let reach = Reach { pin: Some(session.pinned().expect("its certificate, pinned")), ..Reach::direct(AT) };
    let creds = Credentials { trusted: true, admin_password: Some(PASSWORD.into()), ..Credentials::default() };

    let tablet = match vlan {
        Some(v) => bed.plug_dhcp_client_into_openwrt_on_vlan(&switch, 1, "tablet", TABLET, v).await,
        None => bed.plug_dhcp_client_into_openwrt(&switch, 1, "tablet", TABLET).await,
    };
    bed.old_router_on_openwrt(&switch, 2, vlan).await;
    let (before, _) = what_reaches_asking(&bed, &tablet).await;
    assert_eq!(the_old_routers(&before).len(), 2, "both announcements before the guard: {before}");
    let ports = PortsPlan {
        vlans: plan.vlans,
        infrastructure_vlan: INFRASTRUCTURE_VLAN,
        port_roles: plan.port_roles,
        uplink: OPENWRT_UPLINK,
        poe_off: Default::default(),
    };
    driver.configure_ports(&reach, &creds, &ports).await.unwrap().unwrap();
    switch.remove_guard().await;
    assert_eq!(driver.read(&reach, &creds).await.reading.unwrap().guard, wrenway_adoption::reading::Guard::Drift);
    assert!(driver.configure_ports(&reach, &creds, &ports).await.unwrap().unwrap().changed);
    let (after, address) = what_reaches_asking(&bed, &tablet).await;
    assert!(the_old_routers(&after).is_empty(), "the old router reached the tablet: {after}");
    assert!(in_subnet_of(&address.expect("lease through the uplink"), HOME));
}

#[tokio::test]
async fn openwrt_blocks_other_servers_between_client_ports() {
    guard_on_openwrt(None).await;
}

#[tokio::test]
async fn openwrt_blocks_other_servers_between_trunks() {
    guard_on_openwrt(Some(HOME_VLAN)).await;
}
