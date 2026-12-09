//! The OpenWrt driver against a fake OpenWrt (`wrenway-fakes`): its ubus on the loopback.

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use serde_json::json;
use tokio::net::TcpListener;
use wrenway_fakes::openwrt::{Fault, OpenWrt as Fake, REVISION, VERSION};

use super::*;
use crate::adoption::{Driver, Timing, WebPorts};

const AT: Ipv4Addr = Ipv4Addr::LOCALHOST;
const OWN: &str = "own-community-for-tests";
const PASSWORD: &str = "k7mq2xv9pt4hn3wa";
const INFRASTRUCTURE: u16 = 99;

struct Bench {
    device: Fake,
    driver: OpenWrt,
}

/// An OpenWrt at its first boot on the loopback, its ubus over HTTPS alone, and the driver for it.
async fn bench() -> Bench {
    let device = Fake::first_boot();
    let https = TcpListener::bind((AT, 0)).await.unwrap();
    let closed = TcpListener::bind((AT, 0)).await.unwrap();
    let web = WebPorts { http: closed.local_addr().unwrap().port(), https: https.local_addr().unwrap().port() };
    drop(closed);
    tokio::spawn(device.clone().serve_https(https));
    let timing = Timing {
        read_back: Duration::from_secs(2),
        poll: Duration::from_millis(20),
        answer: Duration::from_millis(400),
    };
    Bench { device, driver: OpenWrt { web, timing, rollback: Duration::from_secs(60) } }
}

fn vlans() -> Vec<(u16, String)> {
    vec![(10, "wrenway-10".into()), (INFRASTRUCTURE, "infrastructure".into())]
}

fn roles() -> BTreeMap<u32, PortRole> {
    BTreeMap::from([(1, PortRole::Untagged), (2, PortRole::Mab), (3, PortRole::Disabled), (4, PortRole::Trunk)])
}

/// The changes it logged: everything but its sign-ins.
fn changes(device: &Fake) -> Vec<String> {
    device.log().into_iter().filter(|l| !l.starts_with("login")).collect()
}

/// Runs the adoption's steps in order through `through` (its index in [`AdoptionStep::ALL`] minus the way
/// up), stopping at the first that fails: which one, and why.
async fn adopt(session: &mut dyn Session, through: usize) -> Result<(), (usize, Failure)> {
    let vlan_numbers: Vec<u16> = vlans().iter().map(|(v, _)| *v).collect();
    for step in 0..=through {
        let done = match step {
            0 => session.inspect().await,
            1 => session.vlans(&vlans()).await,
            2 => session.ports(&roles(), &vlan_numbers).await,
            3 => session.admin_password(PASSWORD).await,
            4 => session.community(OWN).await,
            5 => session.management(INFRASTRUCTURE).await,
            6 => match session.answers(AT, OWN).await {
                true => Ok(()),
                false => Err(Failure::new("it didn't answer")),
            },
            _ => session.save(AT).await,
        };
        done.map_err(|f| (step, f))?;
    }
    Ok(())
}

const ALL: usize = 7;

#[tokio::test]
async fn one_at_its_first_boot_is_surveyed_fresh_on_its_release_and_nothing_is_staged() {
    let bench = bench().await;
    let survey = bench.driver.survey(AT).await.expect("its ubus answers");
    assert_eq!(survey.firmware, Some(format!("{VERSION} ({REVISION})")));
    assert_eq!(survey.fresh, Ok(()));
    assert!(changes(&bench.device).is_empty(), "a survey changes nothing: {:?}", bench.device.log());
}

#[tokio::test]
async fn one_whose_root_has_a_password_is_not_fresh_and_fails_its_inspection() {
    let bench = bench().await;
    let mut session = bench.driver.session(AT).await;
    adopt(&mut *session, 3).await.unwrap();
    let survey = bench.driver.survey(AT).await.expect("its ubus answers");
    assert!(survey.fresh.unwrap_err().contains("root has a password"));

    let mut again = bench.driver.session(AT).await;
    let refused = again.inspect().await.unwrap_err();
    assert!(refused.0.contains("refused root without a password"), "{refused}");
}

