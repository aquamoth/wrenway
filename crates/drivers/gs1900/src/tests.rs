//! The GS1900 driver against a fake GS1900 (`wrenway-fakes`): its SNMP agent and its web UI on the
//! loopback, with the family's quirks.

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use tokio::net::{TcpListener, UdpSocket};
use wrenway_adoption::{
    AdoptionPlan, Catalog, Credentials, Driver, MacAuthSupport, ModelSupport, Reach, ReadAuth, Resumed, Timing,
    WebPorts,
};
use wrenway_fakes::gs1900::{FACTORY_PASSWORD, Fault, Gs1900 as Fake, TESTED_FIRMWARE};
use wrenway_snmp::{Access, in_list};

use super::*;

const AT: Ipv4Addr = Ipv4Addr::LOCALHOST;
const OWN: &str = "own-community-for-tests";
const PASSWORD: &str = "k7mq2xv9pt4hn3wa";

fn plan() -> AdoptionPlan {
    AdoptionPlan {
        hardware_address: "02:00:00:00:00:21".into(),
        station: Ipv4Addr::LOCALHOST,
        infrastructure_vlan: 99,
        vlans: vec![(10, "wrenway-10".into()), (99, "infrastructure".into())],
        port_roles: BTreeMap::from([
            (1, PortRole::Untagged),
            (2, PortRole::Mab),
            (3, PortRole::Disabled),
            (10, PortRole::Trunk),
        ]),
        admin_password: PASSWORD.into(),
        snmp_community: Some(OWN.into()),
        started: wrenway_adoption::Timestamp::UNIX_EPOCH,
        label_password: None,
    }
}

