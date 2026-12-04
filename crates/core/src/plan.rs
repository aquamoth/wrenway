//! The plan (pure): what each reported switch and access point must be set to, worked out from the
//! wiring ([`crate::wiring`]), and where the network doesn't carry it out, the anomalies. Facts in
//! ([`Facts`]), the [`Plan`] out.
//!
//! **Each port's role**, on a reported switch or access point whose way up the wiring knows (the port
//! its link up lands on), so a step never cuts it off:
//!
//! - a port with a link to the box, another switch or an access point is a **trunk**: the LAN
//!   untagged, every group VLAN tagged, no MAC authentication;
//! - a port with an inferred switch behind it stays on the LAN **untagged**, with no MAC
//!   authentication: a VLAN per device on one port is unverified on hardware, so its devices are kept
//!   apart by their group subnets only;
//! - every other port, empty or with one device, gets **MAB** against the appliance's RADIUS server,
//!   which puts the device on its group's VLAN; an access point's Wi-Fi gets a VLAN per client from
//!   RADIUS, the same way.
//!
//! The **hand-setup steps** follow from the roles, with the group VLANs, the appliance's address as
//! the RADIUS server, the RADIUS secret, and RADIUS Disconnect turned on, so a device that moves to
//! another access group gets its new VLAN at once.
//!
//! **Anomalies**: where the network doesn't carry out the plan, on a reported item or one of its
//! ports, or on a port of the box a slow cable leaves, one of each kind (`KINDS`) per item or port it
//! is on (a cable's is on its port nearer the box). Its identity is its kind and what it is on
//! ([`AnomalyKey`]), so one the owner accepted stays closed, whenever it comes back. There is no
//! anomaly for an inferred switch on the box's own port: separation by group subnet is the plan there.
//! A new kind is a variant of [`AnomalyKind`] and a function in `KINDS`.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    resources::{HandSetup, PortRole},
    state::{AnomalyKey, AnomalyKind, InfrastructureId, InfrastructureKind, ItemPort},
    wiring::Wiring,
};

/// The port the appliance's RADIUS server answers on.
pub const RADIUS_PORT: u16 = 1812;
/// The port a switch or an access point takes a RADIUS Disconnect on (RFC 5176).
pub const DISCONNECT_PORT: u16 = 3799;

/// What the plan is worked out from.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    pub wiring: &'a Wiring,
    /// The switches and access points the appliance knows (reported).
    pub reported: &'a [Reported],
    /// Every access group's group VLAN, in order.
    pub vlans: &'a [u16],
    /// The appliance's address on the LAN, where its RADIUS server answers; `None` until it has one.
    pub radius_server: Option<&'a str>,
    /// The secret the appliance's RADIUS server shares; `None` until it is picked.
    pub radius_secret: Option<&'a str>,
    /// The anomalies the owner accepted.
    pub accepted: &'a [AnomalyKey],
}

/// A switch or an access point the appliance knows (reported).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reported {
    pub id: InfrastructureId,
    pub kind: InfrastructureKind,
    /// Whether it has asked the appliance's RADIUS server: it puts devices on their group's VLAN.
    pub asked_radius: bool,
}

/// The plan, and where the network doesn't carry it out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// What each reported switch or access point whose way up is known must be set to.
    pub items: BTreeMap<InfrastructureId, ItemPlan>,
    /// Every anomaly, accepted or not, kind by kind (`KINDS`).
    pub anomalies: Vec<Anomaly>,
}

/// What one reported switch or access point must be set to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemPlan {
    /// Each of its ports' role.
    pub roles: BTreeMap<u32, PortRole>,
    pub hand_setup: HandSetup,
}

/// Where the network doesn't carry out the plan, as the owner reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anomaly {
    pub key: AnomalyKey,
    /// Whether the owner accepted it, which closes it.
    pub accepted: bool,
    pub why: String,
    pub fix: Option<String>,
}

/// An anomaly as a kind finds it, before what the owner accepted is known.
struct Found {
    on: ItemPort,
    why: String,
    fix: Option<String>,
}