#[tokio::test]
async fn an_adoption_stages_vlans_and_ports_applies_them_with_its_management_and_saves_by_confirming() {
    let bench = bench().await;
    let mut session = bench.driver.session(AT).await;
    adopt(&mut *session, 4).await.unwrap();
    // Up to its management, nothing it runs changed but its root password.
    assert!(!bench.device.runs("network", "wrenway_vlan10"), "staged alone");
    assert_eq!(bench.device.password().as_deref(), Some(PASSWORD));

    adopt_rest(&mut *session).await;
    let device = &bench.device;
    assert!(!device.pending(), "confirmed");
    assert_eq!(device.running("network", "lan_vlan", "ports"), Some(json!(["lan1:u*", "lan2:u*", "lan4:u*"])));
    assert_eq!(device.running("network", "wrenway_vlan10", "ports"), Some(json!(["lan4:t"])));
    assert_eq!(device.running("network", "wrenway_vlan99", "ports"), Some(json!(["lan4:t"])));
    assert_eq!(device.running("network", "wrenway_vlan99", "device"), Some(json!("switch")));
    assert_eq!(device.running("network", "lan", "device"), Some(json!("switch.99")));
    assert_eq!(device.running("network", "lan", "proto"), Some(json!("dhcp")));
    assert_eq!(device.running("network", "lan", "ipaddr"), None, "its fixed address dropped");
    assert!(!device.runs("dhcp", "lan"), "a switch has no DHCP server, and gets none");
    assert!(changes(device).iter().all(|l| !l.contains(" dhcp ")), "nothing of DHCP touched: {:?}", changes(device));
    let log = changes(device);
    let applied = log.iter().position(|l| l == "uci apply rollback true").expect("applied with rollback");
    assert_eq!(log.iter().filter(|l| l.starts_with("uci apply")).count(), 1, "once, everything together: {log:?}");
    assert_eq!(log.last().map(String::as_str), Some("uci confirm"), "{log:?}");
    assert!(log[..applied].iter().any(|l| l == "setPassword"));
}

async fn adopt_rest(session: &mut dyn Session) {
    session.management(INFRASTRUCTURE).await.unwrap();
    assert!(session.answers(AT, OWN).await);
    session.save(AT).await.unwrap();
}

#[tokio::test]
async fn a_failure_at_any_step_leaves_it_at_its_first_boot_settings() {
    for (fault, step) in
        [(Fault::Vlans, 1), (Fault::Ports, 2), (Fault::Password, 3), (Fault::PasswordUnanswered, 3), (Fault::Save, ALL)]
    {
        let bench = bench().await;
        bench.device.fail_at(fault);
        let mut session = bench.driver.session(AT).await;
        let (failed, why) = adopt(&mut *session, ALL).await.expect_err("it fails");
        assert_eq!(failed, step, "{fault:?}: {why}");
        assert!(session.undo(AT).await, "{fault:?}: undone");
        // What was applied OpenWrt puts back by itself unless it is confirmed.
        bench.device.time_out();
        let device = &bench.device;
        assert!(device.password().is_none_or(|p| p.is_empty()), "{fault:?}: no password");
        assert!(!device.runs("network", "wrenway_vlan10"), "{fault:?}: no VLAN of its own");
        assert_eq!(device.running("network", "lan_vlan", "ports"), Some(json!("lan1 lan2 lan3 lan4")), "{fault:?}");
        assert_eq!(device.running("network", "lan", "proto"), Some(json!("static")), "{fault:?}");
        assert_eq!(device.running("network", "lan", "device"), Some(json!("switch.1")), "{fault:?}");
        assert_eq!(bench.driver.survey(AT).await.map(|s| s.fresh), Some(Ok(())), "{fault:?}: fresh again");
    }
}

#[tokio::test]
async fn one_whose_root_session_may_not_apply_is_refused_before_any_change() {
    let bench = bench().await;
    bench.device.fail_at(Fault::NoApply);
    let mut session = bench.driver.session(AT).await;
    let refused = session.inspect().await.unwrap_err();
    assert_eq!(refused.0, "its root session may not call uci apply");
    assert!(changes(&bench.device).is_empty(), "{:?}", bench.device.log());
}

#[tokio::test]
async fn a_save_after_it_put_its_changes_back_fails_and_says_so() {
    let bench = bench().await;
    let mut session = bench.driver.session(AT).await;
    adopt(&mut *session, 5).await.unwrap();
    bench.device.time_out();
    let failed = session.save(AT).await.unwrap_err();
    assert_eq!(failed.0, "it had put its changes back already: the save came too late");
    assert_eq!(bench.device.running("network", "lan", "proto"), Some(json!("static")));
}

#[tokio::test]
async fn a_port_its_bridge_lacks_is_refused_before_it_is_staged() {
    let bench = bench().await;
    let mut session = bench.driver.session(AT).await;
    session.inspect().await.unwrap();
    session.vlans(&vlans()).await.unwrap();
    let refused = session.ports(&BTreeMap::from([(9, PortRole::Trunk)]), &[10]).await.unwrap_err();
    assert_eq!(refused.0, "its bridge has no port lan9");
}