fn trusted_creds() -> Credentials {
    Credentials {
        trusted: true,
        at_factory: false,
        admin_password: None,
        snmp_community: Some(OWN.into()),
        hardware_address: "02:00:00:00:00:21".into(),
        held_by_another: false,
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

#[test]
fn manifest_declares_confirmed_model_and_untested_siblings() {
    let driver = Gs1900 { snmp_port: 161, web: WebPorts::STANDARD, timing: Timing::REAL };
    let catalog = Catalog::from_manifests(vec![driver.manifest()]);
    for model in ["GS1900-10HP", "GS1900-24E", "gs1900-8", " GS1900-48 "] {
        assert_eq!(catalog.mac_authentication(Some(model)), MacAuthSupport::Unsupported, "{model}");
    }
    let (_, spec) = catalog.lookup(Some("GS1900-10HP")).unwrap();
    assert_eq!(spec.support(Some("V2.90(AAZI.3) | 10/05/2026"), false), ModelSupport::Confirmed);
    assert_eq!(spec.support(Some("V2.80(AAZI.0) | 01/02/2024"), false), ModelSupport::UntestedFirmware);
    assert_eq!(spec.support(Some("V2.90(AAHH.3) | 10/05/2026"), false), ModelSupport::UntestedFirmware);
    assert_eq!(catalog.lldp_numeric_ports(Some("GS1900-10HP")), Some(10));
    assert_eq!(spec.steps.len(), 7);

    let (_, sibling) = catalog.lookup(Some("GS1900-24E")).unwrap();
    assert_eq!(sibling.support(Some("V2.90(AAZI.3)"), false), ModelSupport::UntestedModel);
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
    let read = bench.driver.read(&Reach::direct(AT), &trusted_creds()).await;
    assert_eq!(read.auth, ReadAuth::Factory);
    let survey = read.survey.expect("it answers public");
    assert_eq!(survey.firmware.as_deref(), Some(TESTED_FIRMWARE));
    assert_eq!(survey.fresh, Ok(()));
    assert!(bench.switch.log().is_empty(), "a survey sets nothing: {:?}", bench.switch.log());
}

#[tokio::test]
async fn a_switch_with_another_vlan_or_community_is_not_fresh() {
    let bench = bench(true).await;
    let plan = plan();
    bench.driver.session(&Reach::direct(AT)).await.run_step("vlans", &plan, AT).await.unwrap();
    let survey = bench.driver.read(&Reach::direct(AT), &trusted_creds()).await.survey.unwrap();
    assert!(survey.fresh.unwrap_err().contains("VLANs besides VLAN 1"));

    let bench = bench_with_community().await;
    let survey = bench.driver.read(&Reach::direct(AT), &trusted_creds()).await.survey.unwrap();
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
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("inspect", &plan, AT).await.unwrap();
    session.run_step("vlans", &plan, AT).await.unwrap();
    session.run_step("ports", &plan, AT).await.unwrap();
    session.run_step("password", &plan, AT).await.unwrap();
    session.run_step("snmp", &plan, AT).await.unwrap();
    let public_plan = AdoptionPlan { snmp_community: Some(wrenway_snmp::PUBLIC.into()), ..plan.clone() };
    assert!(!session.answers(AT, &public_plan).await, "public is gone");
    assert!(session.answers(AT, &plan).await);
    let (moved_tx, mut moved) = tokio::sync::mpsc::unbounded_channel();
    bench.switch.on_management(move |vlan| {
        let _ = moved_tx.send(vlan);
    });
    session.run_step("management", &plan, AT).await.unwrap();
    assert_eq!(moved.recv().await, Some(99));
    assert_eq!(bench.switch.saved().password, FACTORY_PASSWORD, "nothing saved before the save");
    session.run_step("save", &plan, AT).await.unwrap();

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
async fn its_certificate_is_pinned_at_first_contact() {
    let bench = bench(true).await;
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    assert_eq!(session.pinned(), None);
    session.run_step("inspect", &plan(), AT).await.unwrap();
    assert!(session.pinned().is_some());
    assert!(bench.driver.manifest().requires_pin, "without its pin, it is sent no password");
}

#[tokio::test]
async fn a_switch_that_serves_no_https_is_never_reached_over_plain_http() {
    // Its plain HTTP answers, as a real one's does beside its HTTPS.
    let bench = bench(false).await;
    for step in ["inspect", "password"] {
        let mut session = bench.driver.session(&Reach::direct(AT)).await;
        session.run_step(step, &plan(), AT).await.expect_err(step);
        assert_eq!(session.pinned(), None);
    }
    assert!(bench.switch.log().is_empty(), "nothing was sent: {:?}", bench.switch.log());
    assert_eq!(bench.switch.running().password, FACTORY_PASSWORD);
}

#[tokio::test]
async fn a_handshake_too_slow_to_finish_isnt_followed_by_plain_http() {
    let mut bench = bench(true).await;
    // Takes the connection and says nothing, as a busy switch does.
    let stalled = TcpListener::bind((AT, 0)).await.unwrap();
    bench.driver.web.https = stalled.local_addr().unwrap().port();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("password", &plan(), AT).await.expect_err("it times out");
    assert!(bench.switch.log().is_empty(), "nothing was sent: {:?}", bench.switch.log());
}

#[tokio::test]
async fn an_undo_before_public_is_gone_restarts_it_over_snmp_back_at_its_factory_settings() {
    let bench = bench(true).await;
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("vlans", &plan, AT).await.unwrap();
    assert!(session.undo(AT).await);
    assert!(bench.switch.log().contains(&"snmp: restart".to_string()));
    assert_eq!(bench.switch.running().vlans.vlans.keys().copied().collect::<Vec<_>>(), [1]);
}

#[tokio::test]
async fn an_undo_after_public_is_gone_restarts_it_by_its_web_ui_with_the_new_password() {
    let bench = bench(true).await;
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("password", &plan, AT).await.unwrap();
    session.run_step("snmp", &plan, AT).await.unwrap();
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
        let plan = plan();
        let mut session = bench.driver.session(&Reach::direct(AT)).await;
        let failure = async {
            for step in ["vlans", "ports", "password", "snmp", "management", "save"] {
                session.run_step(step, &plan, AT).await?;
            }
            Ok::<_, Failure>(())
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
    bench.driver.session(&Reach::direct(AT)).await.run_step("inspect", &plan(), AT).await.unwrap();
    assert_eq!(bench.switch.log(), ["web: login"]);
    assert_eq!(bench.switch.running(), bench.switch.saved(), "nothing changed");
    assert_eq!(bench.switch.running().password, FACTORY_PASSWORD);
}

#[tokio::test]
async fn one_whose_admin_password_isnt_the_factory_one_fails_its_inspection() {
    let bench = bench(true).await;
    let plan = plan();
    bench.driver.session(&Reach::direct(AT)).await.run_step("password", &plan, AT).await.unwrap();
    let failure = bench.driver.session(&Reach::direct(AT)).await.run_step("inspect", &plan, AT).await.unwrap_err();
    assert!(failure.0.contains("refused the factory admin password"), "{failure}");
}

#[tokio::test]
async fn one_that_encodes_passwords_another_way_is_sent_no_password() {
    let bench = bench(true).await;
    bench.switch.fail(Fault::OtherEncoding);
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    let failure = session.run_step("inspect", &plan, AT).await.unwrap_err();
    assert!(failure.0.contains("encodes passwords another way"), "{failure}");
    let failure = session.run_step("password", &plan, AT).await.unwrap_err();
    assert!(failure.0.contains("encodes passwords another way"), "{failure}");
    assert_eq!(bench.switch.log(), ["web: login", "web: login"], "no form sent");
    assert_eq!(bench.switch.running().password, FACTORY_PASSWORD);
}

#[tokio::test]
async fn a_page_whose_form_lacks_a_field_the_driver_sets_is_sent_nothing() {
    let bench = bench(true).await;
    bench.switch.fail(Fault::OtherIpPage);
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("password", &plan, AT).await.unwrap();
    session.run_step("snmp", &plan, AT).await.unwrap();
    let failure = session.run_step("management", &plan, AT).await.unwrap_err();
    assert_eq!(
        failure.0, "its web UI's page 516 isn't as the router knows it (it has no field management_vlan)",
        "{failure}"
    );
    assert!(!bench.switch.log().iter().any(|l| l.starts_with("web: management")), "{:?}", bench.switch.log());
    assert_eq!(bench.switch.running().management_vlan, 1);
}

#[tokio::test]
async fn one_its_undo_restarted_is_tried_again_from_its_factory_settings() {
    let bench = bench(true).await;
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    session.run_step("vlans", &plan, AT).await.unwrap();
    assert!(session.undo(AT).await);

    let mut again = bench.driver.session(&Reach::direct(AT)).await;
    assert_eq!(again.resume(&plan).await.unwrap(), Resumed::Reset);
}

#[tokio::test]
async fn one_that_couldnt_be_restarted_is_tried_again_from_where_it_stopped() {
    let bench = bench(true).await;
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    for step in ["inspect", "vlans", "ports", "password", "snmp"] {
        session.run_step(step, &plan, AT).await.unwrap();
    }
    let before = bench.switch.log().len();

    let mut again = bench.driver.session(&Reach::direct(AT)).await;
    assert_eq!(again.resume(&plan).await.unwrap(), Resumed::AsLeft { password: true });
    for step in ["inspect", "vlans", "ports", "password", "snmp"] {
        assert!(again.done(step, &plan, AT).await.unwrap(), "{step} reads back as done");
    }
    assert!(!again.done("management", &plan, AT).await.unwrap(), "its management is where it came");
    again.run_step("management", &plan, AT).await.unwrap();
    again.run_step("save", &plan, AT).await.unwrap();
    let saved = bench.switch.saved();
    assert_eq!((saved.password.as_str(), saved.management_vlan), (PASSWORD, 99));
    let sent: Vec<_> = bench.switch.log()[before..].iter().filter(|l| *l != "web: login").cloned().collect();
    assert_eq!(sent, ["web: management VLAN 99", "web: save"], "nothing done is sent again");
}

#[tokio::test]
async fn a_retry_stops_at_what_it_can_t_tell_was_done() {
    let bench = bench(true).await;
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    for step in ["inspect", "vlans", "ports", "password"] {
        session.run_step(step, &plan, AT).await.unwrap();
    }
    // The router's community added, but public not yet removed.
    bench.switch.agent().communities([(wrenway_snmp::PUBLIC, Access::ReadWrite), (OWN, Access::ReadOnly)]);
    let mut again = bench.driver.session(&Reach::direct(AT)).await;
    assert_eq!(again.resume(&plan).await.unwrap(), Resumed::AsLeft { password: true });
    assert!(again.done("ports", &plan, AT).await.unwrap());
    let half = again.done("snmp", &plan, AT).await.unwrap_err();
    assert!(half.to_string().contains("half set"), "{half}");

    // Its management moved by hand onto another VLAN than the plan's.
    let moved = AdoptionPlan { infrastructure_vlan: 50, ..plan.clone() };
    session.run_step("management", &plan, AT).await.unwrap();
    let elsewhere = again.done("management", &moved, AT).await.unwrap_err();
    assert!(elsewhere.to_string().contains("another VLAN"), "{elsewhere}");

    // Signed in to with neither the router's password nor its factory one.
    let other = AdoptionPlan { admin_password: "another-password-1".into(), ..plan };
    let mut third = bench.driver.session(&Reach::direct(AT)).await;
    assert!(third.resume(&other).await.is_err());
}

/// What the router kept of a switch it adopted, as the core hands it to its driver.
fn kept_creds() -> Credentials {
    Credentials { admin_password: Some(PASSWORD.into()), ..trusted_creds() }
}

/// A switch adopted as `plan()` says, up to its management: the router's community alone, read-only,
/// and its new admin password.
async fn adopted() -> Bench {
    let bench = bench(true).await;
    let plan = plan();
    let mut session = bench.driver.session(&Reach::direct(AT)).await;
    for step in ["inspect", "vlans", "ports", "password", "snmp"] {
        session.run_step(step, &plan, AT).await.unwrap();
    }
    bench
}

fn ports_plan(roles: &[(u32, PortRole)]) -> PortsPlan {
    PortsPlan {
        vlans: vec![(10, "wrenway-10".into()), (20, "wrenway-20".into()), (99, "infrastructure".into())],
        infrastructure_vlan: 99,
        port_roles: roles.iter().copied().collect(),
        uplink: 10,
        poe_off: Default::default(),
    }
}

#[tokio::test]
async fn an_adopted_switch_is_set_to_the_plan_through_a_community_that_writes_only_while_it_does() {
    let bench = adopted().await;
    let before = bench.switch.log().len();
    // An access point on port 2 now, port 3 no longer behind the Black hole, and a new group's VLAN.
    let plan =
        ports_plan(&[(1, PortRole::Untagged), (2, PortRole::Trunk), (3, PortRole::Untagged), (10, PortRole::Trunk)]);
    let applied = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &plan).await.unwrap();
    assert_eq!(applied, Some(PortsApplied { changed: true }));

    let saved = bench.switch.saved();
    assert_eq!(saved.communities, vec![(OWN.to_string(), Access::ReadOnly)], "the one that wrote is gone");
    let vlan = |v: u16| saved.vlans.vlans[&v].clone();
    assert_eq!(vlan(20).name, "wrenway-20");
    for v in [10, 20, 99] {
        assert!(in_list(&vlan(v).egress, 2) && !in_list(&vlan(v).untagged, 2), "port 2 a trunk on VLAN {v}");
        assert!(in_list(&vlan(v).egress, 10) && !in_list(&vlan(v).untagged, 10), "the uplink keeps VLAN {v}");
    }
    assert!(in_list(&vlan(1).untagged, 2) && in_list(&vlan(1).untagged, 3));
    assert!(!saved.vlans.down.contains(&3), "port 3 is on again");
    assert_eq!(
        bench.switch.log()[before..],
        ["web: login", "web: add community", "web: delete a community", "web: save"],
        "signed in once, the community it wrote with added and deleted, then saved"
    );

    // As the plan says: read with its own community alone, nothing signed in to.
    let before = bench.switch.log().len();
    let again = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &plan).await.unwrap();
    assert_eq!(again, Some(PortsApplied { changed: false }));
    assert_eq!(bench.switch.log().len(), before);
}

#[tokio::test]
async fn an_adopted_switch_s_poe_is_turned_off_and_on_per_port_as_the_plan_says_and_saved() {
    let bench = adopted().await;
    let roles = [(1, PortRole::Untagged), (2, PortRole::Untagged), (3, PortRole::Untagged), (10, PortRole::Trunk)];
    bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &ports_plan(&roles)).await.unwrap();
    assert_eq!(bench.switch.poe_ports(), (1..=8).collect(), "a GS1900-10HP has PoE on ports 1 to 8");
    assert!(bench.switch.saved().poe_off.is_empty(), "on, as it comes");

    let before = bench.switch.log().len();
    let off = PortsPlan { poe_off: [3, 9].into(), ..ports_plan(&roles) };
    let applied = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &off).await.unwrap();
    assert_eq!(applied, Some(PortsApplied { changed: true }));
    assert_eq!(bench.switch.saved().poe_off, [3].into(), "port 9 has no PoE, so it is left alone");
    assert_eq!(
        bench.switch.log()[before..],
        ["web: login", "web: PoE off on port 3", "web: save"],
        "a PoE-only change adds no write community"
    );
    let read = wrenway_adoption::snmp::read_own(AT, bench.driver.snmp_port, Duration::from_secs(1), OWN).await.unwrap();
    assert_eq!(read.poe.len(), 8);
    assert_eq!(read.poe[&3], wrenway_adoption::Poe { on: false, power: wrenway_adoption::PoePower::Off, class: None });

    // As the plan says: nothing is sent.
    let before = bench.switch.log().len();
    let again = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &off).await.unwrap();
    assert_eq!((again, bench.switch.log().len()), (Some(PortsApplied { changed: false }), before));

    // Back on, and a device that takes power is powered.
    bench.switch.plug_powered(3, Some(4));
    let before = bench.switch.log().len();
    bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &ports_plan(&roles)).await.unwrap();
    assert_eq!(
        bench.switch.log()[before..],
        ["web: login", "web: PoE on on port 3", "web: save"],
        "turning PoE back on adds no write community either"
    );
    assert!(bench.switch.saved().poe_off.is_empty());
    let read = wrenway_adoption::snmp::read_own(AT, bench.driver.snmp_port, Duration::from_secs(1), OWN).await.unwrap();
    assert_eq!(
        read.poe[&3],
        wrenway_adoption::Poe { on: true, power: wrenway_adoption::PoePower::Delivering, class: Some(4) }
    );
    assert_eq!(read.poe[&4].power, wrenway_adoption::PoePower::Searching);
}