/// How one kind of anomaly is found.
type Finds = fn(&Facts) -> Vec<Found>;

/// Every kind of anomaly, in the order they are listed, each with how it is found.
const KINDS: &[(AnomalyKind, Finds)] = &[
    (AnomalyKind::NoGroupVlan, no_group_vlan),
    (AnomalyKind::SharedPort, shared_port),
    (AnomalyKind::SlowCable, slow_cable),
];

/// The plan the facts say.
pub fn plan(facts: Facts) -> Plan {
    let mut plan = Plan::default();
    for reported in facts.reported {
        let Some(ports) = facts.wiring.items.get(&reported.id) else { continue };
        let up = facts.wiring.links.iter().find(|link| link.ends[1].item == reported.id).and_then(|l| l.ends[1].port);
        let Some(up) = up else { continue };
        let inferred: BTreeSet<&InfrastructureId> = facts.wiring.inferred.iter().map(|i| &i.id).collect();
        let roles: BTreeMap<u32, PortRole> = ports
            .iter()
            .map(|p| {
                let role = match &p.link {
                    _ if p.port == up => PortRole::Trunk,
                    Some(item) if inferred.contains(item) => PortRole::Untagged,
                    Some(_) => PortRole::Trunk,
                    None => PortRole::Mab,
                };
                (p.port, role)
            })
            .collect();
        let with = |role: PortRole| roles.iter().filter(|(_, r)| **r == role).map(|(port, _)| *port).collect();
        let hand_setup = HandSetup {
            trunks: with(PortRole::Trunk),
            vlans: facts.vlans.to_vec(),
            mab: with(PortRole::Mab),
            untagged: with(PortRole::Untagged),
            radius_server: facts.radius_server.map(Into::into),
            radius_port: RADIUS_PORT,
            radius_secret: facts.radius_secret.map(Into::into),
            disconnect_port: DISCONNECT_PORT,
        };
        plan.items.insert(reported.id.clone(), ItemPlan { roles, hand_setup });
    }
    for (kind, find) in KINDS {
        for Found { on, why, fix } in find(&facts) {
            let key = AnomalyKey { kind: *kind, on };
            let accepted = facts.accepted.contains(&key);
            plan.anomalies.push(Anomaly { key, accepted, why, fix });
        }
    }
    plan
}

/// A reported switch or access point with devices on it that hasn't asked the appliance's RADIUS
/// server: it doesn't put them on their group's VLAN, so they are on the LAN untagged.
fn no_group_vlan(facts: &Facts) -> Vec<Found> {
    let attachments = &facts.wiring.attachments;
    facts
        .reported
        .iter()
        .filter(|r| !r.asked_radius && attachments.values().any(|a| a.point.item == r.id))
        .map(|r| {
            let (what, fix) = match r.kind {
                InfrastructureKind::AccessPoint => (
                    "access point",
                    "If it can take a VLAN per Wi-Fi client from RADIUS, set it up by its hand-setup steps.",
                ),
                _ => ("switch", "If it can do MAC authentication (MAB), set it up by its hand-setup steps."),
            };
            Found {
                on: ItemPort { item: r.id.clone(), port: None },
                why: format!(
                    "This {what} can't put devices on their group's VLAN, so its devices are kept apart by address only."
                ),
                fix: Some(fix.into()),
            }
        })
        .collect()
}

/// Several devices on one port of a reported switch, which the wiring has as an inferred switch
/// there: the switch can't put each on its group's VLAN. Never on the box's own port.
fn shared_port(facts: &Facts) -> Vec<Found> {
    let reported: BTreeSet<&InfrastructureId> = facts.reported.iter().map(|r| &r.id).collect();
    facts
        .wiring
        .inferred
        .iter()
        .filter(|i| reported.contains(&i.on.item))
        .filter_map(|i| {
            let port = i.on.port?;
            Some(Found {
                on: i.on.clone(),
                why: format!("Several devices share port {port}, so they are kept apart by address only."),
                fix: Some("Give each its own port.".into()),
            })
        })
        .collect()
}

