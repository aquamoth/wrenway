//! The GS1900 driver against a fake GS1900 (`wrenway-fakes`): its SNMP agent and its web UI on the
//! loopback, with the family's quirks.

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use tokio::net::{TcpListener, UdpSocket};
use wrenway_adoption::{Catalog, Driver, Inspection, MacAuthSupport, ModelSupport, Reach, Timing, WebPorts};
use wrenway_fakes::gs1900::{FACTORY_PASSWORD, Fault, Gs1900 as Fake, TESTED_FIRMWARE};
use wrenway_snmp::{Access, in_list};

use super::*;

const AT: Ipv4Addr = Ipv4Addr::LOCALHOST;
const OWN: &str = "own-community-for-tests";
const PASSWORD: &str = "k7mq2xv9pt4hn3wa";

fn inspection() -> Inspection {
    Inspection {
        hardware_address: "02:00:00:00:00:01".into(),
        station: Ipv4Addr::LOCALHOST,
        started: wrenway_adoption::Timestamp::UNIX_EPOCH,
    }
}

struct Bench {
    switch: Fake,
    driver: Gs1900,
}

async fn bench(https: bool) -> Bench {
    let switch = Fake::factory([0x02, 0, 0, 0, 0, 0x21], "GS1900-10HP", TESTED_FIRMWARE, 10, Duration::from_millis(50));
    let socket = UdpSocket::bind((AT, 0)).await.unwrap();
    let snmp_port = socket.local_addr().unwrap().port();
    tokio::spawn(switch.agent().serve(socket));
    let http = TcpListener::bind((AT, 0)).await.unwrap();
    let https_listener = TcpListener::bind((AT, 0)).await.unwrap();
    let web = WebPorts { http: http.local_addr().unwrap().port(), https: https_listener.local_addr().unwrap().port() };
    tokio::spawn(switch.clone().serve_http(http));
    if https {
        tokio::spawn(switch.clone().serve_https(https_listener));
    } else {
        drop(https_listener);
    }
    let timing = Timing {
        read_back: Duration::from_secs(2),
        poll: Duration::from_millis(20),
        answer: Duration::from_millis(400),
    };
    Bench { switch, driver: Gs1900 { snmp_port, web, timing } }
}

fn vlans() -> Vec<(u16, String)> {
    vec![(10, "wrenway-10".into()), (99, "infrastructure".into())]
}

fn roles() -> BTreeMap<u32, PortRole> {
    BTreeMap::from([(1, PortRole::Untagged), (2, PortRole::Mab), (3, PortRole::Disabled), (10, PortRole::Trunk)])
}

#[test]
fn manifest_declares_confirmed_model_and_untested_siblings() {
    let driver = Gs1900 { snmp_port: 161, web: WebPorts::STANDARD, timing: Timing::REAL };
    let catalog = Catalog::from_manifests(vec![driver.manifest()]);
    for model in ["GS1900-10HP", "GS1900-24E", "gs1900-8", " GS1900-48 "] {
        assert_eq!(catalog.mac_authentication(Some(model)), MacAuthSupport::Unsupported, "{model}");
    }
    let (_, spec) = catalog.lookup(Some("GS1900-10HP")).unwrap();
    assert_eq!(spec.support(Some("V2.90(AAZI.3) | 10/05/2026")), ModelSupport::Confirmed);
    assert_eq!(spec.support(Some("V2.80(AAZI.0) | 01/02/2024")), ModelSupport::UntestedFirmware);
    assert_eq!(spec.support(Some("V2.90(AAHH.3) | 10/05/2026")), ModelSupport::UntestedFirmware);
    assert_eq!(catalog.lldp_numeric_ports(Some("GS1900-10HP")), Some(10));

    let (_, sibling) = catalog.lookup(Some("GS1900-24E")).unwrap();
    assert_eq!(sibling.support(Some("V2.90(AAZI.3)")), ModelSupport::UntestedModel);
    assert_eq!(catalog.lldp_numeric_ports(Some("GS1900-24E")), None);
}

#[test]
fn a_port_s_memberships_follow_its_role_and_leave_the_rest_alone() {
    let roles = BTreeMap::from([(1, PortRole::Trunk), (2, PortRole::Untagged), (3, PortRole::Disabled)]);
    let mut all = vec![0u8; 128];
    all[0] = 0xff;
    all[124] = 0x01;
    let (egress, untagged) = memberships(&all, &all, &roles, 1);
    assert_eq!((egress[0], untagged[0], egress[124]), (0xff, 0xff, 0x01));
    let (egress, untagged) = memberships(&all, &all, &roles, 10);
    assert_eq!((egress[0], untagged[0]), (0b1011_1111, 0b0011_1111));
}