#[tokio::test]
async fn a_poe_only_change_cleans_up_a_leftover_write_community_without_adding_a_new_one() {
    let bench = adopted().await;
    let roles = [(1, PortRole::Untagged), (2, PortRole::Untagged), (3, PortRole::Untagged), (10, PortRole::Trunk)];
    bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &ports_plan(&roles)).await.unwrap();
    // Simulate a previous follow run cut short before it deleted its temporary write community.
    bench.switch.agent().communities([(OWN, Access::ReadOnly), ("wrenwayw0123456789ab", Access::ReadWrite)]);

    let before = bench.switch.log().len();
    let off = PortsPlan { poe_off: [3].into(), ..ports_plan(&roles) };
    let applied = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &off).await.unwrap();
    assert_eq!(applied, Some(PortsApplied { changed: true }));
    assert_eq!(
        bench.switch.log()[before..],
        ["web: login", "web: delete a community", "web: PoE off on port 3", "web: save"],
    );
    assert_eq!(bench.switch.saved().communities, vec![(OWN.to_string(), Access::ReadOnly)]);
    assert_eq!(bench.switch.saved().poe_off, [3].into());
}

#[tokio::test]
async fn a_port_and_poe_change_together_adds_and_removes_its_write_community_and_sets_both() {
    let bench = adopted().await;
    let initial = [(1, PortRole::Untagged), (2, PortRole::Untagged), (3, PortRole::Untagged), (10, PortRole::Trunk)];
    bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &ports_plan(&initial)).await.unwrap();

    let before = bench.switch.log().len();
    let combined = PortsPlan {
        poe_off: [3].into(),
        ..ports_plan(&[(1, PortRole::Untagged), (2, PortRole::Trunk), (3, PortRole::Untagged), (10, PortRole::Trunk)])
    };
    let applied = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &combined).await.unwrap();
    assert_eq!(applied, Some(PortsApplied { changed: true }));
    assert_eq!(
        bench.switch.log()[before..],
        ["web: login", "web: add community", "web: PoE off on port 3", "web: delete a community", "web: save"],
    );
    let saved = bench.switch.saved();
    assert_eq!(saved.communities, vec![(OWN.to_string(), Access::ReadOnly)]);
    assert_eq!(saved.poe_off, [3].into());
    for v in [10, 20, 99] {
        let vlan = &saved.vlans.vlans[&v];
        assert!(in_list(&vlan.egress, 2) && !in_list(&vlan.untagged, 2), "port 2 a trunk on VLAN {v}");
    }
}

