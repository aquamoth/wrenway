//! The OpenWrt driver against a fake OpenWrt (`wrenway-fakes`): its ubus on the loopback.

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use serde_json::json;
use tokio::net::TcpListener;
use wrenway_adoption::{
    AdoptionPlan, Catalog, Credentials, Driver, DriverCheckReason, MacAuthSupport, MovedStation, PlacedStation,
    PortVlans, RadiusServer, Reach, ReadAuth, ReadPort, Resumed, Timing, WebPorts,
};
use wrenway_fakes::openwrt::{Fault, OpenWrt as Fake, REVISION, VERSION};

use super::*;

const AT: Ipv4Addr = Ipv4Addr::LOCALHOST;
const PASSWORD: &str = "k7mq2xv9pt4hn3wa";
const INFRASTRUCTURE: u16 = 99;

fn plan() -> AdoptionPlan {
    AdoptionPlan {
        hardware_address: "02:00:00:00:00:01".into(),
        station: Ipv4Addr::LOCALHOST,
        infrastructure_vlan: INFRASTRUCTURE,
        vlans: vec![(10, "wrenway-10".into()), (INFRASTRUCTURE, "infrastructure".into())],
        port_roles: BTreeMap::from([
            (1, PortRole::Untagged),
            (2, PortRole::Mab),
            (3, PortRole::Disabled),
            (4, PortRole::Trunk),
        ]),
        admin_password: PASSWORD.into(),
        snmp_community: None,
        started: wrenway_adoption::Timestamp::UNIX_EPOCH,
        label_password: None,
    }
}

fn factory_creds() -> Credentials {
    Credentials {
        trusted: true,
        at_factory: true,
        admin_password: None,
        snmp_community: None,
        hardware_address: "02:00:00:00:00:01".into(),
        held_by_another: false,
    }
}

fn adopted_creds(password: &str) -> Credentials {
    Credentials {
        trusted: true,
        at_factory: false,
        admin_password: Some(password.into()),
        snmp_community: None,
        hardware_address: "02:00:00:00:00:01".into(),
        held_by_another: false,
    }
}

struct Bench {
    device: Fake,
    driver: OpenWrt,
}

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

fn roles() -> BTreeMap<u32, PortRole> {
    plan().port_roles
}

fn changes(device: &Fake) -> Vec<String> {
    device.log().into_iter().filter(|l| !l.starts_with("login")).collect()
}

async fn adopt(session: &mut dyn Session, through: usize) -> Result<(), (usize, Failure)> {
    let plan = plan();
    for step in 0..=through {
        let done = match step {
            0 => session.run_step("inspect", &plan, AT).await.map(|_| ()),
            1 => session.run_step("vlans", &plan, AT).await.map(|_| ()),
            2 => session.run_step("ports", &plan, AT).await.map(|_| ()),
            3 => session.run_step("password", &plan, AT).await.map(|_| ()),
            4 => session.run_step("management", &plan, AT).await.map(|_| ()),
            5 => match session.answers(AT, &plan).await {
                true => Ok(()),
                false => Err(Failure::new("it didn't answer")),
            },
            _ => session.run_step("save", &plan, AT).await.map(|_| ()),
        };
        done.map_err(|f| (step, f))?;
    }
    Ok(())
}

const ALL: usize = 6;

#[test]
fn manifest_declares_switch_and_ap_profiles_with_wifi_capabilities() {
    let driver = OpenWrt { web: WebPorts::STANDARD, timing: Timing::REAL, rollback: OpenWrt::ROLLBACK };
    let catalog = Catalog::from_manifests(vec![driver.manifest()]);
    let (manifest, switch) = catalog.lookup_for_kind(DeviceKind::Switch, Some(MODEL_SWITCH)).unwrap();
    assert_eq!(manifest.admin_user.as_deref(), Some("root"));
    assert!(switch.tested_with("25.12.6 (r33311-981c978eff)"));
    assert!(!switch.tested_with("24.10.4 (r28959-29397011cc)"));
    assert_eq!(switch.steps.len(), 6);
    assert!(!switch.steps.iter().any(|s| s.id == "snmp"), "OpenWrt declares no SNMP step");
    assert_eq!(catalog.mac_authentication(Some(MODEL_SWITCH)), MacAuthSupport::Unsupported);
    assert_eq!(catalog.mac_authentication(Some(MODEL_AP)), MacAuthSupport::Unknown);
    assert!(catalog.wifi_capabilities(Some(MODEL_SWITCH)).is_none());
    let (_, wifi) = catalog.wifi_capabilities(Some(MODEL_AP)).unwrap();
    assert_eq!(wifi.group_vlans, FeatureSupport::Supported);
    assert_eq!(wifi.fast_handover, FeatureSupport::DependsOnDevice);
    assert!(wifi.restores_hand_edits);
    assert!(wifi.reads_clients);
}

#[tokio::test]
async fn one_at_its_first_boot_is_surveyed_fresh_on_its_release_and_nothing_is_staged() {
    let bench = bench().await;
    let read = bench.driver.read(&Reach::direct(AT), &factory_creds()).await;
    assert_eq!(read.auth, ReadAuth::Factory);
    let survey = read.survey.expect("its ubus answers");
    assert_eq!(survey.firmware, Some(format!("{VERSION} ({REVISION})")));
    assert_eq!(survey.fresh, Ok(()));
    assert!(changes(&bench.device).is_empty(), "a survey changes nothing: {:?}", bench.device.log());
}

#[tokio::test]
async fn one_whose_root_has_a_password_is_not_fresh_and_fails_its_inspection() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 3).await.unwrap();
    let read = bench.driver.read(&Reach::direct(AT), &factory_creds()).await;
    assert!(matches!(read.auth, ReadAuth::Refused(why) if why.contains("root has a password")));

    let mut again = bench.driver.session(&Reach::direct(AT)).await;
    let refused = again.run_step("inspect", &plan(), AT).await.unwrap_err();
    assert!(refused.0.contains("refused root without a password"), "{refused}");
}

#[tokio::test]
async fn an_adoption_stages_vlans_and_ports_applies_them_with_its_management_and_saves_by_confirming() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 3).await.unwrap();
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
    let plan = plan();
    session.run_step("management", &plan, AT).await.unwrap();
    assert!(session.answers(AT, &plan).await);
    session.run_step("save", &plan, AT).await.unwrap();
}