#[tokio::test]
async fn a_factory_switch_is_surveyed_fresh_on_its_firmware() {
    let bench = bench(true).await;
    let survey = bench.driver.survey(&Reach::direct(AT)).await.expect("it answers public");
    assert_eq!(survey.firmware.as_deref(), Some(TESTED_FIRMWARE));
    assert_eq!(survey.fresh, Ok(()));
    assert!(bench.switch.log().is_empty(), "a survey sets nothing: {:?}", bench.switch.log());
}

#[tokio::test]
async fn a_switch_with_another_vlan_or_community_is_not_fresh() {
    let bench = bench(true).await;
    bench.driver.session(&Reach::direct(AT)).await.vlans(&vlans()).await.unwrap();
    let survey = bench.driver.survey(&Reach::direct(AT)).await.unwrap();
    assert!(survey.fresh.unwrap_err().contains("VLANs besides VLAN 1"));

    let bench = bench_with_community().await;
    let survey = bench.driver.survey(&Reach::direct(AT)).await.unwrap();
    assert!(survey.fresh.unwrap_err().contains("another SNMP community"));
}

async fn bench_with_community() -> Bench {
    let bench = bench(true).await;
    bench.switch.agent().communities([(wrenway_snmp::PUBLIC, Access::ReadWrite), ("other", Access::ReadOnly)]);
    bench
}

#[tokio::test]
async fn a_whole_adoption_sets_it_up_in_order_and_saves_it_at_its_end() {
    let bench = bench(true).await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.inspect(&inspection()).await.unwrap();
    session.vlans(&vlans()).await.unwrap();
    session.ports(&roles(), &[10, 99]).await.unwrap();
    session.admin_password(PASSWORD).await.unwrap();
    session.community(OWN).await.unwrap();
    assert!(!session.answers(AT, wrenway_snmp::PUBLIC).await, "public is gone");
    assert!(session.answers(AT, OWN).await);
    let (moved_tx, mut moved) = tokio::sync::mpsc::unbounded_channel();
    bench.switch.on_management(move |vlan| {
        let _ = moved_tx.send(vlan);
    });
    session.management(99).await.unwrap();
    assert_eq!(moved.recv().await, Some(99));
    assert_eq!(bench.switch.saved().password, FACTORY_PASSWORD, "nothing saved before the save");
    session.save(AT).await.unwrap();

    let saved = bench.switch.saved();
    assert_eq!(saved.password, PASSWORD);
    assert_eq!(saved.communities, vec![(OWN.to_string(), Access::ReadOnly)]);
    assert_eq!((saved.management_vlan, saved.dhcp), (99, true));
    let vlan = |v: u16| saved.vlans.vlans[&v].clone();
    assert_eq!((vlan(10).name.as_str(), vlan(99).name.as_str()), ("wrenway-10", "infrastructure"));
    assert!(in_list(&vlan(1).untagged, 10) && in_list(&vlan(10).egress, 10) && !in_list(&vlan(10).untagged, 10));
    assert!(in_list(&vlan(99).egress, 10) && !in_list(&vlan(99).untagged, 10));
    for port in [1, 2] {
        assert!(
            in_list(&vlan(1).untagged, port) && !in_list(&vlan(10).egress, port) && !in_list(&vlan(99).egress, port)
        );
    }
    assert!(saved.vlans.down.contains(&3), "the disabled port is off");
    assert_eq!(&vlan(1).egress[124..126], &[0x01, 0xfe]);
    assert_eq!(
        bench.switch.log(),
        [
            "web: login",
            "web: login",
            "web: admin password",
            "web: login",
            "web: login",
            "web: add community",
            "web: delete public",
            "web: login",
            "web: management VLAN 99",
            "web: login",
            "web: save",
        ]
    );
}

#[tokio::test]
async fn its_web_ui_is_reached_over_https_where_it_serves_it_and_plain_http_where_not() {
    for https in [true, false] {
        let bench = bench(https).await;
        let mut session = Gs1900Session {
            at: AT,
            snmp_port: bench.driver.snmp_port,
            timing: bench.driver.timing,
            ui: web::Ui { web: Web::new(bench.driver.web, bench.driver.timing.answer) },
            password: None,
            public_gone: false,
        };
        session.admin_password(PASSWORD).await.unwrap();
        assert_eq!(session.ui.web.over_https(), Some(https));
    }
}