#[tokio::test]
async fn a_port_change_does_not_stall_for_the_full_answer_timeout_after_deleting_the_write_community() {
    let mut bench = adopted().await;
    let initial = [(1, PortRole::Untagged), (2, PortRole::Untagged), (3, PortRole::Untagged), (10, PortRole::Trunk)];
    bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &ports_plan(&initial)).await.unwrap();
    // Use the real 5-second answer timeout: confirming the deleted write community no longer
    // answers must use a short probe timeout rather than waiting out the full 5 seconds.
    bench.driver.timing = Timing::REAL;

    let started = std::time::Instant::now();
    let changed =
        ports_plan(&[(1, PortRole::Untagged), (2, PortRole::Trunk), (3, PortRole::Untagged), (10, PortRole::Trunk)]);
    let applied = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &changed).await.unwrap();
    assert_eq!(applied, Some(PortsApplied { changed: true }));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "took {:?}, should not stall on the 5 s answer timeout",
        started.elapsed()
    );
    assert_eq!(bench.switch.saved().communities, vec![(OWN.to_string(), Access::ReadOnly)]);
}

#[tokio::test]
async fn poe_the_switch_doesnt_turn_off_fails_saying_which_port_and_saves_nothing() {
    let bench = adopted().await;
    let roles = [(1, PortRole::Untagged), (10, PortRole::Trunk)];
    bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &ports_plan(&roles)).await.unwrap();
    bench.switch.fail(Fault::Poe);
    let off = PortsPlan { poe_off: [1].into(), ..ports_plan(&roles) };
    let refused = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &off).await.unwrap_err();
    assert!(refused.0.contains("it didn't turn PoE off on port 1"), "{refused}");
    assert!(bench.switch.running().poe_off.is_empty());
    assert!(
        !bench.switch.running().communities.iter().any(|(c, _)| c != OWN),
        "the community it wrote with is gone all the same"
    );
}

