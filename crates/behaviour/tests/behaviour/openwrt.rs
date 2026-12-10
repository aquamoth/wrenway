//! Adopting an OpenWrt switch (#209), proven in the lab: OpenWrt 25.12's switch build, booted as a
//! four-port switch at its first-boot settings ([`Testbed::plug_openwrt`]), its `lan4` cabled to the
//! box's trunk port. The suite plays the core: it hands the box the Infrastructure network and the
//! group subnets, and adopts the switch with the core's own OpenWrt driver, step by step in the
//! core's order, over the switch's ubus out of band, over HTTPS. Once adopted, the switch takes its management
//! address by DHCP on the Infrastructure VLAN, through the box, and a client behind it is served from
//! its group's subnet and reaches it there. An adoption that fails once the switch applied its
//! changes, and is never saved, leaves it at its first-boot settings: OpenWrt puts every change back
//! by itself, and the undo sets its root password back to none.

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_behaviour::{Core, OPENWRT_BRIDGE, OPENWRT_HARDWARE, OPENWRT_UPLINK, OpenWrtSwitch, Probe, Testbed};
use wrenway_core::{
    adoption::{Driver, Reach, Session, Timing, WebPorts, openwrt::OpenWrt},
    resources::PortRole,
};
use wrenway_hal::{AccessGroup, DhcpGroup, GroupNetwork, Hal, Networks};

use crate::group_subnets::{HOME, VISITORS, dhcp, in_subnet_of, networks, reachability};

/// The box's address in the Infrastructure network's subnet, and its VLAN.
const INFRASTRUCTURE: &str = "192.168.61.1";
const INFRASTRUCTURE_VLAN: u16 = 99;
const HOME_VLAN: u16 = 10;
const VISITORS_VLAN: u16 = 20;
/// A tablet in Home, plugged into the switch.
const TABLET: &str = "02:00:00:00:00:01";
/// The root password the adoption gives it, as the core would pick one.
const PASSWORD: &str = "k7mq2xv9pt4hn3wa";
/// Its ubus, reached out of band on the host's loopback.
const AT: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// The box with the ISP on port 1, Home and Visitors on their VLANs, the Infrastructure network,
/// port 2 a trunk; the switch's bridge served from the Infrastructure subnet, and Home reaching it.
async fn the_box() -> (Testbed, Core) {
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
    let mut rules = reachability(&[TABLET], &[]);
    rules.groups[0].reaches.push("infrastructure".into());
    rules.groups.push(AccessGroup {
        id: "infrastructure".into(),
        devices: vec![OPENWRT_HARDWARE.into()],
        reaches: vec![],
        internet: true,
        management: false,
        captive: false,
    });
    core.apply_reachability(rules).await.unwrap();
    let mut served = dhcp(&[TABLET], &[]);
    served.groups.push(DhcpGroup { id: "infrastructure".into(), devices: vec![OPENWRT_HARDWARE.into()] });
    core.apply_dhcp(served).await.unwrap();
    (bed, core)
}

/// The core's OpenWrt driver for `switch`, which puts its changes back unless they are saved within
/// `rollback`.
fn driver(switch: &OpenWrtSwitch, rollback: Duration) -> OpenWrt {
    // Over HTTPS alone, as the switch build serves it (`luci-ssl`): its plain HTTP isn't reached, so
    // a driver that fell back to it would fail.
    let closed = std::net::TcpListener::bind((AT, 0)).unwrap().local_addr().unwrap().port();
    OpenWrt { web: WebPorts { http: closed, https: switch.https_port }, timing: Timing::REAL, rollback }
}

/// Every step of the adoption up to its management, in the core's order, each one passing.
async fn adopt_up_to_management(session: &mut dyn Session) {
    let vlans = [HOME_VLAN, VISITORS_VLAN, INFRASTRUCTURE_VLAN];
    let named: Vec<(u16, String)> =
        vlans.iter().map(|v| (*v, wrenway_core::adoption::vlan_name(*v, INFRASTRUCTURE_VLAN))).collect();
    let roles = BTreeMap::from([
        (1, PortRole::Untagged),
        (2, PortRole::Untagged),
        (3, PortRole::Disabled),
        (OPENWRT_UPLINK, PortRole::Trunk),
    ]);
    session.inspect().await.expect("it is at its first-boot settings");
    session.vlans(&named).await.expect("its VLANs");
    session.ports(&roles, &vlans).await.expect("its ports");
    session.admin_password(PASSWORD).await.expect("its root password");
    session.community("own-community-for-tests").await.expect("its community");
    session.management(INFRASTRUCTURE_VLAN).await.expect("its management");
}

/// Its address on the Infrastructure VLAN once it has one, waiting up to `within`.
async fn infrastructure_address(switch: &OpenWrtSwitch, within: Duration) -> Option<String> {
    let deadline = Instant::now() + within;
    loop {
        if let Some(address) = switch.address_on(&format!("{OPENWRT_BRIDGE}.{INFRASTRUCTURE_VLAN}")).await {
            return Some(address);
        }
        if Instant::now() > deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[tokio::test]
async fn an_openwrt_switch_at_its_first_boot_is_adopted_and_a_client_behind_it_is_served_from_its_group() {
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt(2).await;
    let driver = driver(&switch, Duration::from_secs(120));
    let survey = driver.survey(&Reach::direct(AT)).await.expect("its ubus answers");
    assert_eq!(survey.fresh, Ok(()), "at its first-boot settings");
    assert!(survey.firmware.as_deref().is_some_and(|f| f.starts_with("25.12.6 ")), "{:?}", survey.firmware);

    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session).await;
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

    assert!(session.answers(AT, "own-community-for-tests").await);
    session.save(AT).await.expect("saved");
    assert_eq!(switch.setting("network.lan.proto").await.as_deref(), Some("dhcp"));
    assert_eq!(switch.setting("network.lan.device").await.as_deref(), Some("switch.99"));
    assert_eq!(switch.setting("dhcp.lan").await, None, "a switch has no DHCP server");
    let survey = driver.survey(&Reach::direct(AT)).await.expect("its ubus answers");
    assert!(survey.fresh.is_err(), "adopted: root has a password");
}

#[tokio::test]
async fn an_adoption_never_saved_leaves_an_openwrt_switch_at_its_first_boot_settings() {
    let (bed, _core) = the_box().await;
    let switch = bed.plug_openwrt(2).await;
    let rollback = Duration::from_secs(20);
    let driver = driver(&switch, rollback);
    let mut session = driver.session(&Reach::direct(AT)).await;
    adopt_up_to_management(&mut *session).await;
    assert_eq!(switch.setting("network.lan.proto").await.as_deref(), Some("dhcp"), "applied");

    // The router never reaches it: no save, and the undo.
    assert!(session.undo(AT).await, "undone");
    let deadline = Instant::now() + rollback + Duration::from_secs(30);
    while switch.setting("network.lan.proto").await.as_deref() != Some("static") {
        assert!(Instant::now() < deadline, "its changes weren't put back");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(switch.setting("network.lan.device").await, Some(format!("{OPENWRT_BRIDGE}.1")), "the LAN's VLAN");
    assert_eq!(switch.setting("network.lan_vlan.ports").await.as_deref(), Some("lan1 lan2 lan3 lan4"));
    assert_eq!(switch.setting("network.wrenway_vlan99").await, None, "no bridge VLAN");
    let survey = driver.survey(&Reach::direct(AT)).await.expect("its ubus answers");
    assert_eq!(survey.fresh, Ok(()), "at its first-boot settings again, root's password none");
}