#[tokio::test]
async fn a_failure_at_any_step_leaves_it_at_its_first_boot_settings() {
    for (fault, step) in
        [(Fault::Vlans, 1), (Fault::Ports, 2), (Fault::Password, 3), (Fault::PasswordUnanswered, 3), (Fault::Save, ALL)]
    {
        let bench = bench().await;
        bench.device.fail_at(fault);
        let mut session = bench.driver.session(&Reach::direct(AT)).await;
        let (failed, why) = adopt(&mut *session, ALL).await.expect_err("it fails");
        assert_eq!(failed, step, "{fault:?}: {why}");
        assert!(session.undo(AT).await, "{fault:?}: undone");
        bench.device.time_out();
        let device = &bench.device;
        assert!(device.password().is_none_or(|p| p.is_empty()), "{fault:?}: no password");
        assert!(!device.runs("network", "wrenway_vlan10"), "{fault:?}: no VLAN of its own");
        assert_eq!(device.running("network", "lan_vlan", "ports"), Some(json!("lan1 lan2 lan3 lan4")), "{fault:?}");
        assert_eq!(device.running("network", "lan", "proto"), Some(json!("static")), "{fault:?}");
        assert_eq!(device.running("network", "lan", "device"), Some(json!("switch.1")), "{fault:?}");
        assert_eq!(
            bench.driver.read(&Reach::direct(AT), &factory_creds()).await.survey.map(|s| s.fresh),
            Some(Ok(())),
            "{fault:?}: fresh again"
        );
    }
}

#[tokio::test]
async fn one_whose_root_session_may_not_apply_is_refused_before_any_change() {
    let bench = bench().await;
    bench.device.fail_at(Fault::NoApply);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    let refused = session.run_step("inspect", &plan(), AT).await.unwrap_err();
    assert_eq!(refused.0, "its root session may not call uci apply");
    assert!(changes(&bench.device).is_empty(), "{:?}", bench.device.log());
}

#[tokio::test]
async fn a_save_after_it_put_its_changes_back_fails_and_says_so() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 4).await.unwrap();
    bench.device.time_out();
    let failed = session.run_step("save", &plan(), AT).await.unwrap_err();
    assert_eq!(failed.0, "it had put its changes back already: the save came too late");
    assert_eq!(bench.device.running("network", "lan", "proto"), Some(json!("static")));
}

#[tokio::test]
async fn a_port_its_bridge_lacks_is_refused_before_it_is_staged() {
    let bench = bench().await;
    let mut plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("inspect", &plan, AT).await.unwrap();
    session.run_step("vlans", &plan, AT).await.unwrap();
    plan.port_roles = BTreeMap::from([(9, PortRole::Trunk)]);
    let refused = session.run_step("ports", &plan, AT).await.unwrap_err();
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
    let mut plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("inspect", &plan, AT).await.unwrap();
    session.run_step("vlans", &plan, AT).await.unwrap();
    plan.port_roles = BTreeMap::from([(1, PortRole::Untagged)]);
    session.run_step("ports", &plan, AT).await.expect("VLAN 10 without ports");
    session.run_step("management", &plan, AT).await.unwrap();
    assert_eq!(bench.device.running("network", "wrenway_vlan10", "ports"), None);
    assert_eq!(
        bench.device.running("network", "lan_vlan", "ports"),
        Some(json!(["lan1:u*", "lan2:u*", "lan3:u*", "lan4:u*"]))
    );
}

#[tokio::test]
async fn one_laid_out_as_a_router_rather_than_a_switch_is_refused() {
    let bench = bench().await;
    bench.device.lay_out_as_a_router();
    let survey = bench.driver.read(&Reach::direct(AT), &factory_creds()).await.survey.expect("it answers");
    assert_eq!(
        survey.fresh,
        Err("It isn't at its first-boot settings: its interface lan isn't on VLAN 1 of a VLAN-aware bridge, as \
             OpenWrt's switch build puts it."
            .to_string())
    );
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    assert!(session.run_step("inspect", &plan(), AT).await.is_err());
    assert!(changes(&bench.device).is_empty(), "{:?}", bench.device.log());
}

#[tokio::test]
async fn one_with_a_port_on_its_lan_set_since_its_first_boot_is_refused() {
    let bench = bench().await;
    bench.device.set_running("network", "lan_vlan", "ports", json!("lan1 lan2:t lan3 lan4"));
    let survey = bench.driver.read(&Reach::direct(AT), &factory_creds()).await.survey.expect("it answers");
    assert_eq!(
        survey.fresh,
        Err("It isn't at its first-boot settings: its port lan2:t on VLAN 1 was set since its first boot.".to_string())
    );
}

#[tokio::test]
async fn its_password_is_set_back_though_its_answer_to_it_was_lost() {
    let bench = bench().await;
    bench.device.fail_at(Fault::PasswordUnanswered);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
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
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 4).await.unwrap();
    bench.device.arm_rollback(Duration::from_millis(500));
    assert!(!session.answers(AT, &plan()).await, "out of reach");
    assert!(session.undo(AT).await, "set back after its rollback");
    assert_eq!(bench.device.password().as_deref(), Some(""));
    assert_eq!(bench.device.running("network", "lan", "device"), Some(json!("switch.1")));
}

fn pin_of(device: &Fake) -> String {
    wrenway_adoption::http::fingerprint(&device.certificate())
}

#[tokio::test]
async fn one_at_its_first_boot_is_recognised_and_its_identity_key_is_pinned_changing_nothing() {
    let bench = bench().await;
    let recognised = bench.driver.recognise(&Reach::direct(AT)).await.expect("OpenWrt's switch build");
    assert_eq!(
        recognised,
        Recognised {
            model: MODEL_SWITCH.into(),
            kind: DeviceKind::Switch,
            pin: Some(pin_of(&bench.device)),
            name_prefix: None,
        }
    );
    assert_eq!(bench.device.log(), ["login taken"], "signed in with the empty password alone");
}

#[tokio::test]
async fn disabled_factory_radios_identify_a_router_build_for_ap_adoption_only() {
    let bench = bench().await;
    bench.device.lay_out_as_an_access_point();
    let reach = Reach::direct(AT);
    assert_eq!(
        bench.driver.recognise(&reach).await.unwrap(),
        Recognised {
            model: MODEL_AP.into(),
            kind: DeviceKind::AccessPoint,
            pin: Some(pin_of(&bench.device)),
            name_prefix: None,
        }
    );
    bench.device.set_running("wireless", "radio0", "disabled", json!("0"));
    assert!(bench.driver.recognise(&reach).await.is_err());
    bench.device.set_running("wireless", "radio0", "disabled", json!("1"));
    bench.device.set_running("wireless", "default_radio0", "ssid", json!("Owner network"));
    assert!(bench.driver.recognise(&reach).await.is_err());
    assert!(changes(&bench.device).is_empty());
}

