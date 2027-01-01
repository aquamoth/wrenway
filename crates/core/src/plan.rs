//! The plan (pure): what each reported switch and access point must be set to, worked out from the
//! wiring ([`crate::wiring`]), and where the network doesn't carry it out, the anomalies. Facts in
//! ([`Facts`]), the [`Plan`] out.
//!
//! **Each port's role**, on a reported switch or access point whose way up the wiring knows (the port
//! its link up lands on), so a step never cuts it off:
//!
//! - a port with a link to the box, another trusted switch or access point is a **trunk**: the LAN
//!   untagged, every group VLAN and the Infrastructure network's tagged, no MAC authentication;
//! - a port with an inferred switch behind it stays on the LAN **untagged**, with no MAC
//!   authentication: a VLAN per device on one port is unverified on hardware, so its devices are kept
//!   apart by their group subnets only;
//! - every other port, empty or with one device, gets **MAB** against the appliance's RADIUS server,
//!   which puts the device on its group's VLAN; an access point's Wi-Fi gets a VLAN per client from
//!   RADIUS, the same way.
//!
//! On a **model known to lack MAC authentication** ([`crate::adoption::Catalog`], #193) every port that would
//! get MAB stays on the LAN untagged instead, and its steps (`HandSetup::mac_authentication`) have no
//! MAB, RADIUS or RADIUS Disconnect: its devices keep their group subnets, with no group VLAN of their
//! own there.
//!
//! An **extender**, an access point linked over another's Wi-Fi (#174), has no port as its way up: it
//! joins the network's Wi-Fi in extender mode instead, carrying the LAN untagged and every VLAN a trunk
//! carries tagged (`HandSetup::extender`), and every port of its own, its Wi-Fi included, gets MAB.
//!
//! The **hand-setup steps** follow from the roles, with the group VLANs, the Infrastructure network
//! (#179: the item's management address goes on its VLAN, on DHCP or fixed in its subnet, and every
//! trunk carries it), the appliance's address as the RADIUS server, the RADIUS secret, and RADIUS
//! Disconnect turned on, so a device that moves to another access group gets its new VLAN at once.
//! A model managed on the LAN (#291) leaves its management there: its item's steps carry no
//! Infrastructure VLAN or subnet (#292, set where the item is derived).
//! One whose roles aren't known, such as one not trusted yet, which is set up by hand before it is
//! trusted (#158), gets every step but its ports by role ([`Plan::unwired`]), which it sets by rule.
//!
//! **Anomalies**: where the network doesn't carry out the plan, on a reported item or one of its
//! ports, or on a port of the box a slow cable leaves (tagged frames the box drops are also on an item
//! nobody trusted yet, or an inferred switch, #192), one of each kind (`KINDS`) per item or port it
//! is on (a cable's is on its port nearer the box). Its identity is its kind and what it is on
//! ([`AnomalyKey`]). A limitation the owner may live with ([`AnomalyKind::keep`]) can be accepted,
//! and one accepted stays closed, whenever it comes back; a fault can't be, and clears itself once
//! the network no longer shows it (#159). There is no anomaly for an inferred switch on the box's own
//! port: separation by group subnet is the plan there. A new kind is a variant of [`AnomalyKind`] and
//! a function in `KINDS`, a limitation or a fault by its `keep`.
//!
//! **The settings read back** (#153): where a reported switch tells its ports' VLAN settings over
//! SNMP ([`crate::readings::PortVlans`], in [`Wiring::vlans`]), each port with a role is checked
//! against it ([`differences`]), and one that differs is an anomaly on the port. A switch that
//! doesn't tell them isn't checked. An adopted switch whose ports the router sets itself
//! ([`Facts::following`], #259) has none while it does: each such port is only out of step
//! ([`ItemPlan::out_of_step`]) until the router has set it, and an anomaly once that failed.
//!
//! **The management** (#199): a reported item the box hears answering on the LAN untagged
//! ([`Wiring::untagged`]), while its last step moves its management onto the Infrastructure network's
//! VLAN (once that is picked), is an anomaly on the item, a fault; never one of a model managed on the
//! LAN (#291). **Its check** ([`verdict`]) fails
//! while either stands on it, its ports first, so "Settings OK" never claims more than was checked.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    readings::PortVlans,
    resources::{CheckFailure, CheckReason, HandSetup, MacAuthentication, PortRole},
    state::{AnomalyKey, AnomalyKind, InfrastructureId, InfrastructureKind, InfrastructureNetwork, ItemPort},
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
    /// Every VLAN a trunk carries tagged, in order: every access group's group VLAN and the
    /// Infrastructure network's.
    pub vlans: &'a [u16],
    /// The Infrastructure network, where each reported item's management address goes; `None` until
    /// the appliance has picked it.
    pub infrastructure: Option<InfrastructureNetwork>,
    /// The appliance's address where its RADIUS server answers: in the Infrastructure network, or on
    /// the LAN until that is picked; `None` until it has one.
    pub radius_server: Option<&'a str>,
    /// The secret the appliance's RADIUS server shares; `None` until it is picked.
    pub radius_secret: Option<&'a str>,
    /// The SNMP community the appliance reads the switches and access points it knows with (#194);
    /// `None` until it is picked.
    pub snmp_community: Option<&'a str>,
    /// The anomalies the owner accepted.
    pub accepted: &'a [AnomalyKey],
    /// What each switch and access point in the Black hole is, by its id (#180).
    pub black_holed: &'a [(InfrastructureId, InfrastructureKind)],
    /// The adopted switches whose ports the router sets to the plan itself, and hasn't failed to
    /// (#259): a port of one that differs is being set, no anomaly.
    pub following: &'a [InfrastructureId],
    /// What the box's own radio refused, while it doesn't take the household's Wi-Fi (#273): the
    /// HAL's words.
    pub wifi_refused: Option<&'a str>,
}

/// A switch or an access point the appliance knows (reported).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reported {
    pub id: InfrastructureId,
    pub kind: InfrastructureKind,
    /// Whether it puts devices on their group's VLAN: it has asked the appliance's RADIUS server, or
    /// the appliance adopted it and sets its Wi-Fi so itself (#434).
    pub places_devices: bool,
    /// Whether a device connected on it (a new lease, or it came online) while it had never asked the
    /// appliance's RADIUS server: the evidence that it doesn't put devices on their group's VLAN.
    pub connected_unasked: bool,
    /// Whether its model can do MAC authentication, as far as the appliance knows
    /// ([`crate::adoption::Catalog`]): one known to lack it gets no MAB, and its ports but the trunks stay on
    /// the LAN untagged (#193).
    pub mac_authentication: MacAuthentication,
}

/// The plan, and where the network doesn't carry it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The hand-setup steps of a switch or an access point whose ports by role aren't known (not
    /// trusted yet, not read yet, or its way up not known): every step but those, which it sets by
    /// rule instead (the web UI says the rule). An item's own steps are these with its ports.
    pub unwired: HandSetup,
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
    /// Its ports whose VLAN settings, as read back, aren't what their roles say ([`differences`]).
    pub out_of_step: BTreeSet<u32>,
}

/// Where the network doesn't carry out the plan, as the owner reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anomaly {
    pub key: AnomalyKey,
    /// Whether the owner accepted it, which closes it: only a limitation can be.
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
    (AnomalyKind::VlanSettings, vlan_settings),
    (AnomalyKind::BlackHoleLink, black_hole_link),
    (AnomalyKind::DroppedVlan, dropped_vlan),
    (AnomalyKind::ManagementVlan, management_vlan),
    (AnomalyKind::WifiRefused, wifi_refused),
];