/// A cable that runs slower than both its ends can, where both tell what they can (the box's NIC of
/// itself and its link partner, a reported switch over MAU-MIB): a link, on its port nearer the box,
/// and a device's cable alone on a port of the box or of a reported switch, on that port. Where
/// either end doesn't tell, there is none.
fn slow_cable(facts: &Facts) -> Vec<Found> {
    let links = facts.wiring.links.iter().filter_map(|l| Some((l.ends[0].clone(), l.speed_mbps?, l.both_can_mbps?)));
    let box_ports = facts.wiring.ports.iter().map(|p| (crate::wiring::appliance(), p));
    let item_ports = facts.wiring.items.iter().flat_map(|(id, ports)| ports.iter().map(move |p| (id.clone(), p)));
    let devices = box_ports
        .chain(item_ports)
        .filter(|(_, p)| p.device.is_some() && p.link.is_none())
        .filter_map(|(item, p)| Some((ItemPort { item, port: Some(p.port) }, p.speed_mbps?, p.both_can_mbps?)));
    let mut found: Vec<Found> = Vec::new();
    for (on, speed, both_can) in links.chain(devices) {
        let Some(port) = on.port.filter(|_| speed < both_can) else { continue };
        if found.iter().any(|f| f.on == on) {
            continue;
        }
        found.push(Found {
            on,
            why: format!(
                "Port {port} runs at {}, although both ends can do {}.",
                speed_text(speed),
                speed_text(both_can)
            ),
            fix: Some("Try another cable, or another port.".into()),
        });
    }
    found
}