#[tokio::test]
async fn failed_ap_adoption_restores_the_router_before_resetting_its_password() {
    for (fault, step) in [
        (Fault::NoApply, 0),
        (Fault::Vlans, 1),
        (Fault::Ports, 2),
        (Fault::Password, 3),
        (Fault::PasswordUnanswered, 3),
        (Fault::Save, ALL),
    ] {
        let bench = bench().await;
        bench.device.lay_out_as_an_access_point();
        bench.device.fail_at(fault);
        let mut session = bench.driver.session(&Reach::direct(AT)).await;
        let (failed, why) = adopt(&mut *session, ALL).await.unwrap_err();
        assert_eq!(failed, step, "{fault:?}: {why}");
        bench.device.time_out();
        assert!(session.undo(AT).await, "{fault:?}");
        assert!(bench.device.password().is_none_or(|p| p.is_empty()));
        assert_eq!(bench.device.running("network", "lan", "device"), Some(json!("br-lan")));
        assert_eq!(bench.device.running("dhcp", "dns", "port"), Some(json!("53")));
        assert_eq!(bench.device.running("firewall", "defaults", "forward"), Some(json!("ACCEPT")));
        assert!(!bench.device.runs("network", "wrenway_native"));
    }
}

#[tokio::test]
async fn one_close_to_its_first_boot_is_recognised_too() {
    let bench = bench().await;
    bench.device.set_running("network", "lan_vlan", "ports", json!("lan1:u* lan2 lan3 lan4:t"));
    assert!(bench.driver.recognise(&Reach::direct(AT)).await.is_ok());
}

#[tokio::test]
async fn an_openwrt_whose_root_has_a_password_or_laid_out_as_a_router_is_not_recognised() {
    let locked = bench().await;
    locked.device.set_root_password("set-by-someone");
    let why = locked.driver.recognise(&Reach::direct(AT)).await.unwrap_err();
    assert!(why.contains("root has a password"), "{why}");

    let router = bench().await;
    router.device.lay_out_as_a_router();
    let why = router.driver.recognise(&Reach::direct(AT)).await.unwrap_err();
    assert!(why.contains("switch build"), "{why}");
    assert!(changes(&router.device).is_empty());
}

#[tokio::test]
async fn something_else_at_its_address_is_not_recognised() {
    let other = TcpListener::bind((AT, 0)).await.unwrap();
    let port = other.local_addr().unwrap().port();
    tokio::spawn(async move {
        let acceptor = tokio_rustls::TlsAcceptor::from(self_signed());
        loop {
            let (stream, _) = other.accept().await.unwrap();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let Ok(mut stream) = acceptor.accept(stream).await else { return };
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer).await;
                let _ = stream.write_all(b"HTTP/1.0 200 OK\r\n\r\n<html>Router login</html>").await;
                let _ = stream.shutdown().await;
            });
        }
    });
    let mut driver = bench().await.driver;
    driver.web.https = port;
    assert!(driver.recognise(&Reach::direct(AT)).await.is_err());
}

fn self_signed() -> std::sync::Arc<rustls::ServerConfig> {
    let key = rcgen::KeyPair::generate().unwrap();
    let certificate = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap().self_signed(&key).unwrap();
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
        )
        .unwrap();
    std::sync::Arc::new(config)
}

#[tokio::test]
async fn one_that_shows_a_different_identity_key_than_its_pin_is_sent_nothing() {
    let bench = bench().await;
    let pinned = Reach { pin: Some(pin_of(&bench.device)), ..Reach::direct(AT) };
    assert_eq!(bench.driver.read(&pinned, &factory_creds()).await.auth, ReadAuth::Factory);
    bench.device.new_certificate();
    let before = bench.device.log();

    let checked = bench.driver.check(&pinned, &adopted_creds(PASSWORD)).await.unwrap_err();
    assert_eq!(checked.reason, DriverCheckReason::Pin);
    assert_eq!(bench.driver.read(&pinned, &adopted_creds(PASSWORD)).await.auth, ReadAuth::OtherPin);
    assert_eq!(bench.driver.read(&pinned, &factory_creds()).await.auth, ReadAuth::OtherPin);
    let mut session = bench.driver.session(&pinned).await;
    let refused = session.run_step("inspect", &plan(), AT).await.unwrap_err();
    assert!(refused.0.contains("different identity key"), "{refused}");
    assert_eq!(bench.device.log(), before, "not even a sign-in reached it");
}

#[tokio::test]
async fn the_password_it_takes_signs_it_in_and_another_is_refused() {
    let bench = bench().await;
    bench.device.set_root_password(PASSWORD);
    let pinned = Reach { pin: Some(pin_of(&bench.device)), ..Reach::direct(AT) };
    assert_eq!(bench.driver.check(&pinned, &adopted_creds(PASSWORD)).await, Ok(()));
    assert_eq!(bench.driver.check(&pinned, &adopted_creds("")).await.unwrap_err().reason, DriverCheckReason::Password);
    assert!(matches!(bench.driver.read(&pinned, &factory_creds()).await.auth, ReadAuth::Refused(_)));
}

#[tokio::test]
async fn a_reading_has_its_ports_their_links_its_uplink_by_a_burst_and_its_vlans() {
    let bench = bench().await;
    bench.device.busy(1, 3);
    let reading = bench.driver.read(&Reach::direct(AT), &factory_creds()).await.reading.expect("read");
    let port = |port, speed| ReadPort { port, speed_mbps: speed, both_can_mbps: None, wifi: false };
    assert_eq!(reading.ports, [port(1, Some(1000)), port(2, None), port(3, None), port(4, Some(1000))]);
    assert_eq!(reading.uplink, Some(4), "the burst came in on lan4, a little traffic on lan1");
    let vlans = reading.vlans.expect("its VLAN settings");
    let lan_alone = PortVlans { pvid: Some(1), tagged: Default::default(), untagged: [1].into() };
    assert!((1..=4).all(|p| vlans[&p] == lan_alone), "as its first boot lays them out: {vlans:?}");
    assert!(reading.learned.is_empty() && reading.neighbours.is_empty(), "no forwarding table, no LLDP");
}