#[tokio::test]
async fn poe_is_set_by_the_real_poe_pages_as_a_browser_sends_them_since_snmp_may_not_write_it() {
    let bench = adopted().await;
    let mut ui = web::Ui { web: Web::https_only(bench.driver.web, bench.driver.timing.answer) };
    assert!(ui.login(AT, PASSWORD, bench.driver.timing.read_back).await.unwrap());
    let real = |page: &str| page.replace(&web::field_value(page, "XSSID").unwrap(), "0123456789ABCDEF0123456789ABCDEF");
    let (page, _) = ui.page(AT, 773).await.unwrap();
    assert_eq!(real(&page), include_str!("../pages/v2.90-aazi.3/773-poe-ports.html"));
    // Port 3 ticked, and Edit, whose script submits the form without a button.
    let list = web::form_on(&page, 773, 774).unwrap();
    let edit = ui.submit(AT, 773, &list, &[("port", "3")], None).await.unwrap().unwrap();
    assert_eq!(real(&edit), include_str!("../pages/v2.90-aazi.3/774-poe-port-edit.html"));
    // As the switch took them by hand: the limit by class, so no power limit.
    let form = web::form_on(&edit, 774, 775).unwrap();
    let token = web::field_value(&edit, "XSSID").unwrap();
    let by_hand: Vec<(String, String)> = [
        ("XSSID", token.as_str()),
        ("portlist", "3"),
        ("state", "0"),
        ("portPriority", "3"),
        ("portPowerMode", "3"),
        ("portRangeDetection", "0"),
        ("portLimitMode", "0"),
        ("poeTimeRange", "20"),
        ("cmd", "775"),
        ("sysSubmit", "Apply"),
    ]
    .map(|(n, v)| (n.to_string(), v.to_string()))
    .into();
    assert_eq!(
        crate::ports::poe_edit(&form, false).unwrap(),
        by_hand,
        "every field as the page gave it, but the disabled one"
    );

    // Over SNMP it is read-only, even with a community that may write, as the real one's.
    bench.switch.agent().communities([("writer", wrenway_snmp::Access::ReadWrite)]);
    let at = std::net::SocketAddr::from((AT, bench.driver.snmp_port));
    let writer = wrenway_snmp::Client::connect(at, "writer", Duration::from_secs(1)).await.unwrap();
    let admin = wrenway_snmp::Oid::new(wrenway_snmp::mib::PETH_PSE_PORT_ADMIN_ENABLE).child(&[1, 3]);
    let off = wrenway_snmp::Value::Integer(wrenway_snmp::mib::FALSE);
    assert!(matches!(writer.set(&[(admin, off)]).await, Err(wrenway_snmp::Error::Status(17))), "notWritable");
    assert!(bench.switch.running().poe_off.is_empty());
}

