//! The engine's tests: a check covers every step the router can read back (#199), not only what SNMP
//! answers: the ports' VLAN settings and where the management answers the box.

use std::{collections::BTreeMap, sync::Mutex};

use crate::{
    readings::{ItemReading, Learned, PortVlans, ReadPort},
    resources::{Check, CheckReason},
};

use super::*;

const HALL: &str = "02:00:00:00:00:15";
const DESKTOP: &str = "02:00:00:00:00:31";
const TABLET: &str = "02:00:00:00:00:32";

/// The hall switch, `02:00:00:00:00:15` at `192.0.2.21`: eight ports, its uplink port 8 (where it
/// learned the tablet, which the box hears on its port 2), the desktop on its port 1. It answers the
/// community it was set up with (none: `public`, read-write, as it came) and tells each port's VLAN
/// settings as they are set now, as a switch tells them over Q-BRIDGE-MIB.
#[derive(Default)]
struct HallSwitch {
    community: Mutex<Option<String>>,
    vlans: Mutex<BTreeMap<u32, PortVlans>>,
}

impl HallSwitch {
    fn answers(&self, community: &str) -> bool {
        match &*self.community.lock().unwrap() {
            Some(own) => own == community,
            None => community == wrenway_snmp::PUBLIC,
        }
    }

    /// Port `port` is set to carry the LAN untagged, and `tagged` tagged.
    fn set(&self, port: u32, tagged: &[u16]) {
        let vlans = PortVlans { pvid: Some(1), tagged: tagged.iter().copied().collect(), untagged: [1].into() };
        self.vlans.lock().unwrap().insert(port, vlans);
    }
}

#[async_trait::async_trait]
impl crate::snmp::Reader for HallSwitch {
    async fn read(&self, address: std::net::Ipv4Addr, community: &str) -> Option<crate::snmp::Reading> {
        let (at, reading) = super::heard::answering(21, 2, false, "hall-switch");
        (address == at && self.answers(community)).then_some(reading)
    }

    async fn writes(&self, _address: std::net::Ipv4Addr, community: &str) -> Option<bool> {
        Some(community == wrenway_snmp::PUBLIC)
    }

    async fn read_wiring(&self, address: std::net::Ipv4Addr, community: &str) -> Option<ItemReading> {
        if address != std::net::Ipv4Addr::new(192, 0, 2, 21) || !self.answers(community) {
            return None;
        }
        let port = |port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false };
        let learned = |address: &str, port| Learned { hardware_address: address.into(), port };
        let vlans = self.vlans.lock().unwrap().clone();
        Some(ItemReading {
            ports: (1..=8).map(port).collect(),
            learned: vec![learned(DESKTOP, 1), learned(TABLET, 8)],
            vlans: (!vlans.is_empty()).then_some(vlans),
            ..ItemReading::default()
        })
    }
}