#[tokio::test]
async fn a_switch_adopted_reads_with_each_ports_vlans_as_its_role_set_them() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    let reading = bench.driver.read(&Reach::direct(AT), &adopted_creds(PASSWORD)).await.reading.expect("read");
    let vlans = reading.vlans.expect("its VLAN settings");
    assert_eq!(vlans[&4].pvid, Some(1));
    assert_eq!(vlans[&4].tagged, [10, INFRASTRUCTURE].into(), "the trunk");
    assert_eq!(vlans[&4].untagged, [1].into());
    assert_eq!((vlans[&1].untagged.clone(), vlans[&1].tagged.is_empty()), ([1].into(), true), "untagged");
    assert_eq!(vlans[&3], Default::default(), "disabled: on no VLAN");
}

#[tokio::test]
async fn no_uplink_is_told_when_another_port_is_as_busy_as_the_burst() {
    let bench = bench().await;
    bench.device.chatter(2, wrenway_fakes::openwrt::PACKETS_PER_REQUEST);
    let reading = bench.driver.read(&Reach::direct(AT), &factory_creds()).await.reading.expect("read");
    assert_eq!(reading.uplink, None);
    assert_eq!(reading.ports.len(), 4, "read all the same");
}

#[tokio::test]
async fn a_busy_client_port_isnt_taken_for_the_uplink() {
    let bench = bench().await;
    bench.device.busy(1, 4000);
    let reading = bench.driver.read(&Reach::direct(AT), &factory_creds()).await.reading.expect("read");
    assert_eq!(reading.uplink, Some(4));
}

#[tokio::test]
async fn no_uplink_is_told_when_the_burst_comes_in_on_none_of_its_ports() {
    let bench = bench().await;
    bench.device.set_uplink(None);
    assert_eq!(bench.driver.read(&Reach::direct(AT), &factory_creds()).await.reading.expect("read").uplink, None);
}

#[tokio::test]
async fn one_whose_password_was_set_back_goes_back_by_itself_and_one_whose_wasnt_needs_a_factory_reset() {
    let kept = bench().await;
    kept.device.fail_at(Fault::Password);
    let mut session = kept.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 3).await.expect_err("it keeps its old password");
    assert!(session.undo(AT).await);
    assert_eq!(session.way_back(true), "it goes back to its first-boot settings.");

    let mut out = bench().await;
    out.driver.rollback = Duration::from_secs(1);
    out.device.fail_at(Fault::Unreached);
    let mut session = out.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 4).await.unwrap();
    assert!(!session.undo(AT).await, "out of reach");
    assert_eq!(out.device.password().as_deref(), Some(PASSWORD));
    assert_eq!(session.way_back(false), "try again, or factory reset it to start over.");
}

#[tokio::test]
async fn one_at_its_first_boot_password_is_tried_again_from_the_start() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    assert_eq!(session.resume(&plan()).await.unwrap(), Resumed::Reset);
}

#[tokio::test]
async fn one_whose_password_wasnt_set_back_is_staged_again_from_its_first_boot_settings() {
    let bench = bench().await;
    bench.device.set_root_password(PASSWORD);
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    assert_eq!(session.resume(&plan).await.unwrap(), Resumed::AsLeft { password: true });
    assert!(!session.done("inspect", &plan, AT).await.unwrap(), "at its first boot: checked again");
    session.run_step("inspect", &plan, AT).await.unwrap();
    assert!(!session.done("vlans", &plan, AT).await.unwrap(), "nothing staged in a new session");
    session.run_step("vlans", &plan, AT).await.unwrap();
    assert!(session.done("vlans", &plan, AT).await.unwrap());
    assert!(!session.done("ports", &plan, AT).await.unwrap());
    session.run_step("ports", &plan, AT).await.unwrap();
    assert!(session.done("password", &plan, AT).await.unwrap());
    assert!(!session.done("management", &plan, AT).await.unwrap());
    adopt_rest(&mut *session).await;
    assert_eq!(bench.device.running("network", "lan", "device"), Some(json!("switch.99")));
    assert!(changes(&bench.device).iter().all(|l| l != "setPassword"), "its password isn't set again");
}

#[tokio::test]
async fn one_set_up_and_saved_reads_back_as_done_and_one_changed_since_stops_the_retry() {
    let bench = bench().await;
    let plan = plan();
    adopt(&mut *bench.driver.session(&Reach::direct(AT)).await, ALL).await.unwrap();
    let before = changes(&bench.device).len();

    let mut again = bench.driver.session(&Reach::direct(AT)).await;
    assert_eq!(again.resume(&plan).await.unwrap(), Resumed::AsLeft { password: true });
    for step in ["inspect", "vlans", "ports", "password", "management", "save"] {
        assert!(again.done(step, &plan, AT).await.unwrap(), "{step} reads back as done");
    }
    assert_eq!(changes(&bench.device).len(), before, "nothing sent: {:?}", changes(&bench.device));

    bench.device.set_running("network", "wrenway_vlan10", "ports", json!(["lan1:t"]));
    let mut third = bench.driver.session(&Reach::direct(AT)).await;
    third.resume(&plan).await.unwrap();
    assert!(third.done("inspect", &plan, AT).await.unwrap());
    assert!(third.done("vlans", &plan, AT).await.unwrap());
    let changed = third.done("ports", &plan, AT).await.unwrap_err();
    assert!(changed.to_string().contains("changed since"), "{changed}");

    bench.device.set_running("network", "lan", "device", json!("switch.50"));
    let mut fourth = bench.driver.session(&Reach::direct(AT)).await;
    fourth.resume(&plan).await.unwrap();
    let elsewhere = fourth.done("inspect", &plan, AT).await.unwrap_err();
    assert!(elsewhere.to_string().contains("neither at its first-boot settings"), "{elsewhere}");
}

fn ports_plan(roles: BTreeMap<u32, PortRole>) -> PortsPlan {
    PortsPlan {
        vlans: vec![(10, "wrenway-10".into()), (20, "wrenway-20".into()), (INFRASTRUCTURE, "infrastructure".into())],
        infrastructure_vlan: INFRASTRUCTURE,
        port_roles: roles,
        uplink: 4,
        poe_off: Default::default(),
    }
}

fn pinned(device: &Fake) -> Reach {
    let mut reach = Reach::direct(AT);
    reach.pin = Some(pin_of(device));
    reach
}