/// The plan the facts say.
pub fn plan(facts: Facts) -> Plan {
    let unwired = HandSetup {
        snmp_community: facts.snmp_community.map(Into::into),
        trunks: Vec::new(),
        vlans: facts.vlans.to_vec(),
        infrastructure_vlan: facts.infrastructure.map(|i| i.vlan),
        infrastructure_subnet: facts.infrastructure.map(|i| i.subnet.to_string()),
        mab: Vec::new(),
        untagged: Vec::new(),
        disabled: Vec::new(),
        radius_server: facts.radius_server.map(Into::into),
        radius_port: RADIUS_PORT,
        radius_secret: facts.radius_secret.map(Into::into),
        disconnect_port: DISCONNECT_PORT,
        extender: false,
        mac_authentication: MacAuthentication::Unknown,
    };
    let mut plan = Plan { unwired, items: BTreeMap::new(), anomalies: Vec::new() };
    for reported in facts.reported {
        let Some(roles) = roles(&facts, &reported.id) else { continue };
        let with = |role: PortRole| roles.iter().filter(|(_, r)| **r == role).map(|(port, _)| *port).collect();
        let hand_setup = HandSetup {
            trunks: with(PortRole::Trunk),
            mab: with(PortRole::Mab),
            untagged: with(PortRole::Untagged),
            disabled: with(PortRole::Disabled),
            extender: facts.wiring.over_wifi(&reported.id),
            mac_authentication: reported.mac_authentication,
            ..plan.unwired.clone()
        };
        let out_of_step = out_of_step(&facts, &reported.id).into_keys().collect();
        plan.items.insert(reported.id.clone(), ItemPlan { roles, hand_setup, out_of_step });
    }
    for (kind, find) in KINDS {
        for Found { on, why, fix } in find(&facts) {
            let key = AnomalyKey { kind: *kind, on };
            let accepted = kind.keep().is_some() && facts.accepted.contains(&key);
            plan.anomalies.push(Anomaly { key, accepted, why, fix });
        }
    }
    plan
}

/// Each port's role on the reported item `id`; `None` while the wiring doesn't know its way up, or
/// has none of its ports. It goes by the wiring without what nobody trusted ([`Wiring::relied_on`],
/// #487): a port to such a switch or access point is as one to an unmanaged switch or a device, so it
/// is no trunk, but where something trusted is behind it. An extender's way up is the Wi-Fi, no port of its. On a model known to lack
/// MAC authentication, a port that would get MAB stays on the LAN untagged (#193).
fn roles(facts: &Facts, id: &InfrastructureId) -> Option<BTreeMap<u32, PortRole>> {
    let wiring = facts.wiring.relied_on();
    let ports = wiring.items.get(id)?;
    let no_mab = facts.reported.iter().any(|r| r.id == *id && r.mac_authentication == MacAuthentication::Unsupported);
    let mab = if no_mab { PortRole::Untagged } else { PortRole::Mab };
    let up = match wiring.over_wifi(id) {
        true => None,
        false => Some(wiring.links.iter().find(|link| link.ends[1].item == *id).and_then(|l| l.ends[1].port)?),
    };
    let inferred: BTreeSet<&InfrastructureId> = wiring.inferred.iter().map(|i| &i.id).collect();
    let roles = ports
        .iter()
        .map(|p| {
            let to_the_black_hole =
                || wiring.cut_off.through.iter().any(|t| t.on.item == *id && t.on.port == Some(p.port));
            let role = match &p.link {
                _ if Some(p.port) == up => PortRole::Trunk,
                Some(_) if to_the_black_hole() => PortRole::Disabled,
                Some(item) if inferred.contains(item) => PortRole::Untagged,
                Some(_) => PortRole::Trunk,
                None => mab,
            };
            (p.port, role)
        })
        .collect();
    Some(roles)
}

/// Each port of the reported switch `id` whose VLAN settings, read back, aren't what its role says
/// ([`differences`]), with its role and how. None on a switch that doesn't tell them, or whose way up
/// isn't known, nor on an access point's Wi-Fi, whose VLAN comes per client, nor on a disabled port:
/// whether it is down is its own anomaly.
fn out_of_step(facts: &Facts, id: &InfrastructureId) -> BTreeMap<u32, (PortRole, Vec<String>)> {
    let (Some(read), Some(roles)) = (facts.wiring.vlans.get(id), roles(facts, id)) else {
        return BTreeMap::new();
    };
    let ports = facts.wiring.items.get(id).map(Vec::as_slice).unwrap_or_default();
    roles
        .into_iter()
        .filter(|(port, role)| *role != PortRole::Disabled && !ports.iter().any(|p| p.port == *port && p.wifi))
        .filter_map(|(port, role)| {
            let differences = differences(role, read.get(&port)?, facts.vlans);
            (!differences.is_empty()).then_some((port, (role, differences)))
        })
        .collect()
}

/// A port of a reported switch whose VLAN settings, read back, aren't what its role says
/// ([`out_of_step`]), but on one the router is setting itself ([`Facts::following`]).
fn vlan_settings(facts: &Facts) -> Vec<Found> {
    let mut found = Vec::new();
    for reported in facts.reported.iter().filter(|r| !facts.following.contains(&r.id)) {
        for (port, (role, differences)) in out_of_step(facts, &reported.id) {
            let fix = match role {
                PortRole::Trunk => {
                    format!(
                        "Make port {port} a trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged."
                    )
                }
                PortRole::Mab => {
                    format!("Leave port {port} on the LAN untagged, with MAC authentication (MAB) picking its VLAN.")
                }
                PortRole::Untagged => format!("Leave port {port} on the LAN untagged, with no group VLAN."),
                PortRole::Disabled => format!("Disable port {port}."),
            };
            found.push(Found {
                on: ItemPort { item: reported.id.clone(), port: Some(port) },
                why: format!("Port {port} isn't set up as the steps say: {}.", differences.join("; ")),
                fix: Some(fix),
            });
        }
    }
    found
}

/// How a port's VLAN settings as read (`set`) differ from what its role says, given every group
/// VLAN (`groups`), in words; empty when they don't.
///
/// - A **trunk** has the LAN untagged (its PVID is 1, and VLAN 1 is untagged on it) and every group
///   VLAN tagged, none untagged. Other VLANs tagged on it do no harm.
/// - A **MAB** port carries no group VLAN tagged, so it is no trunk, and its PVID is 1 or a group
///   VLAN: MAC authentication puts it on the VLAN of the device it hears, which some switches tell
///   as the PVID. A PVID set by hand to a group VLAN can't be told from that, so it isn't one.
/// - An **untagged** port (an inferred switch behind it) has the LAN untagged and no group VLAN.
pub fn differences(role: PortRole, set: &PortVlans, groups: &[u16]) -> Vec<String> {
    let mut differences = Vec::new();
    let in_groups =
        |vlans: &BTreeSet<u16>| -> Vec<u16> { vlans.iter().copied().filter(|v| groups.contains(v)).collect() };
    let lan_untagged = |differences: &mut Vec<String>| {
        if let Some(pvid) = set.pvid.filter(|p| *p != LAN_VLAN) {
            differences.push(format!("its PVID is {pvid}, not {LAN_VLAN}"));
        }
        if !set.untagged.contains(&LAN_VLAN) {
            differences.push(format!("the LAN (VLAN {LAN_VLAN}) isn't untagged on it"));
        }
    };
    match role {
        PortRole::Trunk => {
            lan_untagged(&mut differences);
            let missing: Vec<u16> =
                groups.iter().copied().filter(|v| !set.tagged.contains(v) && !set.untagged.contains(v)).collect();
            if !missing.is_empty() {
                differences.push(format!("{} tagged on it", vlans_said(&missing, "isn't", "aren't")));
            }
            let untagged = in_groups(&set.untagged);
            if !untagged.is_empty() {
                differences.push(format!("{} untagged on it, not tagged", vlans_said(&untagged, "is", "are")));
            }
        }
        PortRole::Mab => {
            if let Some(pvid) = set.pvid.filter(|p| *p != LAN_VLAN && !groups.contains(p)) {
                differences.push(format!("its PVID is {pvid}, not {LAN_VLAN}"));
            }
            let tagged = in_groups(&set.tagged);
            if !tagged.is_empty() {
                differences.push(format!("{} tagged on it", vlans_said(&tagged, "is", "are")));
            }
        }
        PortRole::Untagged => {
            lan_untagged(&mut differences);
            for (vlans, how) in [(in_groups(&set.tagged), "tagged"), (in_groups(&set.untagged), "untagged")] {
                if !vlans.is_empty() {
                    differences.push(format!("{} {how} on it", vlans_said(&vlans, "is", "are")));
                }
            }
        }
        // Whether it is down is told by its link, not its VLANs ([`black_hole_link`]).
        PortRole::Disabled => {}
    }
    differences
}