#[test]
fn each_port_is_in_the_vlans_its_role_says() {
    let ports: Vec<String> = (1..=5).map(port_name).collect();
    assert_eq!(
        members(&ports, &roles(), 1),
        ["lan1:u*", "lan2:u*", "lan4:u*", "lan5:u*"],
        "the LAN: all but the disabled"
    );
    assert_eq!(members(&ports, &roles(), 10), ["lan4:t"], "another: the trunk, tagged");
}

#[test]
fn its_firmware_is_its_release_and_revision_and_none_for_another_system() {
    let board = json!({ "release": { "distribution": "OpenWrt", "version": "25.12.6", "revision": "r1-abc" } });
    assert_eq!(firmware_of(&board).as_deref(), Some("25.12.6 (r1-abc)"));
    assert_eq!(firmware_of(&json!({ "release": { "distribution": "Other", "version": "1" } })), None);
}

#[tokio::test]
async fn a_vlan_no_port_carries_is_staged_without_ports_as_uci_takes_no_empty_list() {
    let bench = bench().await;
    let mut session = bench.driver.session(AT).await;
    session.inspect().await.unwrap();
    session.vlans(&vlans()).await.unwrap();
    session.ports(&BTreeMap::from([(1, PortRole::Untagged)]), &[10]).await.expect("VLAN 10 without ports");
    session.management(INFRASTRUCTURE).await.unwrap();
    assert_eq!(bench.device.running("network", "wrenway_vlan10", "ports"), None);
    assert_eq!(
        bench.device.running("network", "lan_vlan", "ports"),
        Some(json!(["lan1:u*", "lan2:u*", "lan3:u*", "lan4:u*"]))
    );
}

#[tokio::test]
async fn one_laid_out_as_a_router_rather_than_a_switch_is_refused() {
    // OpenWrt's router builds bridge the ports as `br-lan`, with no bridge VLAN, the LAN on it.
    let bench = bench().await;
    bench.device.lay_out_as_a_router();
    let survey = bench.driver.survey(AT).await.expect("it answers");
    assert_eq!(
        survey.fresh,
        Err("It isn't at its first-boot settings: its interface lan isn't on VLAN 1 of a VLAN-aware bridge, as \
             OpenWrt's switch build puts it."
            .to_string())
    );
    let mut session = bench.driver.session(AT).await;
    assert!(session.inspect().await.is_err());
    assert!(changes(&bench.device).is_empty(), "{:?}", bench.device.log());
}

#[tokio::test]
async fn one_with_a_port_on_its_lan_set_since_its_first_boot_is_refused() {
    let bench = bench().await;
    bench.device.set_running("network", "lan_vlan", "ports", json!("lan1 lan2:t lan3 lan4"));
    let survey = bench.driver.survey(AT).await.expect("it answers");
    assert_eq!(
        survey.fresh,
        Err("It isn't at its first-boot settings: its port lan2:t on VLAN 1 was set since its first boot.".to_string())
    );
}

#[tokio::test]
async fn its_password_is_set_back_though_its_answer_to_it_was_lost() {
    let bench = bench().await;
    bench.device.fail_at(Fault::PasswordUnanswered);
    let mut session = bench.driver.session(AT).await;
    let (failed, _) = adopt(&mut *session, 3).await.expect_err("no answer");
    assert_eq!(failed, 3);
    assert_eq!(bench.device.password().as_deref(), Some(PASSWORD), "it took the password all the same");
    assert!(session.undo(AT).await);
    assert_eq!(bench.device.password().as_deref(), Some(""), "only the empty one signs in, as on OpenWrt");
}

#[tokio::test]
async fn one_its_management_moved_out_of_reach_gets_its_password_back_once_it_put_its_changes_back() {
    let mut bench = bench().await;
    bench.driver.rollback = Duration::from_secs(1);
    bench.device.fail_at(Fault::Unreached);
    let mut session = bench.driver.session(AT).await;
    adopt(&mut *session, 5).await.unwrap();
    bench.device.arm_rollback(Duration::from_millis(500));
    assert!(!session.answers(AT, OWN).await, "out of reach");
    assert!(session.undo(AT).await, "set back after its rollback");
    assert_eq!(bench.device.password().as_deref(), Some(""));
    assert_eq!(bench.device.running("network", "lan", "device"), Some(json!("switch.1")));
}