#[tokio::test]
async fn an_adopted_switch_is_set_to_the_plan_applied_with_its_rollback_and_confirmed_once_it_answers() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    let before = bench.device.log().len();
    let mut roles = roles();
    roles.insert(2, PortRole::Trunk);
    roles.insert(3, PortRole::Untagged);
    let applied = bench
        .driver
        .configure_ports(&pinned(&bench.device), &adopted_creds(PASSWORD), &ports_plan(roles.clone()))
        .await
        .unwrap();
    assert_eq!(applied, Some(PortsApplied { changed: true }));
    let device = &bench.device;
    assert!(!device.pending(), "confirmed");
    assert_eq!(
        device.running("network", "lan_vlan", "ports"),
        Some(json!(["lan1:u*", "lan2:u*", "lan3:u*", "lan4:u*"]))
    );
    assert_eq!(device.running("network", "wrenway_vlan10", "ports"), Some(json!(["lan2:t", "lan4:t"])));
    assert_eq!(
        device.running("network", "wrenway_vlan20", "ports"),
        Some(json!(["lan2:t", "lan4:t"])),
        "a VLAN new to it"
    );
    assert_eq!(device.running("network", "wrenway_vlan99", "ports"), Some(json!(["lan2:t", "lan4:t"])));
    let log: Vec<String> = device.log()[before..].iter().filter(|l| !l.starts_with("login")).cloned().collect();
    let applied = log.iter().position(|l| l.starts_with("uci apply")).expect("applied");
    assert_eq!(log[applied], "uci apply rollback true", "{log:?}");
    assert_eq!(log.last().map(String::as_str), Some("uci confirm"), "{log:?}");

    let before = device.log().len();
    let again =
        bench.driver.configure_ports(&pinned(device), &adopted_creds(PASSWORD), &ports_plan(roles)).await.unwrap();
    assert_eq!(again, Some(PortsApplied { changed: false }), "as the plan says already");
    assert!(device.log()[before..].iter().all(|l| !l.starts_with("uci apply")), "{:?}", device.log());
}

#[tokio::test]
async fn a_port_set_by_hand_is_put_back_and_a_change_that_cuts_its_uplink_is_refused() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    bench.device.set_running("network", "wrenway_vlan10", "ports", json!(["lan1:t", "lan4:t"]));
    let applied = bench
        .driver
        .configure_ports(&pinned(&bench.device), &adopted_creds(PASSWORD), &ports_plan(roles()))
        .await
        .unwrap();
    assert_eq!(applied, Some(PortsApplied { changed: true }));
    assert_eq!(bench.device.running("network", "wrenway_vlan10", "ports"), Some(json!(["lan4:t"])), "put back");

    let mut cut = roles();
    cut.insert(4, PortRole::Untagged);
    let before = bench.device.log().len();
    let refused = bench
        .driver
        .configure_ports(&pinned(&bench.device), &adopted_creds(PASSWORD), &ports_plan(cut))
        .await
        .unwrap_err();
    assert!(refused.0.contains("port 4"), "{}", refused.0);
    assert_eq!(bench.device.log().len(), before, "nothing sent");
}

#[tokio::test]
async fn one_that_answers_nothing_once_applied_is_left_to_put_its_change_back() {
    let bench = bench().await;
    bench.device.install(&["ip-bridge", "luci-app-commands", "kmod-nft-bridge"]);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    let mut plan = ports_plan(roles());
    let reach = pinned(&bench.device);
    let creds = adopted_creds(PASSWORD);
    bench.driver.configure_ports(&reach, &creds, &plan).await.unwrap().unwrap();
    bench.device.fail_at(Fault::Unreached);
    plan.port_roles.insert(2, PortRole::Trunk);
    plan.uplink = 2;
    let failed = bench.driver.configure_ports(&reach, &creds, &plan).await.unwrap_err();
    assert!(failed.0.contains("puts them back"), "{}", failed.0);
    bench.device.time_out();
    assert_eq!(bench.device.running("firewall", "wrenway_guard", "uplink"), Some(json!("4")));
    assert_eq!(bench.device.running("network", "wrenway_vlan10", "ports"), Some(json!(["lan4:t"])), "put back");
}

#[tokio::test]
async fn one_that_doesnt_answer_is_left_for_later() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    let closed = TcpListener::bind((AT, 0)).await.unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let driver = OpenWrt { web: WebPorts { http: port, https: port }, ..bench.driver };
    let left = driver.configure_ports(&pinned(&bench.device), &adopted_creds(PASSWORD), &ports_plan(roles())).await;
    assert_eq!(left.unwrap(), None);
}

#[tokio::test]
async fn only_the_uplink_is_trusted_even_when_both_ports_are_trunks() {
    let bench = bench().await;
    bench.device.install(&["ip-bridge", "luci-app-commands", "kmod-nft-bridge"]);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    let device = &bench.device;
    let mut plan = ports_plan(roles());
    plan.port_roles.insert(2, PortRole::Trunk);
    let reach = pinned(device);
    let creds = adopted_creds(PASSWORD);
    for port in [4, 2, 2] {
        plan.uplink = port;
        assert!(bench.driver.configure_ports(&reach, &creds, &plan).await.unwrap().unwrap().changed);
        assert_eq!(
            bench.driver.read(&reach, &creds).await.reading.unwrap().guard,
            wrenway_adoption::reading::Guard::Trusted(port)
        );
        assert_eq!(device.running("firewall", "wrenway_guard", "uplink"), Some(json!(port.to_string())));
        assert!(!bench.driver.configure_ports(&reach, &creds, &plan).await.unwrap().unwrap().changed);
        if port == 2 {
            device.set_running("firewall", "wrenway_guard", "uplink", json!("4"));
        }
    }
}

#[tokio::test]
async fn an_unrelated_firewall_file_is_left_alone_even_if_the_include_remains() {
    let bench = bench().await;
    bench.device.install(&["ip-bridge", "luci-app-commands", "kmod-nft-bridge"]);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    let reach = pinned(&bench.device);
    let creds = adopted_creds(PASSWORD);
    let plan = ports_plan(roles());
    bench.driver.configure_ports(&reach, &creds, &plan).await.unwrap().unwrap();
    assert_eq!(
        bench.device.running("firewall", "wrenway", "path"),
        Some(json!("/etc/firewall.user")),
        "its guard's include"
    );
    let mut owner = bench.driver.signed_in(&reach, PASSWORD).await.unwrap();
    let path = "/etc/firewall.user";
    let other = "# Local firewall settings\n";
    owner.call(AT, "file", "write", json!({"path":path,"data":other})).await.unwrap();
    assert!(!bench.driver.configure_ports(&reach, &creds, &plan).await.unwrap().unwrap().changed);
    assert_eq!(owner.call(AT, "file", "read", json!({"path":path})).await.unwrap()["data"], other);
    assert_eq!(
        bench.driver.read(&reach, &creds).await.reading.unwrap().guard,
        wrenway_adoption::reading::Guard::Unavailable
    );
}

