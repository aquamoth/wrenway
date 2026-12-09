//! LLDP, and a switch the box can't reach (#207): a switch still set up for someone else's network,
//! its management on a VLAN the box's port doesn't carry and no address on the LAN, is heard all the
//! same: by its LLDP, as `lldp`, and by its tagged frames the box drops, as `dropped_vlans`, and on
//! its port, as `heard`. One that sends no LLDP is heard by its tagged frames alone. The box's own
//! hardware addresses are none of them.

use std::time::Duration;

use wrenway_behaviour::{Core, Testbed};
use wrenway_hal::{Dhcp, DroppedVlan, Hal, HeardAddress, LldpCapability, LldpNeighbour, Networks, Observation};

use crate::networks::LAN;

const SWITCH: &str = "02:00:00:00:00:41";
const ANOTHER: &str = "02:00:00:00:00:42";

/// The VLAN the switches' management is on, which the box's ports don't carry.
const THEIR_VLAN: u16 = 10;

/// The box, as the core leaves it during first boot: its ports up, every one served (no WAN), and a
/// core observing it.
async fn the_box() -> (Testbed, Core) {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(Networks {
        wan: None,
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
    })
    .await
    .unwrap();
    core.apply_dhcp(Dhcp { ports: vec![1, 2, 3], ..Dhcp::default() }).await.unwrap();
    (bed, core)
}

/// The first observation after the first `since` that `wanted` passes, waiting up to 30 seconds for
/// it, or a panic that says what the HAL said of `what` meanwhile.
async fn first(core: &Core, since: usize, what: &str, wanted: impl Fn(&Observation) -> bool) -> Observation {
    core.heard(since, Duration::from_secs(30), &wanted).await.unwrap_or_else(|e| {
        let said: Vec<_> = core
            .heard_after(since)
            .into_iter()
            .filter(|o| o.lldp.is_some() || o.dropped_vlans.is_some() || o.heard.is_some())
            .collect();
        panic!("the HAL never reported {what}: {e}; it said {said:?}")
    })
}

/// The box's own hardware addresses, and those of anything reported heard by `core` since the start.
async fn own_and_reported(bed: &Testbed, core: &Core) -> (Vec<String>, Vec<String>) {
    let own = bed.box_hardware_addresses().await;
    let reported = core
        .heard_after(0)
        .into_iter()
        .flat_map(|o| {
            let lldp = o.lldp.into_iter().flat_map(|l| l.neighbours).map(|n| n.hardware_address);
            let dropped = o.dropped_vlans.into_iter().flat_map(|d| d.dropped).map(|d| d.hardware_address);
            let heard = o.heard.into_iter().flat_map(|h| h.addresses).map(|a| a.hardware_address);
            lldp.chain(dropped).chain(heard).collect::<Vec<_>>()
        })
        .collect();
    (own, reported)
}

#[tokio::test]
async fn a_switch_with_no_address_that_speaks_lldp_and_asks_on_another_vlan_is_heard_by_both_on_its_port() {
    let (bed, core) = the_box().await;

    let switch = bed.plug_unreachable_switch(3, "switch", SWITCH).await;
    bed.speak_lldp(&switch, SWITCH, Some("hall-switch"), Some(&[LldpCapability::Bridge])).await;
    bed.keep_asking_on_vlan(&switch, THEIR_VLAN).await;

    let lldp = first(&core, 0, "its LLDP", |o| o.lldp.as_ref().is_some_and(|l| !l.neighbours.is_empty())).await;
    assert_eq!(
        lldp.lldp.unwrap().neighbours,
        [LldpNeighbour {
            port: 3,
            hardware_address: SWITCH.into(),
            chassis_id: SWITCH.into(),
            port_id: "10".into(),
            system_name: Some("hall-switch".into()),
            system_description: None,
            management_address: None,
            capabilities: Some(vec![LldpCapability::Bridge]),
            med_endpoint: false,
        }],
        "the port, who, and what it said"
    );
    let dropped =
        first(&core, 0, "its tagged frames", |o| o.dropped_vlans.as_ref().is_some_and(|d| !d.dropped.is_empty())).await;
    assert_eq!(
        dropped.dropped_vlans.unwrap().dropped,
        [DroppedVlan { port: 3, vlan: THEIR_VLAN, hardware_address: SWITCH.into() }]
    );
    let on_its_port = HeardAddress { hardware_address: SWITCH.into(), port: 3 };
    first(&core, 0, "it on its port", |o| o.heard.as_ref().is_some_and(|h| h.addresses.contains(&on_its_port))).await;
    // It says it every two seconds: the report doesn't change for it.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let reports = core.heard_after(0).into_iter().filter(|o| o.lldp.as_ref().is_some_and(|l| !l.neighbours.is_empty()));
    assert_eq!(reports.count(), 1, "reported once while it says the same");
    let (own, reported) = own_and_reported(&bed, &core).await;
    assert!(!own.is_empty(), "the box has hardware addresses");
    assert!(reported.iter().all(|a| !own.contains(a)), "the box itself is never heard: {reported:?} of {own:?}");
}

#[tokio::test]
async fn a_switch_with_no_address_and_no_lldp_is_heard_by_its_tagged_frames_alone() {
    let (bed, core) = the_box().await;

    let switch = bed.plug_unreachable_switch(2, "switch", ANOTHER).await;
    bed.keep_asking_on_vlan(&switch, THEIR_VLAN).await;

    let dropped =
        first(&core, 0, "its tagged frames", |o| o.dropped_vlans.as_ref().is_some_and(|d| !d.dropped.is_empty())).await;
    assert_eq!(
        dropped.dropped_vlans.unwrap().dropped,
        [DroppedVlan { port: 2, vlan: THEIR_VLAN, hardware_address: ANOTHER.into() }]
    );
    let on_its_port = HeardAddress { hardware_address: ANOTHER.into(), port: 2 };
    first(&core, 0, "it on its port", |o| o.heard.as_ref().is_some_and(|h| h.addresses.contains(&on_its_port))).await;
    let lldp: Vec<_> = core.heard_after(0).into_iter().filter_map(|o| o.lldp).collect();
    assert!(lldp.iter().all(|l| l.neighbours.is_empty()), "no LLDP heard: {lldp:?}");
}