#[tokio::test]
async fn an_undo_before_public_is_gone_restarts_it_over_snmp_back_at_its_factory_settings() {
    let bench = bench(true).await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.vlans(&vlans()).await.unwrap();
    assert!(session.undo(AT).await);
    assert!(bench.switch.log().contains(&"snmp: restart".to_string()));
    assert_eq!(bench.switch.running().vlans.vlans.keys().copied().collect::<Vec<_>>(), [1]);
}

#[tokio::test]
async fn an_undo_after_public_is_gone_restarts_it_by_its_web_ui_with_the_new_password() {
    let bench = bench(true).await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.admin_password(PASSWORD).await.unwrap();
    session.community(OWN).await.unwrap();
    assert!(session.undo(AT).await);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(bench.switch.log().contains(&"web: restart".to_string()));
    let running = bench.switch.running();
    assert_eq!(running.password, FACTORY_PASSWORD);
    assert_eq!(running.communities, vec![(wrenway_snmp::PUBLIC.to_string(), Access::ReadWrite)]);
}

#[tokio::test]
async fn each_step_the_switch_fails_at_is_a_failure_that_says_what() {
    for (fault, said) in [
        (Fault::Vlans, "refused VLAN 10"),
        (Fault::Ports, "refused VLAN 10's ports"),
        (Fault::Password, "didn't take the new admin password"),
        (Fault::Community, "didn't answer the router's SNMP community"),
        (Fault::Save, "refused to save"),
    ] {
        let bench = bench(true).await;
        bench.switch.fail(fault);
        let mut session = bench.driver.session(&Reach::direct(AT)).await;
        let failure = async {
            session.vlans(&vlans()).await?;
            session.ports(&roles(), &[10, 99]).await?;
            session.admin_password(PASSWORD).await?;
            session.community(OWN).await?;
            session.management(99).await?;
            session.save(AT).await
        }
        .await
        .expect_err("it fails");
        assert!(failure.0.contains(said), "{fault:?}: {failure}");
        assert_eq!(bench.switch.saved().password, FACTORY_PASSWORD, "{fault:?}: nothing saved");
    }
}

#[tokio::test]
async fn an_inspection_signs_in_with_the_factory_password_and_changes_nothing() {
    let bench = bench(true).await;
    bench.driver.session(&Reach::direct(AT)).await.inspect(&inspection()).await.unwrap();
    assert_eq!(bench.switch.log(), ["web: login"]);
    assert_eq!(bench.switch.running(), bench.switch.saved(), "nothing changed");
    assert_eq!(bench.switch.running().password, FACTORY_PASSWORD);
}

#[tokio::test]
async fn one_whose_admin_password_isnt_the_factory_one_fails_its_inspection() {
    let bench = bench(true).await;
    bench.driver.session(&Reach::direct(AT)).await.admin_password(PASSWORD).await.unwrap();
    let failure = bench.driver.session(&Reach::direct(AT)).await.inspect(&inspection()).await.unwrap_err();
    assert!(failure.0.contains("refused the factory admin password"), "{failure}");
}

#[tokio::test]
async fn one_that_encodes_passwords_another_way_is_sent_no_password() {
    let bench = bench(true).await;
    bench.switch.fail(Fault::OtherEncoding);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    let failure = session.inspect(&inspection()).await.unwrap_err();
    assert!(failure.0.contains("encodes passwords another way"), "{failure}");
    let failure = session.admin_password(PASSWORD).await.unwrap_err();
    assert!(failure.0.contains("encodes passwords another way"), "{failure}");
    assert_eq!(bench.switch.log(), ["web: login", "web: login"], "no form sent");
    assert_eq!(bench.switch.running().password, FACTORY_PASSWORD);
}

#[tokio::test]
async fn a_page_whose_form_lacks_a_field_the_driver_sets_is_sent_nothing() {
    let bench = bench(true).await;
    bench.switch.fail(Fault::OtherIpPage);
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.admin_password(PASSWORD).await.unwrap();
    session.community(OWN).await.unwrap();
    let failure = session.management(99).await.unwrap_err();
    assert_eq!(
        failure.0, "its web UI's page 516 isn't as the router knows it (it has no field management_vlan)",
        "{failure}"
    );
    assert!(!bench.switch.log().iter().any(|l| l.starts_with("web: management")), "{:?}", bench.switch.log());
    assert_eq!(bench.switch.running().management_vlan, 1);
}