#[tokio::test]
async fn router_socket_joins_the_lan_and_only_the_observed_uplink_is_trusted() {
    let bench = bench().await;
    let device = &bench.device;
    // Its guard loads only with the kernel's bridge filtering (#214).
    device.install(&["ip-bridge", "luci-app-commands", "kmod-nft-bridge"]);
    device.lay_out_as_wifi_router();
    let reach = pinned(device);
    let found = bench.driver.recognise(&reach).await.unwrap();
    assert_eq!(found.model, MODEL_ROUTER);
    assert_eq!(found.name_prefix.as_deref(), Some("Router"));
    let catalog = Catalog::from_manifests(vec![bench.driver.manifest()]);
    assert!(catalog.wifi_capabilities(Some(&found.model)).is_some());
    assert_eq!(catalog.ports_support(Some(&found.model)), PortsSupport::Follows);
    let mut session = bench.driver.session(&reach).await;
    adopt(&mut *session, ALL).await.unwrap();
    assert!(!device.runs("network", "wan"));
    assert!(!device.runs("network", "wan6"));
    assert_eq!(device.running("dhcp", "lan", "ignore"), Some(json!("1")));
    assert_eq!(device.running("dhcp", "dns", "interface"), Some(json!(["loopback"])));
    assert_eq!(device.running("network", "cfg030f15", "ports"), Some(json!(["lan1", "lan2", "lan3", "lan4", "wan"])));
    assert_eq!(
        device.running("network", "wrenway_native", "ports"),
        Some(json!(["lan1:u*", "lan2:u*", "lan4:u*", "wan:u*"]))
    );
    let creds = adopted_creds(PASSWORD);
    let mut target = ports_plan(roles());
    target.port_roles.insert(5, PortRole::Trunk);
    for uplink in [4, 5] {
        device.set_uplink(Some(uplink));
        target.uplink = uplink;
        bench.driver.configure_ports(&reach, &creds, &target).await.unwrap().unwrap();
        let reading = bench.driver.read(&reach, &creds).await.reading.unwrap();
        assert_eq!(reading.uplink, Some(uplink));
        assert_eq!(reading.guard, wrenway_adoption::reading::Guard::Trusted(uplink));
        let watched = bench.driver.read_ports(&reach, &creds).await.unwrap();
        assert_eq!(watched.ports, reading.ports, "the open port panel keeps all five sockets");
        assert!(reading.vlans.unwrap()[&5].tagged.contains(&10));
        assert_eq!(device.running("network", "wrenway_vlan10", "ports"), Some(json!(["lan4:t", "wan:t"])));
    }
}

// --- The shared Wi-Fi, by group (#434) -----------------------------------------------------------

const PHONE: &str = "02:00:00:00:00:51";
const TABLET: &str = "02:00:00:00:00:52";

/// The shared Wi-Fi with the groups' VLANs 10, 20 and 30, Untrusted's 30, and each of `placed` on its.
fn house(placed: &[(&str, u16)]) -> HouseholdWifi {
    let stations = placed.iter().map(|(mac, vlan)| PlacedStation { hardware_address: mac.to_string(), vlan: *vlan });
    HouseholdWifi {
        name: "Example Home".into(),
        password: "an-example-password".into(),
        active: true,
        group_vlans: vec![10, 20, 30],
        radius: Some(RadiusServer { address: Ipv4Addr::new(192, 0, 2, 1), secret: "an-example-secret".into() }),
        stations: stations.collect(),
        default_vlan: Some(30),
        moved_stations: vec![],
    }
}

/// An adopted access point whose Wi-Fi isn't set yet, and how it is reached.
async fn an_access_point() -> (Bench, Reach) {
    let bench = bench().await;
    bench.device.lay_out_as_an_access_point();
    bench.device.set_root_password(PASSWORD);
    let reach = pinned(&bench.device);
    (bench, reach)
}

async fn set(bench: &Bench, reach: &Reach, house: &HouseholdWifi) -> WifiApplied {
    bench.driver.configure_wifi(reach, PASSWORD, house).await.unwrap().unwrap()
}

#[tokio::test]
async fn with_the_factory_wpad_each_station_is_put_on_its_groups_vlan_by_wifi_station_and_any_other_on_untrusteds() {
    let (bench, reach) = an_access_point().await;
    let network = |option: &str| bench.device.running("wireless", "default_radio0", option);

    let applied = set(&bench, &reach, &house(&[(TABLET, 20), (PHONE, 10)])).await;

    assert_eq!(applied, WifiApplied { changed: true, group_vlans: true, fast_handover: true });
    assert_eq!(bench.device.names("wireless", "wifi-station"), ["ww_s10", "ww_s20"]);
    assert_eq!(bench.device.running("wireless", "ww_s10", "mac"), Some(json!([PHONE])));
    assert_eq!(bench.device.running("wireless", "ww_s10", "vid"), Some(json!("10")));
    assert_eq!(bench.device.running("wireless", "ww_s10", "key"), Some(json!("an-example-password")));
    assert_eq!(bench.device.running("wireless", "ww_s20", "mac"), Some(json!([TABLET])));
    assert_eq!([network("macfilter"), network("maclist"), network("hostapd_bss_options")], [None, None, None]);
    assert_eq!((network("network"), network("dynamic_vlan")), (Some(json!("ww30")), Some(json!("1"))));
    assert_eq!(network("auth_server"), None, "it has no RADIUS client");
    assert_eq!(bench.device.names("wireless", "wifi-vlan"), ["ww0_10", "ww0_20"]);
    assert_eq!(bench.device.running("wireless", "ww0_10", "network"), Some(json!(["ww10"])));
    assert_eq!(bench.device.running("network", "ww_bridge30", "ports"), Some(json!(["br-lan.30"])));
    assert!(bench.driver.read(&reach, &adopted_creds(PASSWORD)).await.reading.unwrap().wifi_by_group);
}