#[tokio::test]
async fn the_fake_s_communities_add_page_is_the_real_one() {
    let bench = adopted().await;
    let mut ui = web::Ui { web: Web::https_only(bench.driver.web, bench.driver.timing.answer) };
    assert!(ui.login(AT, PASSWORD, bench.driver.timing.read_back).await.unwrap());
    let (page, _) = ui.page(AT, 2572).await.unwrap();
    let add = web::form_on(&page, 2572, 2573).unwrap();
    let page = ui.submit(AT, 2572, &add, &[], web::pressed(&add)).await.unwrap().unwrap();
    let token = web::field_value(&page, "XSSID").unwrap();
    let real = include_str!("../pages/v2.90-aazi.3/2573-community-add.html");
    assert_eq!(page.replace(&token, "0123456789ABCDEF0123456789ABCDEF"), real);
}

#[tokio::test]
async fn a_change_that_takes_its_management_off_its_uplink_is_refused_before_anything_is_sent() {
    let bench = adopted().await;
    let before = bench.switch.log().len();
    let plan = ports_plan(&[(2, PortRole::Trunk), (10, PortRole::Untagged)]);
    let refused = bench.driver.configure_ports(&Reach::direct(AT), &kept_creds(), &plan).await.unwrap_err();
    assert!(refused.0.contains("port 10 is its way to the router"), "{refused}");
    assert_eq!(bench.switch.log().len(), before);
}