/// An engine that heard the hall switch on the box's port 3, with the desktop behind it, and the
/// tablet alone on the box's port 2; the owner trusted the switch, and set up its SNMP step: it
/// answers the router's community alone, read-only. Gives the switch's id too.
async fn the_hall_switch_with_its_snmp_set_up() -> (Arc<Engine>, Arc<HallSwitch>, InfrastructureId) {
    let switch = Arc::new(HallSwitch::default());
    let engine = Engine::with_snmp(SqliteStore::open_in_memory().unwrap(), SnmpReader { reader: switch.clone() });
    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    hear(&engine, 21).await;
    engine.observed(heard(&[(HALL, 3), (DESKTOP, 3), (TABLET, 2)])).await.unwrap();
    let id = found_items(&engine)[0].id.clone();
    engine.update_infrastructure(&id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    *switch.community.lock().unwrap() = engine.store().state().unwrap().snmp_community;
    (engine, switch, id)
}

/// The VLANs a trunk is to carry tagged, as the hall switch's steps say.
fn trunk_vlans(engine: &Engine, id: &InfrastructureId) -> Vec<u16> {
    engine.infrastructure_item(id).unwrap().status.hand_setup.unwrap().vlans
}

fn open(engine: &Engine) -> Vec<String> {
    engine.anomalies().unwrap().into_iter().filter(|a| !a.spec.accepted).map(|a| a.id).collect()
}

#[tokio::test]
pub(super) async fn the_check_fails_while_a_port_isnt_set_up_as_the_steps_say_and_passes_at_once_once_it_is() {
    let (engine, switch, id) = the_hall_switch_with_its_snmp_set_up().await;
    // Only its SNMP step is done: its way up carries the LAN alone, as switches come.
    switch.set(8, &[]);
    super::heard::on_the_infrastructure_vlan(&engine, 21).await;

    let (checked, log) = logged(engine.check(&id)).await;

    let checked = checked.unwrap();
    assert_eq!(checked.status.check, Some(Check::Failed));
    let failed = checked.status.check_failure.expect("why");
    assert_eq!((failed.reason, failed.ports.as_slice(), failed.vlan), (CheckReason::Ports, &[8][..], None));
    assert_eq!(
        failed.why,
        "Port 8 isn't set up as the steps say: VLANs 10, 20, 30, 40 and 99 aren't tagged on it. Make port 8 a trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged."
    );
    assert!(log.contains("WARN") && log.contains("failed its check: Port 8 isn't set up as the steps say"), "{log}");
    assert_eq!(open(&engine), [format!("vlan_settings:{id}:8")], "the same as its fault says");

    // Port 8 set up as a trunk, and nothing reads the switch again but the check itself.
    switch.set(8, &trunk_vlans(&engine, &id));

    let checked = engine.check(&id).await.unwrap();
    assert_eq!((checked.status.check, checked.status.check_failure), (Some(Check::Passed), None));
    assert_eq!(open(&engine), Vec::<String>::new());
}

#[tokio::test]
pub(super) async fn the_check_names_every_port_that_differs_the_first_with_what_to_do() {
    let (engine, switch, id) = the_hall_switch_with_its_snmp_set_up().await;
    switch.set(8, &trunk_vlans(&engine, &id));
    switch.set(1, &[10]);
    switch.set(3, &[20]);
    super::heard::on_the_infrastructure_vlan(&engine, 21).await;

    let failed = engine.check(&id).await.unwrap().status.check_failure.expect("why");

    assert_eq!((failed.reason, failed.ports), (CheckReason::Ports, vec![1, 3]));
    assert!(failed.why.starts_with("Port 1 isn't set up as the steps say: VLAN 10 is tagged on it."), "{}", failed.why);
    assert!(failed.why.ends_with(" Port 3 differs too."), "{}", failed.why);
}

#[tokio::test]
pub(super) async fn the_check_fails_while_the_management_is_on_the_lan_untagged_and_passes_once_on_its_vlan() {
    let (engine, switch, id) = the_hall_switch_with_its_snmp_set_up().await;
    // Every step done but the last: its management still answers on the LAN untagged.
    switch.set(8, &trunk_vlans(&engine, &id));
    let mut live = engine.subscribe();

    let (checked, log) = logged(engine.check(&id)).await;

    let failed = checked.unwrap().status.check_failure.expect("why");
    assert_eq!((failed.reason, failed.ports, failed.vlan), (CheckReason::ManagementVlan, vec![], Some(99)));
    assert_eq!(
        failed.why,
        "Its management is on the LAN untagged, not on the Infrastructure VLAN (99). Set its management VLAN to 99, as its last step says."
    );
    assert!(log.contains("WARN") && log.contains("failed its check: Its management is on the LAN untagged"), "{log}");
    let anomaly = engine.anomaly(&format!("management_vlan:{id}")).unwrap();
    assert_eq!(anomaly.status.keep, None, "a fault, which can't be accepted");
    assert_eq!(anomaly.status.fix.as_deref(), Some("Set its management VLAN to 99, as its last step says."));
    while live.try_recv().is_ok() {}

    // Its management moved onto the Infrastructure VLAN: the box hears it there.
    super::heard::on_the_infrastructure_vlan(&engine, 21).await;

    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Anomalies(vec![])), "clients hear the fault clear: {heard:?}");
    let checked = engine.check(&id).await.unwrap();
    assert_eq!((checked.status.check, checked.status.check_failure), (Some(Check::Passed), None));

    // Back on the LAN untagged, as after a reset of the switch, it is a fault again.
    engine.observed(online_at(HALL, "192.0.2.21")).await.unwrap();
    assert_eq!(open(&engine), [format!("management_vlan:{id}")]);
}

#[tokio::test]
pub(super) async fn the_management_on_the_lan_untagged_is_no_fault_before_trust_nor_while_no_step_moves_it() {
    let (engine, _switch, id) = the_hall_switch_with_its_snmp_set_up().await;
    assert_eq!(open(&engine), [format!("management_vlan:{id}")], "trusted, and its last step moves it");
    // Reached over Wi-Fi, so trust is the owner's to take back (#203).
    engine.reached_over_wifi(&id).await;

    engine.update_infrastructure(&id, &infrastructure_patch(None, None, Some(false)), None).await.unwrap();
    assert_eq!(open(&engine), Vec::<String>::new(), "nobody trusted it: it is set up by hand once trusted");

    engine.update_infrastructure(&id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    {
        // No Infrastructure network picked: its steps leave its management on the LAN.
        let mut store = engine.store();
        let state = store.state().unwrap();
        store.save_state(&crate::state::State { infrastructure_network: None, ..state }).unwrap();
    }
    assert_eq!(open(&engine), Vec::<String>::new());
    assert_eq!(engine.infrastructure_item(&id).unwrap().status.hand_setup.unwrap().infrastructure_vlan, None);
}