#[tokio::test]
async fn the_station_sections_change_only_as_a_device_moves_and_take_off_only_the_moved_station_without_a_ban() {
    let (bench, reach) = an_access_point().await;
    set(&bench, &reach, &house(&[(PHONE, 10), (TABLET, 20)])).await;

    assert!(!set(&bench, &reach, &house(&[(TABLET, 20), (PHONE, 10)])).await.changed, "the same devices");
    let untrusted_too = house(&[(PHONE, 10), (TABLET, 20), ("02:00:00:00:00:53", 30), ("02:00:00:00:00:54", 99)]);
    assert!(!set(&bench, &reach, &untrusted_too).await.changed, "a new one in Untrusted changes nothing");

    let mut moved = house(&[(PHONE, 20), (TABLET, 20)]);
    moved.moved_stations = vec![MovedStation { hardware_address: PHONE.into(), ban_ms: 30_000 }];
    assert!(set(&bench, &reach, &moved).await.changed);
    assert_eq!(bench.device.names("wireless", "wifi-station"), ["ww_s20"], "empty group section removed");
    assert_eq!(bench.device.running("wireless", "ww_s20", "mac"), Some(json!([PHONE, TABLET])));
    assert!(
        bench.device.log().contains(&format!("hostapd.radio0-ap0 del_client {PHONE} ban 0")),
        "only the moved station is deauthenticated, with no ban: {:?}",
        bench.device.log()
    );

    set(&bench, &reach, &house(&[])).await;
    assert!(bench.device.names("wireless", "wifi-station").is_empty(), "UCI takes no empty list");
}

#[tokio::test]
async fn an_access_point_migrating_from_maclist_cleans_up_the_old_options() {
    let (bench, reach) = an_access_point().await;
    let network = |option: &str| bench.device.running("wireless", "default_radio0", option);
    bench.device.set_running("wireless", "default_radio0", "macfilter", json!("allow"));
    bench.device.set_running("wireless", "default_radio0", "maclist", json!([format!("{PHONE} 10")]));
    bench.device.set_running("wireless", "default_radio0", "hostapd_bss_options", json!(["macaddr_acl=0"]));

    assert!(set(&bench, &reach, &house(&[(PHONE, 10)])).await.changed);
    assert_eq!([network("macfilter"), network("maclist"), network("hostapd_bss_options")], [None, None, None]);
    assert_eq!(bench.device.names("wireless", "wifi-station"), ["ww_s10"]);
}

#[tokio::test]
async fn an_access_point_that_kept_everyone_on_the_lan_is_set_by_group_and_a_group_that_goes_takes_its_vlan() {
    let (bench, reach) = an_access_point().await;
    // As the router set it before it could do without RADIUS.
    for (option, value) in [("network", "ww1"), ("ssid", "Example Home"), ("key", "an-example-password")] {
        bench.device.set_running("wireless", "default_radio0", option, json!(value));
    }
    bench.device.set_running("wireless", "radio0", "disabled", json!("0"));
    let creds = adopted_creds(PASSWORD);
    assert!(!bench.driver.read(&reach, &creds).await.reading.unwrap().wifi_by_group);

    assert!(set(&bench, &reach, &house(&[(PHONE, 10)])).await.changed);
    assert!(bench.driver.read(&reach, &creds).await.reading.unwrap().wifi_by_group);

    let mut fewer = house(&[(PHONE, 10)]);
    fewer.group_vlans = vec![10, 30];
    set(&bench, &reach, &fewer).await;
    assert_eq!(bench.device.names("wireless", "wifi-vlan"), ["ww0_10"]);
}

#[tokio::test]
async fn without_untrusteds_vlan_nothing_is_set() {
    let (bench, reach) = an_access_point().await;
    let waiting = HouseholdWifi { default_vlan: None, ..house(&[(PHONE, 10)]) };

    let why = bench.driver.configure_wifi(&reach, PASSWORD, &waiting).await.unwrap_err();

    assert_eq!(why.to_string(), "waiting for group VLANs");
    assert!(changes(&bench.device).is_empty());
}

#[tokio::test]
async fn the_full_wpad_asks_radius_instead_and_takes_a_moved_station_off() {
    let (bench, reach) = an_access_point().await;
    let network = |option: &str| bench.device.running("wireless", "default_radio0", option);
    set(&bench, &reach, &house(&[(PHONE, 10)])).await;
    assert_eq!(bench.device.names("wireless", "wifi-station"), ["ww_s10"]);

    // Installed by hand meanwhile.
    bench.device.install(&["wpad-openssl"]);
    let mut moved = house(&[(PHONE, 10)]);
    moved.moved_stations = vec![MovedStation { hardware_address: PHONE.into(), ban_ms: 30_000 }];
    set(&bench, &reach, &moved).await;

    assert_eq!((network("auth_server"), network("dynamic_vlan")), (Some(json!("192.0.2.1")), Some(json!("2"))));
    assert_eq!([network("macfilter"), network("maclist"), network("hostapd_bss_options")], [None, None, None]);
    assert!(bench.device.names("wireless", "wifi-station").is_empty(), "wifi-station sections removed");
    assert_eq!(network("network"), Some(json!("ww_discard")));
    assert_eq!(bench.device.names("wireless", "wifi-vlan"), ["ww0_10", "ww0_20", "ww0_30"]);
    assert!(bench.device.log().contains(&format!("hostapd.radio0-ap0 del_client {PHONE} ban 30000")));
    assert!(!set(&bench, &reach, &house(&[(PHONE, 20)])).await.changed, "RADIUS knows where it is");
}

// --- Newer firmware (#416) ----------------------------------------------------------------------