#[tokio::test]
async fn one_that_doesnt_answer_is_left_for_later_and_one_that_refuses_its_password_fails() {
    let bench = adopted().await;
    let plan = ports_plan(&[(2, PortRole::Trunk), (10, PortRole::Trunk)]);
    let silent = Gs1900 { snmp_port: unused_udp_port().await, ..bench.driver };
    assert_eq!(silent.configure_ports(&Reach::direct(AT), &kept_creds(), &plan).await, Ok(None));

    let bench = adopted().await;
    let wrong = Credentials { admin_password: Some("not-its-password".into()), ..trusted_creds() };
    let refused = bench.driver.configure_ports(&Reach::direct(AT), &wrong, &plan).await.unwrap_err();
    assert!(refused.0.contains("refused the admin password"), "{refused}");
}

async fn unused_udp_port() -> u16 {
    UdpSocket::bind((AT, 0)).await.unwrap().local_addr().unwrap().port()
}

#[tokio::test]
async fn an_adopted_switch_s_ports_are_read_lightly_with_the_routers_community() {
    let bench = adopted().await;
    bench.switch.agent().set_octets(2, 5_000_000_000, 77);
    bench.switch.plug_powered(2, Some(3));

    let read = bench.driver.read_ports(&Reach::direct(AT), &kept_creds()).await.unwrap();
    assert!(bench.driver.reads_ports());
    assert_eq!(read.ports.len(), 10);
    assert_eq!(read.octets[&2], wrenway_adoption::Octets { received: 5_000_000_000, sent: 77, wraps: false });
    assert_eq!(read.poe[&2].power, wrenway_adoption::PoePower::Delivering);

    // As its full read: `public` once it doesn't answer the router's, which it no longer answers.
    let untrusted = Credentials { trusted: false, ..kept_creds() };
    assert_eq!(bench.driver.read_ports(&Reach::direct(AT), &untrusted).await, None);
}