/// The untagged LAN's VLAN.
const LAN_VLAN: u16 = 1;

/// VLANs as a sentence names them, with the verb for one (`one`) or several (`several`): `VLAN 20
/// isn't`, `VLANs 20 and 30 aren't`, `VLANs 10, 20 and 30 aren't`.
fn vlans_said(vlans: &[u16], one: &str, several: &str) -> String {
    match vlans {
        [vlan] => format!("VLAN {vlan} {one}"),
        [rest @ .., last] => {
            let rest: Vec<String> = rest.iter().map(u16::to_string).collect();
            format!("VLANs {} and {last} {several}", rest.join(", "))
        }
        [] => String::new(),
    }
}

/// A reported switch or access point on which a device connected while it had never asked the
/// appliance's RADIUS server: it doesn't put devices on their group's VLAN, so they are on the LAN
/// untagged. Raised on that evidence, not on trust, so the owner can set a switch up by its steps
/// first; one that has asked RADIUS never has it. On a model known to lack MAC authentication (#193)
/// no step can fix it, and the fix says so.
fn no_group_vlan(facts: &Facts) -> Vec<Found> {
    facts
        .reported
        .iter()
        .filter(|r| !r.places_devices && r.connected_unasked)
        .map(|r| {
            let (what, fix) = match (r.kind, r.mac_authentication) {
                (InfrastructureKind::AccessPoint, MacAuthentication::Unsupported) => (
                    "access point",
                    "This model can't do MAC authentication (MAB). Only one that can gives each Wi-Fi client its group's VLAN.",
                ),
                (InfrastructureKind::AccessPoint, MacAuthentication::Unknown) => (
                    "access point",
                    "If it can take a VLAN per Wi-Fi client from RADIUS, set it up by its hand-setup steps.",
                ),
                (_, MacAuthentication::Unsupported) => (
                    "switch",
                    "This model can't do MAC authentication (MAB). Only a switch that can puts devices on their group's VLAN.",
                ),
                (_, MacAuthentication::Unknown) => {
                    ("switch", "If it can do MAC authentication (MAB), set it up by its hand-setup steps.")
                }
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
/// either end doesn't tell, there is none, nor on a port of a switch or an access point nobody trusted
/// yet, whose reading only places it.
fn slow_cable(facts: &Facts) -> Vec<Found> {
    let ours =
        |item: &InfrastructureId| *item == crate::wiring::appliance() || facts.reported.iter().any(|r| r.id == *item);
    let links = facts
        .wiring
        .links
        .iter()
        .filter(|l| ours(&l.ends[0].item))
        .filter_map(|l| Some((l.ends[0].clone(), l.speed_mbps?, l.both_can_mbps?)));
    let box_ports = facts.wiring.ports.iter().map(|p| (crate::wiring::appliance(), p));
    let item_ports = facts
        .wiring
        .items
        .iter()
        .filter(|(id, _)| ours(id))
        .flat_map(|(id, ports)| ports.iter().map(move |p| (id.clone(), p)));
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

/// A port of a reported switch that still carries a switch or an access point in the Black hole, its
/// link up, or a reported access point that still lists one among its Wi-Fi clients, an extender
/// (#180): the router drops what it can tell comes through it, but can't trust it to tell it all. A
/// fault, which clears once the port is down, or the extender is off the Wi-Fi.
fn black_hole_link(facts: &Facts) -> Vec<Found> {
    let what = |id: &InfrastructureId| match facts.black_holed.iter().find(|(h, _)| h == id).map(|(_, kind)| kind) {
        Some(InfrastructureKind::AccessPoint) => "an access point",
        _ => "a switch",
    };
    let reported = |id: &InfrastructureId| facts.reported.iter().any(|r| r.id == *id);
    facts
        .wiring
        .cut_off
        .through
        .iter()
        .filter(|t| t.open && reported(&t.on.item))
        .map(|t| match t.on.port {
            Some(port) => Found {
                on: t.on.clone(),
                why: format!("Port {port} leads to {} in the Black hole, and its link is up.", what(&t.to)),
                fix: Some(format!("Disable port {port}.")),
            },
            None => Found {
                on: t.on.clone(),
                why: format!("{} in the Black hole is still on this access point's Wi-Fi.", capitalised(what(&t.to))),
                fix: Some("Block it from this access point's Wi-Fi.".into()),
            },
        })
        .collect()
}

/// What the box drops on its ports, since a port doesn't carry the VLAN it came in tagged with (#192):
/// one anomaly per item or box port it is placed on ([`Wiring::dropped`]), naming every such VLAN,
/// trusted or not, since an item nobody trusted yet is cut off this way when its management was
/// moved to the Infrastructure network's VLAN first. The fix: trust it, when it is one nobody
/// trusted yet and every VLAN is one a trunk carries; else set up what sends them as its steps say.
fn dropped_vlan(facts: &Facts) -> Vec<Found> {
    let mut on: BTreeMap<&ItemPort, Vec<&crate::wiring::Dropped>> = BTreeMap::new();
    for dropped in &facts.wiring.dropped {
        on.entry(&dropped.on).or_default().push(dropped);
    }
    on.into_iter()
        .map(|(on, dropped)| {
            let vlans: Vec<u16> = dropped.iter().map(|d| d.vlan).collect::<BTreeSet<_>>().into_iter().collect();
            let ports: BTreeSet<u32> = dropped.iter().map(|d| d.port).collect();
            let from: BTreeSet<&str> = dropped.iter().map(|d| d.hardware_address.as_str()).collect();
            let ports: Vec<String> = ports.iter().map(u32::to_string).collect();
            let ports = match ports.as_slice() {
                [port] => format!("port {port}"),
                [rest @ .., last] => format!("ports {} and {last}", rest.join(", ")),
                [] => String::new(),
            };
            let tagged = vlans_said(&vlans, "", "").trim_end().to_string();
            let it = if vlans.len() == 1 { "it" } else { "them" };
            let from = from.into_iter().collect::<Vec<_>>().join(", ");
            let untrusted = dropped.iter().any(|d| d.untrusted);
            let inferred = facts.wiring.inferred.iter().any(|i| i.id == on.item);
            let carried = vlans.iter().all(|vlan| facts.vlans.contains(vlan));
            let (why, fix) = if on.item == crate::wiring::appliance() {
                (
                    format!("The router drops what comes in on this port tagged with {tagged} (from {from}): the port doesn't carry {it}."),
                    "Have what is on this port send the LAN untagged, or find the switch or access point there and trust it.".to_string(),
                )
            } else {
                let why = format!(
                    "The router drops what comes from it tagged with {tagged} (from {from}): the router's {ports} doesn't carry {it}."
                );
                let fix = match (untrusted, inferred, carried) {
                    (true, _, true) => format!("Trust it: the router's {ports} then carries {tagged} tagged."),
                    (_, true, _) => "Have the switch send the LAN untagged towards the router.".to_string(),
                    _ => "Set its port to the router as its steps say: the LAN untagged, and tagged only the VLANs they list.".to_string(),
                };
                (why, fix)
            };
            Found { on: on.clone(), why, fix: Some(fix) }
        })
        .collect()
}

/// A reported switch or access point the box hears answering on the LAN untagged ([`Wiring::untagged`],
/// #199), while its last step moves its management onto the Infrastructure network's VLAN: once that
/// is picked. A fault, which clears once the box hears it on that VLAN.
fn management_vlan(facts: &Facts) -> Vec<Found> {
    let Some(network) = facts.infrastructure else { return Vec::new() };
    let vlan = network.vlan;
    facts
        .reported
        .iter()
        .filter(|r| facts.wiring.untagged.contains(&r.id))
        .map(|r| Found {
            on: ItemPort { item: r.id.clone(), port: None },
            why: format!("Its management is on the LAN untagged, not on the Infrastructure VLAN ({vlan})."),
            fix: Some(format!("Set its management VLAN to {vlan}, as its last step says.")),
        })
        .collect()
}

/// The box's own radio refused the household's Wi-Fi (#273): an anomaly on the appliance, saying what
/// it refused.
fn wifi_refused(facts: &Facts) -> Vec<Found> {
    let Some(refused) = facts.wifi_refused else { return Vec::new() };
    let refused = refused.trim().trim_end_matches('.');
    vec![Found {
        on: ItemPort { item: crate::wiring::appliance(), port: None },
        why: format!("The built-in Wi-Fi didn't start: {refused}."),
        fix: None,
    }]
}

/// How a check of the reported switch or access point `id` goes on what the plan tells of it (#199):
/// it fails while a step the router can read back isn't done, so "Settings OK" never claims more than
/// was checked. First its ports, while any has its VLAN settings other than its steps say
/// (`vlan_settings`), naming the first, with what to do; then its management, while it is on the LAN
/// untagged rather than the Infrastructure VLAN (`management_vlan`).
pub fn verdict(plan: &Plan, id: &InfrastructureId) -> Result<(), CheckFailure> {
    let on_it = |kind: AnomalyKind| plan.anomalies.iter().filter(move |a| a.key.kind == kind && a.key.on.item == *id);
    let ports: Vec<&Anomaly> = on_it(AnomalyKind::VlanSettings).collect();
    if let Some(first) = ports.first() {
        let numbers: Vec<u32> = ports.iter().filter_map(|a| a.key.on.port).collect();
        let others: Vec<String> = numbers.iter().skip(1).map(u32::to_string).collect();
        let too = match others.as_slice() {
            [] => String::new(),
            [one] => format!(" Port {one} differs too."),
            [rest @ .., last] => format!(" Ports {} and {last} differ too.", rest.join(", ")),
        };
        let fix = first.fix.as_deref().map(|fix| format!(" {fix}")).unwrap_or_default();
        return Err(CheckFailure {
            reason: CheckReason::Ports,
            why: format!("{}{fix}{too}", first.why),
            ports: numbers,
            vlan: None,
        });
    }
    if let Some(management) = on_it(AnomalyKind::ManagementVlan).next() {
        let fix = management.fix.as_deref().map(|fix| format!(" {fix}")).unwrap_or_default();
        return Err(CheckFailure {
            reason: CheckReason::ManagementVlan,
            why: format!("{}{fix}", management.why),
            ports: Vec::new(),
            vlan: plan.unwired.infrastructure_vlan,
        });
    }
    Ok(())
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A speed in Mbit/s as people read it: `100 Mbit/s`, `1 Gbit/s`, `2.5 Gbit/s`.
fn speed_text(mbps: u32) -> String {
    match mbps {
        0..1000 => format!("{mbps} Mbit/s"),
        _ => format!("{} Gbit/s", f64::from(mbps) / 1000.0),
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
        Link { ends: [near, far], source: LinkSource::Lldp, speed_mbps: None, both_can_mbps: None, signal_dbm: None }
    }

    fn ports(count: u32, links: &[(u32, &InfrastructureId)], wifi: &[u32]) -> Vec<WiredPort> {
        (1..=count)
            .map(|port| WiredPort {
                port,
                wan: false,
                wifi: wifi.contains(&port),
                connected: Some(true),
                speed_mbps: Some(1000),
                both_can_mbps: None,
                link: links.iter().find(|(p, _)| *p == port).map(|(_, item)| (*item).clone()),
                device: None,
                poe: None,
                traffic: None,
            })
            .collect()
    }

    fn attached(point: ItemPort, separation: Separation) -> Attachment {
        Attachment {
            point,
            separation,
            link_speed_mbps: None,
            signal_dbm: None,
            hardware_addresses: vec![],
            unknown: false,
        }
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
            guards: BTreeMap::new(),
            ports: vec![],
            items: BTreeMap::from([
                (hall(), ports(8, &[(8, &appliance()), (2, &desk()), (4, &attic()), (6, &inferred_hall)], &[])),
                (desk(), ports(8, &[(1, &hall())], &[])),
                (attic(), ports(2, &[(1, &hall())], &[2])),
            ]),
            vlans: BTreeMap::new(),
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
            elsewhere: BTreeMap::new(),
            trunks: vec![3],
            cut_off: crate::wiring::CutOff::default(),
            dropped: Vec::new(),
            untagged: BTreeSet::new(),
            unplaced: Vec::new(),
            learned_at: BTreeMap::new(),
            without_untrusted: None,
        }
    }

    fn reported(id: InfrastructureId, kind: InfrastructureKind, places_devices: bool) -> Reported {
        Reported { id, kind, places_devices, connected_unasked: false, mac_authentication: MacAuthentication::Unknown }
    }

    /// `reported`, where a device has connected without it asking RADIUS.
    fn connected(reported: Reported) -> Reported {
        Reported { connected_unasked: true, ..reported }
    }

    /// Every switch and access point of the household, none of which has asked RADIUS yet: the
    /// laptop has connected on the hall switch, and the phone on the attic access point's Wi-Fi,
    /// since; nobody on the desk switch.
    fn none_asked() -> Vec<Reported> {
        vec![
            connected(reported(hall(), InfrastructureKind::Switch, false)),
            reported(desk(), InfrastructureKind::Switch, false),
            connected(reported(attic(), InfrastructureKind::AccessPoint, false)),
        ]
    }

    fn planned(wiring: &Wiring, reported: &[Reported], accepted: &[AnomalyKey]) -> Plan {
        plan(Facts { accepted, ..facts_of(wiring, reported) })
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
                snmp_community: Some("kx7mq2r9tw4hb8np".into()),
                trunks: vec![2, 4, 8],
                vlans: vec![10, 20, 30, 40, 99],
                infrastructure_vlan: Some(99),
                infrastructure_subnet: Some("192.168.61.0/24".into()),
                mab: vec![1, 3, 5, 7],
                untagged: vec![6],
                disabled: vec![],
                radius_server: Some("192.168.61.1".into()),
                radius_port: 1812,
                radius_secret: Some("abc23def45ghj67kmn89pqrs".into()),
                disconnect_port: 3799,
                extender: false,
                mac_authentication: MacAuthentication::Unknown,
            }
        );
    }

    #[test]
    fn one_whose_ports_arent_known_gets_every_step_but_the_ports_by_role() {
        let mut wiring = household();
        wiring.links.retain(|l| l.ends[1].item != desk());

        let plan = planned(&wiring, &none_asked(), &[]);

        assert_eq!(
            plan.unwired,
            HandSetup {
                snmp_community: Some("kx7mq2r9tw4hb8np".into()),
                trunks: vec![],
                vlans: vec![10, 20, 30, 40, 99],
                infrastructure_vlan: Some(99),
                infrastructure_subnet: Some("192.168.61.0/24".into()),
                mab: vec![],
                untagged: vec![],
                disabled: vec![],
                radius_server: Some("192.168.61.1".into()),
                radius_port: 1812,
                radius_secret: Some("abc23def45ghj67kmn89pqrs".into()),
                disconnect_port: 3799,
                extender: false,
                mac_authentication: MacAuthentication::Unknown,
            }
        );
        assert_eq!(
            plan.items[&hall()].hand_setup,
            HandSetup { trunks: vec![2, 4, 8], mab: vec![1, 3, 5, 7], untagged: vec![6], ..plan.unwired.clone() }
        );
    }

    #[test]
    fn an_extender_joins_the_wifi_in_extender_mode_with_no_trunk_and_its_own_ports_and_wifi_by_mab() {
        // The landing extender on the attic's Wi-Fi: its Ethernet port 1 empty, its radio port 2.
        let landing = InfrastructureId("4".into());
        let mut wiring = household();
        wiring.items.insert(landing.clone(), ports(2, &[], &[2]));
        wiring.links.push(Link {
            source: LinkSource::WifiClient,
            signal_dbm: Some(-67),
            ..link(at(&attic(), None), at(&landing, None))
        });
        let mut reported = none_asked();
        reported.push(super::Reported {
            id: landing.clone(),
            kind: InfrastructureKind::AccessPoint,
            places_devices: false,
            connected_unasked: false,
            mac_authentication: MacAuthentication::Unknown,
        });

        let plan = planned(&wiring, &reported, &[]);

        let extender = &plan.items[&landing];
        assert_eq!(extender.roles, BTreeMap::from([(1, PortRole::Mab), (2, PortRole::Mab)]));
        assert_eq!(
            extender.hand_setup,
            HandSetup { mab: vec![1, 2], extender: true, ..plan.unwired.clone() },
            "no port is its way up: it joins the network's Wi-Fi"
        );
        assert!(!plan.items[&attic()].hand_setup.extender, "the attic is cabled");
        assert!(!plan.unwired.extender);
    }

    #[test]
    fn a_switch_whose_way_up_isnt_known_has_no_port_by_role_so_none_can_cut_it_off() {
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
        assert!(on(&desk()).is_none(), "nobody connected on the desk switch, so nothing shows it");
    }

    #[test]
    fn a_model_known_to_lack_mab_gets_no_mab_its_ports_but_the_trunks_stay_on_the_lan_untagged() {
        // The hall switch is a model known to lack MAC authentication (#193), as a GS1900 is.
        let mut reported = none_asked();
        reported[0].mac_authentication = MacAuthentication::Unsupported;

        let plan = planned(&household(), &reported, &[]);

        let item = &plan.items[&hall()];
        assert_eq!(item.roles[&8], PortRole::Trunk, "its uplink still carries the VLANs");
        assert_eq!(item.roles[&4], PortRole::Trunk, "and so does its port to the attic access point");
        assert_eq!(item.roles[&5], PortRole::Untagged, "the laptop alone: no MAB, so the LAN untagged");
        assert_eq!(item.roles[&1], PortRole::Untagged, "an empty port");
        assert_eq!(
            item.hand_setup,
            HandSetup {
                snmp_community: Some("kx7mq2r9tw4hb8np".into()),
                trunks: vec![2, 4, 8],
                mab: vec![],
                untagged: vec![1, 3, 5, 6, 7],
                mac_authentication: MacAuthentication::Unsupported,
                ..plan.unwired.clone()
            }
        );
        assert_eq!(plan.items[&attic()].hand_setup.mac_authentication, MacAuthentication::Unknown);
        let no_group_vlan = plan
            .anomalies
            .iter()
            .find(|a| a.key == AnomalyKey { kind: AnomalyKind::NoGroupVlan, on: at(&hall(), None) })
            .expect("a device connected on it, as on any switch that never asked RADIUS");
        assert_eq!(
            no_group_vlan.fix.as_deref(),
            Some(
                "This model can't do MAC authentication (MAB). Only a switch that can puts devices on their group's VLAN."
            )
        );
    }

    #[test]
    fn a_freshly_trusted_switch_has_no_no_group_vlan_until_a_device_on_it_connects_without_it_asking_radius() {
        let no_group_vlan = |plan: &Plan| -> Vec<String> {
            plan.anomalies.iter().filter(|a| a.key.kind == AnomalyKind::NoGroupVlan).map(|a| a.key.id()).collect()
        };
        let the_hall = |places_devices| reported(hall(), InfrastructureKind::Switch, places_devices);

        let fresh = planned(&household(), &[the_hall(false)], &[]);
        let connected_unasked = planned(&household(), &[connected(the_hall(false))], &[]);
        let asked = planned(&household(), &[connected(the_hall(true))], &[]);

        assert_eq!(no_group_vlan(&fresh), Vec::<String>::new(), "the laptop on it is no evidence yet");
        assert_eq!(no_group_vlan(&connected_unasked), ["no_group_vlan:1"]);
        assert_eq!(no_group_vlan(&asked), Vec::<String>::new(), "a switch that asked RADIUS never has it");
    }

    #[test]
    fn once_a_switch_has_asked_radius_it_puts_devices_on_their_vlan() {
        let asked = vec![
            connected(reported(hall(), InfrastructureKind::Switch, true)),
            reported(desk(), InfrastructureKind::Switch, false),
            connected(reported(attic(), InfrastructureKind::AccessPoint, true)),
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
        // A device plugged into the desk switch's port 3 connects, which brings its anomaly.
        wiring.attachments.insert(DeviceId("8".into()), attached(at(&desk(), Some(3)), Separation::Weak));
        let mut reported = none_asked();
        reported[1] = connected(reported[1].clone());

        let plan = planned(&wiring, &reported, &accepted);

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
            connected: speed.map(|_| true),
            speed_mbps: speed,
            both_can_mbps: both_can,
            link: None,
            device: Some(television.clone()),
            poe: None,
            traffic: None,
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
    fn what_a_switch_nobody_trusted_yet_tells_of_its_cables_is_no_anomaly() {
        // The hall switch isn't trusted: its slow link to the desk switch, and the laptop's slow cable
        // on its port 5, are only what it tells, which places it and nothing else (#175).
        let mut wiring = household();
        let link = wiring.links.iter_mut().find(|l| l.ends[1].item == desk()).unwrap();
        (link.speed_mbps, link.both_can_mbps) = (Some(1000), Some(2500));
        let laptop = wiring.items.get_mut(&hall()).unwrap().iter_mut().find(|p| p.port == 5).unwrap();
        (laptop.device, laptop.speed_mbps, laptop.both_can_mbps) = (Some(DeviceId("2".into())), Some(100), Some(1000));
        let trusted = |reported: Vec<Reported>| reported.into_iter().filter(|r| r.id != hall()).collect::<Vec<_>>();

        assert_eq!(slow(&planned(&wiring, &none_asked(), &[])).len(), 2, "both, once it is trusted");
        let plan = planned(&wiring, &trusted(none_asked()), &[]);

        assert!(slow(&plan).is_empty(), "{:?}", slow(&plan));
        assert!(!plan.items.contains_key(&hall()), "no steps by port either");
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
    fn a_slow_cable_is_a_fault_which_cant_be_accepted_and_clears_once_fixed() {
        // Accepted by a build from before faults couldn't be.
        let accepted = [AnomalyKey { kind: AnomalyKind::SlowCable, on: at(&appliance(), Some(2)) }];

        let slow_now = planned(&with_the_television_on_port_2(Some(100), Some(1000)), &none_asked(), &accepted);
        let fixed = planned(&with_the_television_on_port_2(Some(1000), Some(1000)), &none_asked(), &accepted);

        assert_eq!(AnomalyKind::SlowCable.keep(), None);
        assert!(!slow(&slow_now)[0].accepted);
        assert!(open(&slow_now).contains(&"slow_cable:appliance:2".to_string()));
        assert!(slow(&fixed).is_empty());
    }

    #[test]
    fn a_limitation_the_owner_may_live_with_names_what_accepting_it_keeps() {
        assert_eq!(AnomalyKind::NoGroupVlan.keep(), Some("Keep apart by address only"));
        assert_eq!(AnomalyKind::SharedPort.keep(), Some("Leave them on one port"));
        assert_eq!(AnomalyKind::VlanSettings.keep(), None, "a fault");
    }

    fn vlans(pvid: u16, tagged: &[u16], untagged: &[u16]) -> PortVlans {
        PortVlans {
            pvid: Some(pvid),
            tagged: tagged.iter().copied().collect(),
            untagged: untagged.iter().copied().collect(),
        }
    }

    /// The household, with the hall switch telling its VLAN settings: set up as its steps say (its
    /// trunks on ports 2, 4 and 8, every other port as it came: the LAN untagged), but `wrong` ports.
    fn read_back(wrong: &[(u32, PortVlans)]) -> Wiring {
        let mut wiring = household();
        let set: BTreeMap<u32, PortVlans> = (1..=8)
            .map(|port| match wrong.iter().find(|(p, _)| *p == port) {
                Some((_, vlans)) => (port, vlans.clone()),
                None if [2, 4, 8].contains(&port) => (port, vlans(1, &[10, 20, 30, 40, 99], &[1])),
                None => (port, vlans(1, &[], &[1])),
            })
            .collect();
        wiring.vlans.insert(hall(), set);
        wiring
    }

    fn settings_anomalies(plan: &Plan) -> Vec<(String, String, Option<String>)> {
        plan.anomalies
            .iter()
            .filter(|a| a.key.kind == AnomalyKind::VlanSettings)
            .map(|a| (a.key.id(), a.why.clone(), a.fix.clone()))
            .collect()
    }

    #[test]
    fn a_switch_set_up_as_its_steps_say_has_no_vlan_settings_anomaly() {
        let plan = planned(&read_back(&[]), &none_asked(), &[]);

        assert_eq!(settings_anomalies(&plan), []);
    }

    #[test]
    fn a_switch_that_doesnt_tell_its_vlan_settings_isnt_checked() {
        let plan = planned(&household(), &none_asked(), &[]);

        assert_eq!(settings_anomalies(&plan), []);
    }

    #[test]
    fn a_trunk_missing_group_vlans_is_an_anomaly_on_its_port_saying_what_differs() {
        // The trunk to the desk switch carries only VLANs 10 and 40.
        let plan = planned(&read_back(&[(2, vlans(1, &[10, 40], &[1]))]), &none_asked(), &[]);

        assert_eq!(
            settings_anomalies(&plan),
            [(
                "vlan_settings:1:2".to_string(),
                "Port 2 isn't set up as the steps say: VLANs 20, 30 and 99 aren't tagged on it.".to_string(),
                Some(
                    "Make port 2 a trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged."
                        .to_string()
                ),
            )]
        );
    }

    #[test]
    fn a_trunk_missing_only_the_infrastructure_vlan_is_an_anomaly_too() {
        let plan = planned(&read_back(&[(8, vlans(1, &[10, 20, 30, 40], &[1]))]), &none_asked(), &[]);

        let why: Vec<String> = settings_anomalies(&plan).into_iter().map(|(_, why, _)| why).collect();
        assert_eq!(why, ["Port 8 isn't set up as the steps say: VLAN 99 isn't tagged on it."]);
    }

    #[test]
    fn each_role_is_checked_for_what_its_steps_say() {
        let groups = [10, 20, 30, 40];
        let said = |role, set: PortVlans| differences(role, &set, &groups);
        let trunk = vlans(1, &[10, 20, 30, 40], &[1]);

        assert_eq!(said(PortRole::Trunk, trunk.clone()), Vec::<String>::new());
        assert_eq!(
            said(PortRole::Trunk, PortVlans { tagged: [99].into(), ..trunk.clone() }),
            ["VLANs 10, 20, 30 and 40 aren't tagged on it"],
            "another VLAN tagged on a trunk does no harm"
        );
        assert_eq!(
            said(PortRole::Trunk, vlans(10, &[20, 30, 40], &[10])),
            ["its PVID is 10, not 1", "the LAN (VLAN 1) isn't untagged on it", "VLAN 10 is untagged on it, not tagged"],
            "an access port on VLAN 10 where the steps say trunk"
        );

        assert_eq!(said(PortRole::Mab, vlans(1, &[], &[1])), Vec::<String>::new(), "as switches come");
        assert_eq!(
            said(PortRole::Mab, vlans(20, &[], &[20])),
            Vec::<String>::new(),
            "MAC authentication put the device on its group's VLAN"
        );
        assert_eq!(said(PortRole::Mab, vlans(99, &[], &[99])), ["its PVID is 99, not 1"]);
        assert_eq!(said(PortRole::Mab, trunk.clone()), ["VLANs 10, 20, 30 and 40 are tagged on it"], "a trunk");

        assert_eq!(said(PortRole::Untagged, vlans(1, &[], &[1])), Vec::<String>::new());
        assert_eq!(
            said(PortRole::Untagged, vlans(20, &[10], &[20])),
            [
                "its PVID is 20, not 1",
                "the LAN (VLAN 1) isn't untagged on it",
                "VLAN 10 is tagged on it",
                "VLAN 20 is untagged on it"
            ]
        );
    }

    #[test]
    fn a_mab_port_or_one_with_an_inferred_switch_set_up_wrong_is_an_anomaly_with_its_own_fix() {
        let wiring = read_back(&[(5, vlans(1, &[10, 20, 30, 40, 99], &[1])), (6, vlans(30, &[], &[30]))]);

        let plan = planned(&wiring, &none_asked(), &[]);

        assert_eq!(
            settings_anomalies(&plan),
            [
                (
                    "vlan_settings:1:5".to_string(),
                    "Port 5 isn't set up as the steps say: VLANs 10, 20, 30, 40 and 99 are tagged on it.".to_string(),
                    Some(
                        "Leave port 5 on the LAN untagged, with MAC authentication (MAB) picking its VLAN.".to_string()
                    ),
                ),
                (
                    "vlan_settings:1:6".to_string(),
                    "Port 6 isn't set up as the steps say: its PVID is 30, not 1; the LAN (VLAN 1) isn't untagged on it; VLAN 30 is untagged on it.".to_string(),
                    Some("Leave port 6 on the LAN untagged, with no group VLAN.".to_string()),
                ),
            ]
        );
    }

    #[test]
    fn an_access_points_wifi_and_a_switch_whose_way_up_isnt_known_arent_checked() {
        let mut wiring = read_back(&[]);
        wiring
            .vlans
            .insert(attic(), BTreeMap::from([(1, vlans(1, &[10, 20, 30, 40, 99], &[1])), (2, vlans(77, &[], &[77]))]));
        wiring.vlans.insert(desk(), BTreeMap::from([(3, vlans(77, &[], &[77]))]));
        wiring.links.retain(|l| l.ends[1].item != desk());

        let plan = planned(&wiring, &none_asked(), &[]);

        assert_eq!(settings_anomalies(&plan), []);
    }

    #[test]
    fn a_vlan_settings_anomaly_is_a_fault_which_cant_be_accepted_and_clears_once_fixed() {
        let accepted = [AnomalyKey { kind: AnomalyKind::VlanSettings, on: at(&hall(), Some(2)) }];

        let wrong = planned(&read_back(&[(2, vlans(1, &[10], &[1]))]), &none_asked(), &accepted);
        let fixed = planned(&read_back(&[]), &none_asked(), &accepted);

        assert_eq!(open(&wrong), ["no_group_vlan:1", "no_group_vlan:3", "shared_port:1:6", "vlan_settings:1:2"]);
        assert_eq!(open(&fixed), ["no_group_vlan:1", "no_group_vlan:3", "shared_port:1:6"]);
    }

    // ---- a switch or an access point in the Black hole (#180) ----

    /// The household with the attic access point in the Black hole on the hall switch's port 4, its
    /// link up (`open`) or not.
    fn attic_in_the_black_hole(open: bool) -> Wiring {
        use crate::wiring::{CutOff, Through};
        let through = vec![Through { on: at(&hall(), Some(4)), to: attic(), open }];
        Wiring { cut_off: CutOff { through, ..CutOff::default() }, ..household() }
    }

    fn with_the_attic_in_the_black_hole(wiring: &Wiring) -> Plan {
        let reported = [connected(reported(hall(), InfrastructureKind::Switch, true))];
        plan(Facts {
            wiring,
            reported: &reported,
            vlans: &[10, 20, 30, 40],
            infrastructure: None,
            radius_server: Some("192.168.77.1"),
            radius_secret: Some("abc23def45ghj67kmn89pqrs"),
            snmp_community: Some("kx7mq2r9tw4hb8np"),
            accepted: &[],
            black_holed: &[(attic(), InfrastructureKind::AccessPoint)],
            following: &[],
            wifi_refused: None,
        })
    }

    #[test]
    fn the_port_to_one_in_the_black_hole_is_to_be_disabled_with_a_fault_while_its_link_is_up() {
        let plan = with_the_attic_in_the_black_hole(&attic_in_the_black_hole(true));

        let steps = &plan.items[&hall()];
        assert_eq!(steps.roles[&4], PortRole::Disabled);
        assert_eq!((steps.hand_setup.trunks.clone(), steps.hand_setup.disabled.clone()), (vec![2, 8], vec![4]));
        let found = plan.anomalies.iter().find(|a| a.key.kind == AnomalyKind::BlackHoleLink).expect("the anomaly");
        assert_eq!(found.key, AnomalyKey { kind: AnomalyKind::BlackHoleLink, on: at(&hall(), Some(4)) });
        assert_eq!(found.why, "Port 4 leads to an access point in the Black hole, and its link is up.");
        assert_eq!(found.fix.as_deref(), Some("Disable port 4."));
        assert_eq!(AnomalyKind::BlackHoleLink.keep(), None, "a fault");
    }

    #[test]
    fn once_the_port_is_down_the_fault_clears_and_the_step_stays() {
        let plan = with_the_attic_in_the_black_hole(&attic_in_the_black_hole(false));

        assert!(plan.anomalies.iter().all(|a| a.key.kind != AnomalyKind::BlackHoleLink));
        assert_eq!(plan.items[&hall()].hand_setup.disabled, [4]);
    }

    #[test]
    fn a_disabled_ports_vlan_settings_are_never_checked() {
        let mut wiring = attic_in_the_black_hole(false);
        wiring.vlans.insert(hall(), BTreeMap::from([(4, vlans(30, &[], &[30]))]));

        let plan = with_the_attic_in_the_black_hole(&wiring);

        assert!(plan.anomalies.iter().all(|a| a.key.kind != AnomalyKind::VlanSettings), "{:?}", plan.anomalies);
    }

    #[test]
    fn an_extender_in_the_black_hole_on_a_reported_access_points_wifi_is_a_fault_on_the_access_point() {
        use crate::wiring::{CutOff, Through};
        let extender = InfrastructureId("4".into());
        let through = vec![Through { on: at(&attic(), None), to: extender.clone(), open: true }];
        let wiring = Wiring { cut_off: CutOff { through, ..CutOff::default() }, ..household() };
        let reported = [reported(attic(), InfrastructureKind::AccessPoint, true)];

        let plan = plan(Facts {
            wiring: &wiring,
            reported: &reported,
            vlans: &[10, 20, 30, 40],
            infrastructure: None,
            radius_server: None,
            radius_secret: None,
            snmp_community: None,
            accepted: &[],
            black_holed: &[(extender, InfrastructureKind::AccessPoint)],
            following: &[],
            wifi_refused: None,
        });

        let found = plan.anomalies.iter().find(|a| a.key.kind == AnomalyKind::BlackHoleLink).expect("the anomaly");
        assert_eq!(found.key.on, at(&attic(), None));
        assert_eq!(found.why, "An access point in the Black hole is still on this access point's Wi-Fi.");
        assert_eq!(found.fix.as_deref(), Some("Block it from this access point's Wi-Fi."));
    }

    // ---- tagged frames the router drops (#192) ----

    fn dropped(on: ItemPort, untrusted: bool, port: u32, vlan: u16, from: &str) -> crate::wiring::Dropped {
        crate::wiring::Dropped { on, untrusted, port, vlan, hardware_address: from.into() }
    }

    fn dropping(dropped: Vec<crate::wiring::Dropped>) -> Vec<Anomaly> {
        let wiring = Wiring { dropped, ..household() };
        let plan = planned(&wiring, &none_asked(), &[]);
        plan.anomalies.into_iter().filter(|a| a.key.kind == AnomalyKind::DroppedVlan).collect()
    }

    #[test]
    fn a_switch_nobody_trusted_yet_sending_a_vlan_a_trunk_carries_is_to_be_trusted() {
        let switch = InfrastructureId("5".into());

        let found = dropping(vec![dropped(at(&switch, None), true, 2, 99, "02:00:00:00:00:31")]);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key.id(), "dropped_vlan:5");
        assert_eq!(
            found[0].why,
            "The router drops what comes from it tagged with VLAN 99 (from 02:00:00:00:00:31): the router's port 2 doesn't carry it."
        );
        assert_eq!(found[0].fix.as_deref(), Some("Trust it: the router's port 2 then carries VLAN 99 tagged."));
        assert_eq!(AnomalyKind::DroppedVlan.keep(), None, "a fault");
    }

    #[test]
    fn several_vlans_from_one_item_are_one_anomaly_and_one_no_trunk_carries_is_to_be_set_up_as_the_steps_say() {
        let found = dropping(vec![
            dropped(at(&hall(), None), false, 3, 123, "02:00:00:00:00:41"),
            dropped(at(&hall(), None), false, 3, 99, "02:00:00:00:00:41"),
        ]);

        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].key.id(), "dropped_vlan:1");
        assert_eq!(
            found[0].why,
            "The router drops what comes from it tagged with VLANs 99 and 123 (from 02:00:00:00:00:41): the router's port 3 doesn't carry them."
        );
        assert_eq!(
            found[0].fix.as_deref(),
            Some("Set its port to the router as its steps say: the LAN untagged, and tagged only the VLANs they list.")
        );
    }

    #[test]
    fn behind_an_inferred_switch_or_on_a_bare_port_it_is_on_the_switch_or_the_routers_port() {
        let found = dropping(vec![
            dropped(at(&inferred_id(&appliance(), 4), None), false, 4, 10, "02:00:00:00:00:51"),
            dropped(at(&appliance(), Some(2)), false, 2, 10, "02:00:00:00:00:52"),
        ]);

        let fixes: Vec<(String, Option<String>)> = found.into_iter().map(|a| (a.key.id(), a.fix)).collect();
        assert_eq!(
            fixes,
            [
                (
                    "dropped_vlan:appliance:2".into(),
                    Some("Have what is on this port send the LAN untagged, or find the switch or access point there and trust it.".into())
                ),
                (
                    format!("dropped_vlan:{}", inferred_id(&appliance(), 4)),
                    Some("Have the switch send the LAN untagged towards the router.".into())
                ),
            ]
        );
    }

    /// The household, with `untagged` heard answering on the LAN untagged.
    fn heard_untagged(untagged: &[InfrastructureId]) -> Wiring {
        Wiring { untagged: untagged.iter().cloned().collect(), ..household() }
    }

    fn management(plan: &Plan) -> Vec<(String, String, Option<String>)> {
        plan.anomalies
            .iter()
            .filter(|a| a.key.kind == AnomalyKind::ManagementVlan)
            .map(|a| (a.key.id(), a.why.clone(), a.fix.clone()))
            .collect()
    }

    #[test]
    fn a_reported_item_whose_management_is_on_the_lan_untagged_is_a_fault_on_it_naming_the_step() {
        let reported = [reported(hall(), InfrastructureKind::Switch, false)];

        let plan = planned(&heard_untagged(&[hall(), desk()]), &reported, &[]);

        assert_eq!(
            management(&plan),
            [(
                "management_vlan:1".to_string(),
                "Its management is on the LAN untagged, not on the Infrastructure VLAN (99).".to_string(),
                Some("Set its management VLAN to 99, as its last step says.".to_string())
            )],
            "only on one trusted: the desk switch nobody trusted is set up once it is"
        );
        assert_eq!(AnomalyKind::ManagementVlan.keep(), None, "a fault");
        let accepted = [AnomalyKey { kind: AnomalyKind::ManagementVlan, on: at(&hall(), None) }];
        assert!(planned(&heard_untagged(&[hall()]), &reported, &accepted).anomalies.iter().all(|a| !a.accepted));
        assert_eq!(management(&planned(&household(), &reported, &[])), [], "heard on its VLAN, or not at all");
    }

    #[test]
    fn with_no_infrastructure_network_its_steps_leave_the_management_on_the_lan_so_untagged_is_no_fault() {
        let reported = [reported(hall(), InfrastructureKind::Switch, false)];
        let wiring = heard_untagged(&[hall()]);
        let facts = Facts { infrastructure: None, ..facts_of(&wiring, &reported) };

        assert_eq!(management(&plan(facts)), []);
    }

    #[test]
    fn a_radio_that_refuses_the_household_wifi_is_a_fault_on_the_router_saying_what_it_refused() {
        let wiring = household();
        let reported = [];
        let refused =
            plan(Facts { wifi_refused: Some("ACS: Unable to collect survey data"), ..facts_of(&wiring, &reported) });

        let [anomaly] = refused.anomalies.as_slice() else { panic!("{:?}", refused.anomalies) };
        assert_eq!(anomaly.key, AnomalyKey { kind: AnomalyKind::WifiRefused, on: at(&appliance(), None) });
        assert_eq!(anomaly.why, "The built-in Wi-Fi didn't start: ACS: Unable to collect survey data.");
        assert_eq!(anomaly.key.id(), format!("wifi_refused:{}", appliance()));
        assert!(AnomalyKind::WifiRefused.keep().is_none(), "a fault, never accepted");
        let taken = plan(facts_of(&wiring, &reported));
        assert!(taken.anomalies.is_empty(), "it clears once the radio takes it");
    }

    fn facts_of<'a>(wiring: &'a Wiring, reported: &'a [Reported]) -> Facts<'a> {
        Facts {
            wiring,
            reported,
            vlans: &[10, 20, 30, 40, 99],
            infrastructure: Some(InfrastructureNetwork {
                subnet: crate::state::LanSubnet::slash_24(192, 168, 61),
                vlan: 99,
            }),
            radius_server: Some("192.168.61.1"),
            radius_secret: Some("abc23def45ghj67kmn89pqrs"),
            snmp_community: Some("kx7mq2r9tw4hb8np"),
            accepted: &[],
            black_holed: &[],
            following: &[],
            wifi_refused: None,
        }
    }

    #[test]
    fn a_check_fails_on_the_ports_first_naming_each_then_on_the_management_and_passes_with_neither() {
        let reported = [reported(hall(), InfrastructureKind::Switch, false)];
        let wrong = |wiring: Wiring| Wiring {
            vlans: BTreeMap::from([(
                hall(),
                BTreeMap::from([
                    (8, vlans(1, &[10, 20], &[1])),
                    (5, vlans(1, &[10], &[1])),
                    (7, vlans(1, &[30], &[1])),
                ]),
            )]),
            ..wiring
        };

        let ports = verdict(&planned(&wrong(heard_untagged(&[hall()])), &reported, &[]), &hall()).unwrap_err();
        let management = verdict(&planned(&heard_untagged(&[hall()]), &reported, &[]), &hall()).unwrap_err();
        let passes = verdict(&planned(&household(), &reported, &[]), &hall());

        assert_eq!((ports.reason, ports.ports, ports.vlan), (CheckReason::Ports, vec![5, 7, 8], None));
        assert_eq!(
            ports.why,
            "Port 5 isn't set up as the steps say: VLAN 10 is tagged on it. Leave port 5 on the LAN untagged, with MAC authentication (MAB) picking its VLAN. Ports 7 and 8 differ too."
        );
        assert_eq!((management.reason, management.vlan), (CheckReason::ManagementVlan, Some(99)));
        assert_eq!(
            management.why,
            "Its management is on the LAN untagged, not on the Infrastructure VLAN (99). Set its management VLAN to 99, as its last step says."
        );
        assert_eq!(passes, Ok(()));
        assert_eq!(verdict(&planned(&household(), &reported, &[]), &desk()), Ok(()), "nothing stands on one unplanned");
    }

    #[test]
    fn a_port_of_a_switch_the_router_sets_is_only_out_of_step_until_it_failed_to_set_it() {
        let reported = [reported(hall(), InfrastructureKind::Switch, false)];
        let wiring = Wiring {
            vlans: BTreeMap::from([(hall(), BTreeMap::from([(5, vlans(1, &[10], &[1])), (6, vlans(1, &[], &[1]))]))]),
            ..household()
        };
        let following = [hall()];
        let set_by_the_router = plan(Facts { following: &following, ..facts_of(&wiring, &reported) });
        let failed = plan(facts_of(&wiring, &reported));

        assert_eq!(set_by_the_router.items[&hall()].out_of_step, BTreeSet::from([5]));
        assert!(
            set_by_the_router.anomalies.iter().all(|a| a.key.kind != AnomalyKind::VlanSettings),
            "{:?}",
            set_by_the_router.anomalies
        );
        assert_eq!(verdict(&set_by_the_router, &hall()), Ok(()), "its check fails on none of it");
        assert_eq!(failed.items[&hall()].out_of_step, BTreeSet::from([5]));
        let on_five = failed.anomalies.iter().find(|a| a.key.kind == AnomalyKind::VlanSettings).unwrap();
        assert_eq!(on_five.key.on.port, Some(5));
        assert_eq!(
            on_five.fix.as_deref(),
            Some("Leave port 5 on the LAN untagged, with MAC authentication (MAB) picking its VLAN."),
            "what to do by hand"
        );
    }
}