#[tokio::test]
async fn an_adopted_one_takes_the_image_keeps_its_password_and_is_back_on_the_new_release() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 3).await.unwrap();
    adopt_rest(&mut *session).await;
    let pinned = Reach { pin: Some(pin_of(&bench.device)), ..Reach::direct(AT) };
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("firmware");
    std::fs::write(&file, wrenway_fakes::makers::image("openwrt", "25.12.7", &[])).unwrap();

    bench.device.fail_at(Fault::RefusesImage);
    let refused = bench.driver.install_firmware(&pinned, &adopted_creds(PASSWORD), &file).await.unwrap_err();
    assert!(refused.0.contains("refuses the image"), "{refused}");
    assert_eq!(bench.device.version(), VERSION);
    bench.device.heal(Fault::RefusesImage);

    bench.driver.install_firmware(&pinned, &adopted_creds(PASSWORD), &file).await.unwrap();
    let read = async {
        loop {
            if let Some(reading) = bench.driver.read(&pinned, &adopted_creds(PASSWORD)).await.reading {
                return reading;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let read = tokio::time::timeout(Duration::from_secs(10), read).await.expect("it comes back");
    assert_eq!(read.firmware.as_deref().map(wrenway_adoption::firmware_token), Some("25.12.7"));
    assert_eq!(bench.device.password().as_deref(), Some(PASSWORD));

    let wrong = bench.driver.install_firmware(&pinned, &adopted_creds("not-its-password"), &file).await.unwrap_err();
    assert!(wrong.was_refused(), "{wrong:?}");
}

#[tokio::test]
async fn its_packages_are_listed_once_those_being_installed_are_in() {
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 3).await.unwrap();
    adopt_rest(&mut *session).await;
    let pinned = Reach { pin: Some(pin_of(&bench.device)), ..Reach::direct(AT) };
    let creds = adopted_creds(PASSWORD);

    let changing = crate::table::changing(bench.driver.key(AT));
    let installing = changing.lock().await;
    let mut board = std::pin::pin!(bench.driver.board(&pinned, &creds));
    assert!(tokio::time::timeout(Duration::from_millis(100), &mut board).await.is_err(), "it waits");
    bench.device.install(&["ip-bridge"]);
    drop(installing);
    let board = format!("{:?}", board.await.unwrap());
    assert!(board.contains("ip-bridge"), "{board}");
}

#[tokio::test]
async fn one_that_cant_list_its_packages_gets_what_lists_them_once_there_is_a_newer_version() {
    use crate::firmware::tests::Sites;
    let bench = bench().await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, 3).await.unwrap();
    adopt_rest(&mut *session).await;
    let pinned = Reach { pin: Some(pin_of(&bench.device)), ..Reach::direct(AT) };
    let creds = adopted_creds(PASSWORD);
    let profiles = json!({ "profiles": { "generic": { "images": [
        { "filesystem": "squashfs", "name": "generic-combined.img.gz", "type": "combined" }
    ] } } });
    let sites = |versions: Value| {
        Sites::new(vec![
            (".versions.json", vec![(200, json!({ "versions_list": versions }))]),
            ("releases/25.12.7/targets/x86/64/profiles.json", vec![(200, profiles.clone())]),
        ])
    };
    let installs = |news: wrenway_adoption::FirmwareNews| -> Vec<bool> {
        news.newer.unwrap().iter().map(|release| release.installs).collect()
    };
    let asked = |bench: &Bench| bench.device.log().iter().any(|line| line.contains("install luci-app-attended"));
    bench.device.fail_at(Fault::NoPackageList);

    let none =
        bench.driver.firmware_news(&pinned, &creds, MODEL_SWITCH, Some("25.12.6"), &sites(json!(["25.12.6"]))).await;
    assert!(installs(none.unwrap()).is_empty(), "nothing newer");
    assert!(!asked(&bench), "so nothing is installed");

    let newer = sites(json!(["25.12.7", "25.12.6"]));
    let news = bench.driver.firmware_news(&pinned, &creds, MODEL_SWITCH, Some("25.12.6"), &newer).await;
    assert_eq!(installs(news.unwrap()), [true]);
    assert!(asked(&bench));
}

#[tokio::test]
async fn an_access_point_asks_a_phone_on_its_wifi_what_it_hears() {
    use wrenway_adoption::{Band, Radio};
    use wrenway_fakes::openwrt::{Phone, bssid};
    let (bench, reach) = an_access_point().await;
    bench.device.add_a_5_ghz_radio();
    set(&bench, &reach, &house(&[(PHONE, 10)])).await;
    let mine = |five| bssid("02:00:00:00:00:31", five);
    let hears = vec![(mine(false), -52), (mine(true), -60), ("06:00:00:00:00:77".to_string(), -81)];
    bench.device.on_its_wifi(BTreeMap::from([(
        PHONE.into(),
        Phone { radio: 1, signal_dbm: -61, hears: Some(hears), scans_to_join: false },
    )]));

    let mut hearing = bench.driver.hearing(&reach, PASSWORD).await.unwrap();

    assert!(bench.device.packages().contains("luci-app-commands"), "installed for it");
    let radio = |five, band| Radio { bssid: mine(five), band };
    assert_eq!(hearing.radios(), [radio(false, Band::Two), radio(true, Band::Five)]);
    let heard = hearing.hears(&PHONE.to_uppercase(), false).await.unwrap().unwrap();
    assert_eq!((heard.on, heard.signal_dbm), (mine(true), vec![-61, -61]));
    let told: Vec<(&str, i32)> = heard.told.iter().map(|t| (t.bssid.as_str(), t.signal_dbm)).collect();
    assert_eq!(told, [(mine(false).as_str(), -52), (mine(true).as_str(), -60), ("06:00:00:00:00:77", -81)]);
    assert!(heard.told.iter().all(|t| t.heard_at_us.is_some()));
    assert!(!heard.sent_off);
    let sent = hearing.hears(PHONE, true).await.unwrap().unwrap();
    assert_eq!((sent.on, sent.told, sent.sent_off), (mine(true), vec![], true));
    assert!(bench.device.log().contains(&format!("hostapd.radio1-ap0 del_client {PHONE} ban 0")));
    assert_eq!(hearing.hears(TABLET, true).await.unwrap(), None, "not on it");
    assert!(hearing.hears("x; reboot", false).await.is_err(), "no hardware address");
    assert_eq!(bench.device.running("luci", "wrenway_hearing", "param"), Some(json!("1")));
    let reading = bench.driver.read(&reach, &adopted_creds(PASSWORD)).await.reading.unwrap();
    assert_eq!(reading.stations.iter().map(|s| s.signal_dbm).collect::<Vec<_>>(), [-61]);

    // Kept as it is: the next one changes nothing.
    let asked = bench.device.log().iter().filter(|l| l.contains("uci add")).count();
    bench.driver.hearing(&reach, PASSWORD).await.unwrap();
    assert_eq!(bench.device.log().iter().filter(|l| l.contains("uci add")).count(), asked);
}

/// LuCI runs a command only when it is posted with the session's token (#501).
#[tokio::test]
async fn its_forwarding_table_is_read_and_its_speed_server_started_through_luci() {
    let bench = bench().await;
    bench.device.install(&["ip-bridge", "luci-app-commands", "kmod-nft-bridge", "iperf3"]);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    adopt(&mut *session, ALL).await.unwrap();
    let reach = pinned(&bench.device);
    bench.device.learn("02:00:00:00:00:77", 1);
    let reading = bench.driver.read(&reach, &adopted_creds(PASSWORD)).await.reading.unwrap();
    assert!(reading.forwarding_table, "{reading:?}");
    assert!(reading.learned.iter().any(|l| l.port == 1 && l.hardware_address == "02:00:00:00:00:77"), "{reading:?}");
    assert_eq!(crate::speed::serve(&bench.driver, &reach, PASSWORD).await, Ok(crate::speed::PORT));
}