// --- Newer firmware (#416) ----------------------------------------------------------------------

/// Zyxel's zip with the image of `holds`, in a folder of its own.
fn zyxels_file(holds: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let makers = wrenway_fakes::makers::Makers::in_folder(&folder.path().join("makers")).unwrap();
    makers.zyxel_holding("GS1900-10HP", "V2.90(AAZI.4)", "November 11, 2026", holds).unwrap();
    let published = folder.path().join("makers/download.zyxel.com/GS1900-10HP/firmware");
    let zip = std::fs::read_dir(published).unwrap().next().unwrap().unwrap().path();
    let file = folder.path().join("firmware");
    std::fs::rename(zip, &file).unwrap();
    (folder, file)
}

async fn runs(bench: &Bench) -> String {
    let read = bench.driver.read(&Reach::direct(AT), &kept_creds()).await;
    wrenway_adoption::firmware_token(&read.reading.unwrap().firmware.unwrap()).to_string()
}

#[tokio::test]
async fn an_adopted_switch_takes_zyxels_image_beside_the_one_it_runs_and_restarts_into_it_with_its_password() {
    let bench = adopted().await;
    bench.switch.save("test");
    for (version, partition) in [("V2.90(AAZI.4)", 0), ("V2.90(AAZI.5)", 1)] {
        let (_folder, file) = zyxels_file(version);
        let before = bench.switch.log().len();
        bench.driver.install_firmware(&Reach::direct(AT), &kept_creds(), &file).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let image = format!("web: image {partition}");
        assert_eq!(
            bench.switch.log()[before..],
            ["web: login", &image, "web: next image", "web: restart", "power cycle"]
        );
        assert_eq!(runs(&bench).await, version);
        assert_eq!(bench.switch.running().password, PASSWORD);
    }
}

#[tokio::test]
async fn an_image_the_switch_refuses_or_that_isnt_for_it_leaves_it_on_the_one_it_runs() {
    let bench = adopted().await;
    let before = runs(&bench).await;
    let install = async |creds: &Credentials, holds: &str| {
        let (_folder, file) = zyxels_file(holds);
        bench.driver.install_firmware(&Reach::direct(AT), creds, &file).await.unwrap_err()
    };
    let other = install(&kept_creds(), "V2.90(AAHI.4)").await;
    assert!(other.0.contains("isn't one for it"), "{other}");
    let wrong = Credentials { admin_password: Some("not-its-password".into()), ..kept_creds() };
    assert!(install(&wrong, "V2.90(AAZI.4)").await.was_refused());
    bench.switch.fail(Fault::RefusesImage);
    let refused = install(&kept_creds(), "V2.90(AAZI.4)").await;
    assert!(refused.0.contains("refused the image"), "{refused}");
    assert!(!bench.switch.log().iter().any(|did| did == "web: next image" || did == "web: restart"));
    assert_eq!(runs(&bench).await, before);
}