/// A speed in Mbit/s as people read it: `100 Mbit/s`, `1 Gbit/s`, `2.5 Gbit/s`.
fn speed_text(mbps: u32) -> String {
    match mbps {
        _ if mbps >= 1000 && mbps % 100 == 0 => {
            let gbps = f64::from(mbps) / 1000.0;
            format!("{gbps} Gbit/s")
        }
        _ => format!("{mbps} Mbit/s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        resources::{LinkSource, Separation},
        state::DeviceId,
        wiring::{Attachment, InferredSwitch, Link, WiredPort, appliance, inferred_id},
    };

    fn hall() -> InfrastructureId {
        InfrastructureId("1".into())
    }

    fn desk() -> InfrastructureId {
        InfrastructureId("2".into())
    }

    fn attic() -> InfrastructureId {
        InfrastructureId("3".into())
    }

    fn at(item: &InfrastructureId, port: Option<u32>) -> ItemPort {
        ItemPort { item: item.clone(), port }
    }

    fn link(near: ItemPort, far: ItemPort) -> Link {
        Link { ends: [near, far], source: LinkSource::Lldp, speed_mbps: None, both_can_mbps: None, confirmed: false }
    }

    fn ports(count: u32, links: &[(u32, &InfrastructureId)], wifi: &[u32]) -> Vec<WiredPort> {
        (1..=count)
            .map(|port| WiredPort {
                port,
                wan: false,
                wifi: wifi.contains(&port),
                speed_mbps: Some(1000),
                both_can_mbps: None,
                link: links.iter().find(|(p, _)| *p == port).map(|(_, item)| (*item).clone()),
                device: None,
            })
            .collect()
    }

    fn attached(point: ItemPort, separation: Separation) -> Attachment {
        Attachment { point, separation, link_speed_mbps: None, signal_dbm: None }
    }

    /// The household: the hall switch (8 ports) on the box's port 3 by its port 8; the desk switch on
    /// its port 2 by its port 1; the attic access point on its port 4 by its port 1, its Wi-Fi on its
    /// port 2; the laptop alone on the hall switch's port 5; an unmanaged switch on its port 6, with the
    /// tablet and the printer; the phone on the attic access point's Wi-Fi; and another unmanaged
    /// switch on the box's own port 4, with the television and the console.
    fn household() -> Wiring {
        let inferred_hall = inferred_id(&hall(), 6);
        let inferred_box = inferred_id(&appliance(), 4);
        let device = |id: &str| DeviceId(id.into());
        Wiring {
            ports: vec![],
            items: BTreeMap::from([
                (hall(), ports(8, &[(8, &appliance()), (2, &desk()), (4, &attic()), (6, &inferred_hall)], &[])),
                (desk(), ports(8, &[(1, &hall())], &[])),
                (attic(), ports(2, &[(1, &hall())], &[2])),
            ]),
            links: vec![
                link(at(&appliance(), Some(3)), at(&hall(), Some(8))),
                link(at(&appliance(), Some(4)), at(&inferred_box, None)),
                link(at(&hall(), Some(2)), at(&desk(), Some(1))),
                link(at(&hall(), Some(4)), at(&attic(), Some(1))),
                link(at(&hall(), Some(6)), at(&inferred_hall, None)),
            ],
            inferred: vec![
                InferredSwitch { id: inferred_box.clone(), on: at(&appliance(), Some(4)), heard: vec![] },
                InferredSwitch { id: inferred_hall.clone(), on: at(&hall(), Some(6)), heard: vec![] },
            ],
            attachments: BTreeMap::from([
                (device("2"), attached(at(&hall(), Some(5)), Separation::Weak)),
                (device("1"), attached(at(&inferred_hall, None), Separation::Weak)),
                (device("3"), attached(at(&inferred_hall, None), Separation::Weak)),
                (device("5"), attached(at(&attic(), None), Separation::Weak)),
                (device("6"), attached(at(&inferred_box, None), Separation::Weak)),
                (device("7"), attached(at(&inferred_box, None), Separation::Weak)),
            ]),
        }
    }

    fn reported(id: InfrastructureId, kind: InfrastructureKind, asked_radius: bool) -> Reported {
        Reported { id, kind, asked_radius }
    }

    /// Every switch and access point of the household, none of which has asked RADIUS yet.
    fn none_asked() -> Vec<Reported> {
        vec![
            reported(hall(), InfrastructureKind::Switch, false),
            reported(desk(), InfrastructureKind::Switch, false),
            reported(attic(), InfrastructureKind::AccessPoint, false),
        ]
    }

    fn planned(wiring: &Wiring, reported: &[Reported], accepted: &[AnomalyKey]) -> Plan {
        plan(Facts {
            wiring,
            reported,
            vlans: &[10, 20, 30, 40],
            radius_server: Some("192.168.77.1"),
            radius_secret: Some("abc23def45ghj67kmn89pqrs"),
            accepted,
        })
    }

    fn open(plan: &Plan) -> Vec<String> {
        plan.anomalies.iter().filter(|a| !a.accepted).map(|a| a.key.id()).collect()
    }

    #[test]
    fn a_port_with_a_link_is_a_trunk_one_with_an_inferred_switch_stays_untagged_and_every_other_gets_mab() {
        let plan = planned(&household(), &none_asked(), &[]);

        let hall = &plan.items[&hall()];
        assert_eq!(hall.roles[&8], PortRole::Trunk, "its uplink, to the box");
        assert_eq!(hall.roles[&2], PortRole::Trunk, "the desk switch");
        assert_eq!(hall.roles[&4], PortRole::Trunk, "the attic access point");
        assert_eq!(hall.roles[&6], PortRole::Untagged, "an unmanaged switch: kept apart by subnet only");
        assert_eq!(hall.roles[&5], PortRole::Mab, "the laptop alone");
        assert_eq!(hall.roles[&1], PortRole::Mab, "an empty port, for whatever is plugged in later");
        assert_eq!(plan.items[&desk()].roles[&1], PortRole::Trunk, "the desk switch's own uplink");
        assert_eq!(plan.items[&attic()].roles[&2], PortRole::Mab, "a VLAN per Wi-Fi client from RADIUS");
    }

    #[test]
    fn the_hand_setup_steps_follow_from_the_roles_with_the_routers_address_and_the_radius_secret() {
        let plan = planned(&household(), &none_asked(), &[]);

        assert_eq!(
            plan.items[&hall()].hand_setup,
            HandSetup {
                trunks: vec![2, 4, 8],
                vlans: vec![10, 20, 30, 40],
                mab: vec![1, 3, 5, 7],
                untagged: vec![6],
                radius_server: Some("192.168.77.1".into()),
                radius_port: 1812,
                radius_secret: Some("abc23def45ghj67kmn89pqrs".into()),
                disconnect_port: 3799,
            }
        );
    }

    #[test]
    fn a_switch_whose_way_up_isnt_known_gets_no_steps_so_none_can_cut_it_off() {
        let mut wiring = household();
        wiring.links.retain(|l| l.ends[1].item != desk());

        let plan = planned(&wiring, &none_asked(), &[]);

        assert!(!plan.items.contains_key(&desk()));
        assert!(plan.items.contains_key(&hall()));
    }

    #[test]
    fn a_switch_or_access_point_with_devices_that_hasnt_asked_radius_doesnt_put_them_on_their_vlan() {
        let plan = planned(&household(), &none_asked(), &[]);

        let on = |item: &InfrastructureId| {
            plan.anomalies.iter().find(|a| a.key == AnomalyKey { kind: AnomalyKind::NoGroupVlan, on: at(item, None) })
        };
        let hall = on(&hall()).expect("the laptop is on it");
        assert_eq!(
            hall.why,
            "This switch can't put devices on their group's VLAN, so its devices are kept apart by address only."
        );
        assert_eq!(
            hall.fix.as_deref(),
            Some("If it can do MAC authentication (MAB), set it up by its hand-setup steps.")
        );
        assert_eq!(
            on(&attic()).expect("the phone is on its Wi-Fi").why,
            "This access point can't put devices on their group's VLAN, so its devices are kept apart by address only."
        );
        assert!(on(&desk()).is_none(), "nothing is on the desk switch, so nothing is left untagged");
    }

    #[test]
    fn once_a_switch_has_asked_radius_it_puts_devices_on_their_vlan() {
        let asked = vec![
            reported(hall(), InfrastructureKind::Switch, true),
            reported(desk(), InfrastructureKind::Switch, false),
            reported(attic(), InfrastructureKind::AccessPoint, true),
        ];

        let plan = planned(&household(), &asked, &[]);

        assert_eq!(open(&plan), ["shared_port:1:6"]);
    }

    #[test]
    fn several_devices_sharing_a_port_of_a_reported_switch_are_an_anomaly_on_that_port() {
        let plan = planned(&household(), &none_asked(), &[]);

        let shared = plan.anomalies.iter().find(|a| a.key.kind == AnomalyKind::SharedPort).unwrap();
        assert_eq!(shared.key, AnomalyKey { kind: AnomalyKind::SharedPort, on: at(&hall(), Some(6)) });
        assert_eq!(shared.why, "Several devices share port 6, so they are kept apart by address only.");
        assert_eq!(shared.fix.as_deref(), Some("Give each its own port."));
    }

    #[test]
    fn an_inferred_switch_on_the_boxs_own_port_is_never_an_anomaly() {
        let plan = planned(&household(), &none_asked(), &[]);

        assert_eq!(open(&plan), ["no_group_vlan:1", "no_group_vlan:3", "shared_port:1:6"]);
        assert!(plan.anomalies.iter().all(|a| a.key.on.item != appliance()), "the box's port 4 has none");
        assert!(!plan.items.contains_key(&appliance()), "the box sets up its own ports");
    }

    #[test]
    fn an_accepted_anomaly_stays_closed() {
        let accepted = [AnomalyKey { kind: AnomalyKind::SharedPort, on: at(&hall(), Some(6)) }];

        let plan = planned(&household(), &none_asked(), &accepted);

        assert_eq!(open(&plan), ["no_group_vlan:1", "no_group_vlan:3"]);
        let shared = plan.anomalies.iter().find(|a| a.key == accepted[0]).expect("still listed, as accepted");
        assert!(shared.accepted);
    }

    #[test]
    fn an_accepted_anomaly_that_comes_again_is_still_closed() {
        let accepted = [AnomalyKey { kind: AnomalyKind::NoGroupVlan, on: at(&desk(), None) }];
        let mut wiring = household();
        // A device plugged into the desk switch's port 3 brings the desk switch's anomaly.
        wiring.attachments.insert(DeviceId("8".into()), attached(at(&desk(), Some(3)), Separation::Weak));

        let plan = planned(&wiring, &none_asked(), &accepted);

        assert_eq!(open(&plan), ["no_group_vlan:1", "no_group_vlan:3", "shared_port:1:6"]);
    }

    /// The household, with the television alone on the box's port 2, whose cable runs at `speed`
    /// although both ends can do `both_can`.
    fn with_the_television_on_port_2(speed: Option<u32>, both_can: Option<u32>) -> Wiring {
        let mut wiring = household();
        let television = DeviceId("9".into());
        wiring.ports.push(WiredPort {
            port: 2,
            wan: false,
            wifi: false,
            speed_mbps: speed,
            both_can_mbps: both_can,
            link: None,
            device: Some(television.clone()),
        });
        wiring.attachments.insert(television, attached(at(&appliance(), Some(2)), Separation::Strong));
        wiring
    }

    fn slow(plan: &Plan) -> Vec<&Anomaly> {
        plan.anomalies.iter().filter(|a| a.key.kind == AnomalyKind::SlowCable).collect()
    }

    #[test]
    fn a_cable_slower_than_both_its_ends_can_is_an_anomaly_on_its_port() {
        let plan = planned(&with_the_television_on_port_2(Some(100), Some(1000)), &none_asked(), &[]);

        let slow = slow(&plan);
        assert_eq!(slow.len(), 1);
        assert_eq!(slow[0].key, AnomalyKey { kind: AnomalyKind::SlowCable, on: at(&appliance(), Some(2)) });
        assert_eq!(slow[0].key.id(), "slow_cable:appliance:2");
        assert_eq!(slow[0].why, "Port 2 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.");
        assert_eq!(slow[0].fix.as_deref(), Some("Try another cable, or another port."));
    }

    #[test]
    fn a_cable_with_an_end_that_doesnt_tell_what_it_can_do_is_no_anomaly() {
        let plan = planned(&with_the_television_on_port_2(Some(100), None), &none_asked(), &[]);

        assert!(slow(&plan).is_empty());
    }

    #[test]
    fn a_cable_that_runs_as_fast_as_both_its_ends_can_is_no_anomaly() {
        for (speed, both_can) in [(Some(1000), Some(1000)), (None, Some(1000))] {
            let plan = planned(&with_the_television_on_port_2(speed, both_can), &none_asked(), &[]);

            assert!(slow(&plan).is_empty(), "{speed:?} of {both_can:?}");
        }
    }

    #[test]
    fn a_slow_link_between_switches_is_an_anomaly_on_its_nearer_port() {
        let mut wiring = household();
        let link = wiring.links.iter_mut().find(|l| l.ends[1].item == desk()).unwrap();
        (link.speed_mbps, link.both_can_mbps) = (Some(1000), Some(2500));

        let plan = planned(&wiring, &none_asked(), &[]);

        let slow = slow(&plan);
        assert_eq!(slow.iter().map(|a| a.key.id()).collect::<Vec<_>>(), ["slow_cable:1:2"]);
        assert_eq!(slow[0].why, "Port 2 runs at 1 Gbit/s, although both ends can do 2.5 Gbit/s.");
    }

    #[test]
    fn an_accepted_slow_cable_stays_closed() {
        let accepted = [AnomalyKey { kind: AnomalyKind::SlowCable, on: at(&appliance(), Some(2)) }];

        let plan = planned(&with_the_television_on_port_2(Some(100), Some(1000)), &none_asked(), &accepted);

        assert!(slow(&plan)[0].accepted);
        assert!(!open(&plan).iter().any(|id| id.starts_with("slow_cable")));
    }
}
