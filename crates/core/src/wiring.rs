//! The wiring (pure): how the household's network is cabled, as the appliance works it out from
//! what it hears and what its switches and access points tell it. Facts in ([`Facts`]), the
//! [`Wiring`] out: each port of the box and of each switch or access point it read, with its speed
//! and what is on it, the links between items of infrastructure, the inferred switches, each
//! device's attachment point and separation, and the box's ports that carry the group VLANs.
//!
//! **What a switch or an access point nobody trusted yet tells is for placing it, and nothing else**
//! (#175). The appliance reads it over SNMP as it reads a reported one, and its reading places it,
//! and what is behind it, as a reported one's does: so an access point behind a switch nobody trusted
//! yet hangs behind that switch, not off the box. What the router relies on stays with trust: only a
//! reported one behind a box port has the port carry the group VLANs ([`Wiring::trunks`]); only a
//! reported one that asked the appliance's RADIUS server keeps devices strongly separated; and only a
//! reported one has a plan, steps by port and anomalies ([`crate::plan`]), but for the tagged frames
//! the box drops on its ports, which say what cuts one off ([`Wiring::place_dropped`], #192). One in
//! the Black hole is neither: it is off the network, and counts as one more address where it is
//! heard.
//!
//! **On each of the box's ports but the WAN's**, from who the HAL last heard there:
//!
//! - one or more switches or access points the appliance found are heard there (reported, or not
//!   trusted yet): they are behind the port, as a tree (below), and the port's link is to its root
//!   (source `box_port`);
//! - else several are heard there (a device counts once whichever of its hardware addresses was
//!   heard; anything else, such as a switch or an access point in the Black hole, counts by its own
//!   address): an inferred switch is there (source `several_addresses`), and its devices have weak
//!   separation;
//! - else one device is heard there: it is alone on the port, its attachment point is the port, and
//!   its separation is strong.
//!
//! **The tree behind a box port** is worked out from each switch's or access point's reading over
//! SNMP ([`crate::readings`]), where there is one:
//!
//! - a switch's **uplink**, the port towards the box, is the one it tells as its uplink outright, as
//!   an OpenWrt read over ubus does (#214); or else the one where it learned the box's own address
//!   (#443); or else, where it didn't, the one where it learned the most addresses the box didn't
//!   hear on this port, such as those on its other ports. A box that just started has heard almost
//!   nobody, so that last one may be any port;
//! - two items whose LLDP names one the other are linked port to port (source `lldp`); the far end's
//!   port is the one its own reading names the near one on, or else the one its LLDP port id names;
//! - else an item is linked to the switch that learned it on a port other than its uplink, the
//!   nearest one where several did (the port that learned the fewest addresses), from that port to
//!   the item's uplink (source `forwarding_table`);
//! - an item an access point lists among its **Wi-Fi clients** is an extender on that access point's
//!   Wi-Fi (source `wifi_client`, #174): linked to it with no port at either end, with the signal the
//!   access point hears it at, whatever LLDP or the forwarding tables say;
//! - the **root**, linked to the box's port at its uplink, is the item no other learned that way,
//!   whose uplink no LLDP link ends at; the first found where that doesn't tell, a reported one
//!   before one not trusted yet. An item no link reaches from the root has no link until a reading
//!   tells where it is.
//!
//! **Behind a switch**, each device is at the port of the switch nearest it (furthest from the box)
//! that learned it, but its uplink: behind a link there, it is attached to the item at the link's far
//! end; on an access point's radio, to the access point; with others there that no link leads to, to
//! the inferred switch on that port (source `several_addresses`); alone there, to the port itself. A
//! device no switch learned is attached to the root, with no port, until a reading tells where it is:
//! the engine reads the switches a second after it hears one turn up or ask for an address (#182). Its separation is weak, since it is on the LAN
//! untagged behind a switch, but alone on a port of a switch, or on the Wi-Fi of an access point, that
//! has asked the appliance's RADIUS server (`asked_radius`, only ever a reported one): the plan has
//! MAB there, or a VLAN per Wi-Fi client, so it is on its group's VLAN, strongly separated.
//! So is a Wi-Fi client of an adopted access point that tells its Wi-Fi puts each on its group's VLAN
//! without RADIUS ([`ItemReading::wifi_by_group`], #434).
//! On a model without MAB, a RADIUS request for Wi-Fi says nothing about wired clients.
//!
//! **A Wi-Fi client an access point lists** with its signal ([`ItemReading::stations`], #155) is on
//! that access point's Wi-Fi, with that signal, whatever the forwarding tables say: the access point
//! knows who is associated with it now, where a forwarding table may still hold where a client was
//! minutes ago. Where no access point lists it, it is where the forwarding tables put it, with no
//! signal: on an access point's radio, or behind its link, it is on the access point's Wi-Fi all the
//! same.
//!
//! **A device is where each of its hardware addresses on the network now was last heard** (#256), so a
//! laptop with its cable and its Wi-Fi both up is in two places: [`Wiring::attachments`] holds the
//! place of its newest address, [`Wiring::elsewhere`] the others. Two of its addresses at one place
//! are one place, so they never make an inferred switch. With none of them on the network, it is where
//! its newest heard address was last heard, so a device that moves port, or comes back with another
//! address, follows, and an old address that went away doesn't keep it on a port. Nothing heard is
//! ever taken out, so a device that left is still counted where it was last heard: its attachment
//! point stays where it was. Not even a HAL that starts again, and has heard nobody yet, moves anyone: each stays
//! where the HAL before it last heard them until the new one hears them
//! ([`crate::observations::Ports::heard`]), so a switch keeps its port, and the port its trunk,
//! across the restart (#204). The WAN's port is the internet's: nothing heard there is wired.
//!
//! **An extender** reaches the network over its own radio, so that is its uplink by its forwarding
//! table, and its own Wi-Fi clients are there too: they are placed by the clients it lists. What it
//! learned there is never placed on it.
//!
//! **A switch gone silent** is heard nowhere, though what it passes on still is: nothing would join what
//! is behind it, and the map would forget how the home is cabled. [`drawn`] has it where the links held
//! to those behind it say, when two or more of them on one box port hang together no other way
//! ([`gone_silent`]). That is for clients to see alone: nothing the appliance sets goes by it, so
//! everything else goes by [`wire`].
//!
//! Links are only what the appliance works out: nobody sets or confirms one (#160). Where it can't
//! tell a link's port, the end has none, and clients draw the cable to the item, not to a port.
//!
//! What each reported switch must be set to, and where the network doesn't carry that out, is worked
//! out from the wiring by the plan ([`crate::plan`]).

use std::collections::{BTreeMap, BTreeSet};

use wrenway_hal::{DroppedVlan, HeardAddress, PortSpeed};

use crate::{
    observations::{Readings, SeenDevice},
    readings::{ItemReading, PortVlans},
    resources::{ItemPort, LinkSource, MacAuthentication, Separation},
    state::{DeviceId, InfrastructureId},
};

/// The appliance's own id as an item of infrastructure.
pub const APPLIANCE: &str = "appliance";

/// The appliance's own id, as an [`InfrastructureId`].
pub fn appliance() -> InfrastructureId {
    InfrastructureId(APPLIANCE.into())
}

/// What the wiring is worked out from.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    /// Every port of the box, by its number, as the HAL named them.
    pub ports: &'a [u32],
    /// The WAN's port, if there is one.
    pub wan: Option<u32>,
    /// Every hardware address the HAL heard, with the port it was last heard on.
    pub heard: &'a [HeardAddress],
    /// The box's own hardware address on the LAN, lowercase, once a HAL told it.
    pub box_address: Option<&'a str>,
    /// Every hardware address on the network now, lowercase (#256): a device is in each place one of
    /// these of its addresses was last heard.
    pub online: &'a BTreeSet<String>,
    /// What each port runs at, as the HAL last reported it.
    pub speeds: &'a BTreeMap<u32, PortSpeed>,
    /// Every device.
    pub devices: &'a [SeenDevice],
    /// The switches and access points the appliance knows (reported), by id and hardware address,
    /// in the order they were first found.
    pub known: &'a [(InfrastructureId, String)],
    /// The switches and access points found that nobody trusted yet, but those in the Black hole, by
    /// id and hardware address, in the order they were first found: placed by what they and their
    /// neighbours tell, and relied on for nothing (#175).
    pub untrusted: &'a [(InfrastructureId, String)],
    /// The switches and access points in the Black hole, by id and hardware address, in the order they
    /// were found (#180): placed as one nobody trusted yet is, by the reading each had when it went in
    /// and the link the wiring last had to it ([`Readings::held`]), relied on for nothing, and cutting
    /// off what is behind them ([`Wiring::cut_off`]).
    pub black_holed: &'a [(InfrastructureId, String)],
    /// The latest reading of each reported switch or access point that answered over SNMP.
    pub readings: &'a Readings,
    /// Items that have asked RADIUS, and whether their Ethernet ports can do MAC authentication.
    /// A Wi-Fi router can ask for its stations while leaving wired clients on the untagged LAN.
    pub asked_radius: &'a BTreeMap<InfrastructureId, MacAuthentication>,
}

/// How the network is cabled, as far as the appliance can tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wiring {
    /// Each of the box's ports, in order.
    pub ports: Vec<WiredPort>,
    /// The ports of each reported switch or access point the wiring reaches and has a reading of, in
    /// order.
    pub items: BTreeMap<InfrastructureId, Vec<WiredPort>>,
    /// What each reported switch or access point that answered tells of its ports' VLAN settings, by
    /// port, where it tells them (Q-BRIDGE-MIB), for the plan to check against its hand-setup steps.
    pub vlans: BTreeMap<InfrastructureId, BTreeMap<u32, PortVlans>>,
    /// The bridge guard last read back on each unit.
    pub guards: BTreeMap<InfrastructureId, wrenway_adoption::reading::Guard>,
    /// Every link, in the order of the box's ports, each port's from the box outwards.
    pub links: Vec<Link>,
    /// Every inferred switch, in the order of the links to them.
    pub inferred: Vec<InferredSwitch>,
    /// Each device heard on a port that isn't the WAN's: where it is, and how strongly it is kept
    /// apart there. A device in several places at once (#256) is here at the place of its newest
    /// hardware address, and in [`Wiring::elsewhere`] at the others.
    pub attachments: BTreeMap<DeviceId, Attachment>,
    /// The other places each device is on now (#256), as a laptop with its cable and its Wi-Fi both
    /// up: by its newest hardware address there, newest first.
    pub elsewhere: BTreeMap<DeviceId, Vec<Attachment>>,
    /// The box's ports that carry every group VLAN tagged: those with a switch or an access point
    /// the appliance knows (reported) behind them, in order. Never one with only switches and access
    /// points nobody trusted yet, an inferred switch, a device alone, or nothing on it, nor the WAN's:
    /// a device there can't be let tag itself into another group's VLAN.
    pub trunks: Vec<u32>,
    /// What the switches and access points in the Black hole cut off (#180).
    pub cut_off: CutOff,
    /// Each VLAN the box drops what comes in tagged with on one of its ports, since the port doesn't
    /// carry it (#192), placed ([`Wiring::place_dropped`]).
    pub dropped: Vec<Dropped>,
    /// The reported switches and access points the box hears answering on the LAN untagged now, by
    /// id (#199): their management isn't on the Infrastructure network's VLAN. One heard on a VLAN,
    /// or offline, isn't, nor one of a model managed on the LAN (#291).
    pub untagged: BTreeSet<InfrastructureId>,
    /// The switches and access points heard on a box port beside others that nothing places (#221):
    /// no link reaches them, so where each hangs isn't known. Each with the box port, in its order.
    pub unplaced: Vec<(InfrastructureId, u32)>,
    /// Each switch and access point no link reaches, at the port furthest from the box that learned
    /// it of one a link reaches, but that one's way up (#260): as far as the readings place it. What
    /// is on that port too, and can't be read, may be what keeps it from being placed.
    pub learned_at: BTreeMap<InfrastructureId, ItemPort>,
    /// The wiring without the switches and access points nobody trusted, each no more than an address
    /// heard, while there is any (#487): what the plan gives each port its role by
    /// ([`Wiring::relied_on`]), so nothing one of them says of itself or of the others changes a port.
    pub without_untrusted: Option<Box<Wiring>>,
}

/// A VLAN the box drops what comes in tagged with on one of its ports, since the port doesn't carry
/// it (#192), and who it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    /// The switch or access point that sends it, or that the device sending it is behind; else the
    /// box's port.
    pub on: ItemPort,
    /// Whether `on` is a switch or access point nobody trusted yet.
    pub untrusted: bool,
    /// The box's port.
    pub port: u32,
    pub vlan: u16,
    /// Who the HAL last heard sending it, lowercased.
    pub hardware_address: String,
}

/// What the switches and access points in the Black hole cut off, with everything behind them
/// (#180): the router can't trust one to pass traffic, since it could send frames in its devices'
/// names, so nothing that comes through it gets through.
///
/// - **Alone on one of the box's ports** (its link is to the box), that port carries nothing.
/// - **Behind a reported switch**, every address that switch learned on its port to it is dropped,
///   and the port is to be disabled by hand: the plan says so, with an anomaly while its link is up
///   ([`crate::plan`]). An extender on a reported access point's Wi-Fi is to be kept off that Wi-Fi,
///   with an anomaly while the access point lists it among its Wi-Fi clients.
/// - **Behind a switch nobody trusted yet**, only what the wiring places behind it is dropped, as best
///   it can be.
///
/// Every device, switch, access point and inferred switch the wiring places behind it is dropped in
/// each case. Devices on the same switch behind it still reach each other there, since that traffic
/// never reaches the router. One in the Black hole behind another is cut off with it, and adds
/// nothing of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CutOff {
    /// The box's ports a switch or an access point in the Black hole is on: they carry nothing.
    pub ports: Vec<u32>,
    /// Each port of a reported switch or access point, or its Wi-Fi (no port), that leads to one in
    /// the Black hole, in the order of the links.
    pub through: Vec<Through>,
    /// Every switch, access point and inferred switch in the Black hole or behind one.
    pub items: BTreeSet<InfrastructureId>,
    /// Every device behind one, in one of its places at least.
    pub devices: BTreeSet<DeviceId>,
    /// Every hardware address dropped for it, lowercased: those of the items and devices behind it,
    /// those heard behind its inferred switches, and those a reported switch learned on its port to
    /// it.
    pub addresses: BTreeSet<String>,
}

/// A port of a reported switch or access point, or its Wi-Fi (no port), that leads to a switch or an
/// access point in the Black hole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Through {
    pub on: ItemPort,
    /// The one in the Black hole it leads to.
    pub to: InfrastructureId,
    /// Whether it still carries it: the port's link is up, or the access point still lists it among
    /// its Wi-Fi clients.
    pub open: bool,
}

impl Wiring {
    /// The wiring as far as the appliance relies on it: worked out from what is trusted alone.
    pub fn relied_on(&self) -> &Wiring {
        self.without_untrusted.as_deref().unwrap_or(self)
    }

    /// Every place `device` is on now (#256): the one of its newest hardware address first.
    pub fn attachment_points(&self, device: &DeviceId) -> impl Iterator<Item = &Attachment> {
        self.attachments.get(device).into_iter().chain(self.elsewhere.get(device).into_iter().flatten())
    }

    /// Has the devices nothing tells the place of on an access point's Wi-Fi, where it is all there is
    /// behind a box port (`access_point` says which items are one), but for those online that it would
    /// have told of: with nothing else there, they can only be on its Wi-Fi, unless it says they aren't.
    pub fn on_the_only_access_point(&mut self, facts: &Facts, access_point: impl Fn(&InfrastructureId) -> bool) {
        let alone = |id: &InfrastructureId| {
            self.links.iter().all(|l| l.ends[0].item != *id)
                && self.links.iter().filter(|l| l.ends[1].item == *id).all(|l| {
                    l.ends[0].item == appliance() && !self.unplaced.iter().any(|(_, on)| Some(*on) == l.ends[0].port)
                })
        };
        let only: BTreeSet<&InfrastructureId> =
            self.links.iter().map(|l| &l.ends[1].item).filter(|id| access_point(id) && alone(id)).collect();
        for place in self.attachments.values_mut().chain(self.elsewhere.values_mut().flatten()) {
            let tells =
                facts.readings.get(&place.point.item).is_some_and(|r| r.forwarding_table || !r.stations.is_empty());
            let online = place.hardware_addresses.iter().any(|a| facts.online.contains(a));
            if only.contains(&place.point.item) && !(tells && online) {
                place.unknown = false;
            }
        }
    }

    /// Puts `device` at `attachment`, as well as wherever else it is; settled by [`settle`].
    fn attach(&mut self, device: DeviceId, attachment: Attachment) {
        self.elsewhere.entry(device).or_default().push(attachment);
    }

    /// Whether the link that reaches `id` is over an access point's Wi-Fi: `id` is an extender.
    pub fn over_wifi(&self, id: &InfrastructureId) -> bool {
        self.links.iter().any(|l| l.ends[1].item == *id && l.source == LinkSource::WifiClient)
    }

    /// Whether the way up from `id` to the box passes over an access point's Wi-Fi: `id` is an
    /// extender, or behind one (#203). One no link reaches isn't.
    pub fn reached_over_wifi(&self, id: &InfrastructureId) -> bool {
        let mut passed = vec![id.clone()];
        let mut at = id;
        while let Some(link) = self.links.iter().find(|l| l.ends[1].item == *at) {
            if link.source == LinkSource::WifiClient {
                return true;
            }
            at = &link.ends[0].item;
            if passed.contains(at) {
                return false;
            }
            passed.push(at.clone());
        }
        false
    }

    /// Places each VLAN the HAL reports the box drops on one of its ports (`dropped`, #192): on the
    /// switch or access point found (`known`, reported, or `untrusted`) whose hardware address sent
    /// it; else on the item the box's port links to (a device behind a switch sent it); else on the
    /// box's port. One in the Black hole, or cut off by one, is no anomaly: nothing from there is
    /// meant to get through.
    pub fn place_dropped(
        &mut self,
        dropped: &[DroppedVlan],
        known: &[(InfrastructureId, String)],
        untrusted: &[(InfrastructureId, String)],
        black_holed: &[(InfrastructureId, String)],
    ) {
        let found = |address: &str| {
            let is = |(_, a): &&(InfrastructureId, String)| a.eq_ignore_ascii_case(address);
            known.iter().find(is).or_else(|| untrusted.iter().find(is)).or_else(|| black_holed.iter().find(is))
        };
        let untrusted = |id: &InfrastructureId| untrusted.iter().any(|(u, _)| u == id);
        self.dropped = dropped
            .iter()
            .filter_map(|d| {
                let address = d.hardware_address.to_ascii_lowercase();
                let box_port = ItemPort { item: appliance(), port: Some(d.port) };
                let linked = || self.links.iter().find(|l| l.ends[0] == box_port).map(|l| l.ends[1].item.clone());
                let on = match found(&address).map(|(id, _)| id.clone()).or_else(linked) {
                    Some(item) => ItemPort { item, port: None },
                    None => box_port,
                };
                let holed = self.cut_off.items.contains(&on.item) || self.cut_off.addresses.contains(&address);
                (!holed).then(|| Dropped {
                    untrusted: untrusted(&on.item),
                    on,
                    port: d.port,
                    vlan: d.vlan,
                    hardware_address: address,
                })
            })
            .collect();
    }
}

/// A port of the box, or of a reported switch or access point: what it runs at, and what is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WiredPort {
    pub port: u32,
    /// Whether it is the WAN's (the box's only).
    pub wan: bool,
    /// Whether it is an access point's Wi-Fi rather than a cable's port.
    pub wifi: bool,
    /// Whether it has a link, where its NIC or its switch tells.
    pub connected: Option<bool>,
    /// The speed it runs at now, in Mbit/s.
    pub speed_mbps: Option<u32>,
    /// The fastest speed it and the far end both advertise, in Mbit/s, where it tells (the box's own
    /// ports).
    pub both_can_mbps: Option<u32>,
    /// The item its link is to: the box, a switch, an access point or an inferred switch.
    pub link: Option<InfrastructureId>,
    /// The one device alone on it.
    pub device: Option<DeviceId>,
    /// Its PoE, where it has PoE and its switch tells it (#237).
    pub poe: Option<wrenway_adoption::Poe>,
    /// Its traffic rate between its last two readings, where its switch tells its counters (#340),
    /// and on the appliance, from the HAL's (#344).
    pub traffic: Option<crate::traffic::Rate>,
}

/// A link: two ends, the one nearer the box first, and where it was worked out from.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Link {
    pub ends: [ItemPort; 2],
    pub source: LinkSource,
    pub speed_mbps: Option<u32>,
    pub both_can_mbps: Option<u32>,
    /// Over an access point's Wi-Fi, the signal it hears the far end at, in dBm.
    pub signal_dbm: Option<i32>,
}

impl Link {
    /// Its id: the end nearer the box, as `item:port`; over an access point's Wi-Fi, which carries
    /// several, `item:wifi:far`.
    pub fn id(&self) -> String {
        let [near, far] = &self.ends;
        match near.port {
            _ if self.source == LinkSource::WifiClient => format!("{}:wifi:{}", near.item, far.item),
            Some(port) => format!("{}:{port}", near.item),
            None => near.item.to_string(),
        }
    }
}

/// An inferred switch: several hardware addresses heard behind a port, none of them a switch or an
/// access point the appliance knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferredSwitch {
    pub id: InfrastructureId,
    /// The port it is behind.
    pub on: ItemPort,
    /// Every hardware address heard behind it.
    pub heard: Vec<String>,
}

/// Where a device is, and how strongly it is kept apart there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub point: ItemPort,
    pub separation: Separation,
    /// The speed of the cable it is on, in Mbit/s, where the appliance can tell: alone on a port of
    /// the box or of a reported switch, that port's.
    pub link_speed_mbps: Option<u32>,
    /// The signal its access point hears it at, in dBm, where the access point lists its Wi-Fi
    /// clients.
    pub signal_dbm: Option<i32>,
    /// Its hardware addresses that put it here, lowercase, newest first.
    pub hardware_addresses: Vec<String>,
    /// Whether nothing tells where it is: `point` is only what its box port leads to first.
    pub unknown: bool,
}

/// The id of the inferred switch behind `port` of `item`.
pub fn inferred_id(item: &InfrastructureId, port: u32) -> InfrastructureId {
    InfrastructureId(format!("inferred-{item}-{port}"))
}

/// Who is heard behind a port: a device once, whichever of its addresses; anything else by its own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Someone {
    Device(DeviceId),
    Known(InfrastructureId),
    Address(String),
}

/// The wiring the facts say: what everything the appliance sets goes by.
pub fn wire(facts: Facts) -> Wiring {
    wired(facts, false)
}

/// The wiring as clients see it: [`wire`]'s, with each switch gone silent where it was
/// ([`gone_silent`]), and what is behind each that nothing places where it says ([`behind_unplaced`]).
/// Nothing the appliance sets goes by it: a cable may have moved since.
pub fn drawn(facts: Facts) -> Wiring {
    wired(facts, true)
}

/// The wiring the facts say, with the switches gone silent where they were (`recall`), or without them.
fn wired(facts: Facts, recall: bool) -> Wiring {
    // Where each was last heard: a port of the box, or none, the box's own Wi-Fi.
    let heard: BTreeMap<&str, Option<u32>> =
        facts.heard.iter().map(|h| (h.hardware_address.as_str(), h.port)).collect();
    let port_of = |address: &str| heard.get(address.to_ascii_lowercase().as_str()).copied();

    // Who is behind each port, and on the box's own Wi-Fi (no port): each device where each of its
    // addresses on the network now was last heard (#256), and with none on it, where its newest heard
    // address was.
    let mut behind: BTreeMap<Option<u32>, BTreeSet<Someone>> = BTreeMap::new();
    let mut taken = BTreeSet::new();
    let mut counted = Counted::new();
    for device in facts.devices {
        taken.extend(device.hardware_addresses.iter().map(|a| a.to_ascii_lowercase()));
        let heard: Vec<(String, Option<u32>)> = device
            .hardware_addresses
            .iter()
            .rev()
            .filter_map(|a| port_of(a).map(|place| (a.to_ascii_lowercase(), place)))
            .collect();
        let now: Vec<(String, Option<u32>)> = heard.iter().filter(|(a, _)| facts.online.contains(a)).cloned().collect();
        let places = if now.is_empty() { heard.into_iter().take(1).collect() } else { now };
        for (_, place) in &places {
            behind.entry(*place).or_default().insert(Someone::Device(device.id.clone()));
        }
        counted.insert(device.id.clone(), places);
    }
    for (id, address) in facts.known.iter().chain(facts.untrusted).chain(facts.black_holed) {
        taken.insert(address.to_ascii_lowercase());
        if let Some(port) = port_of(address) {
            behind.entry(port).or_default().insert(Someone::Known(id.clone()));
        }
    }
    for h in facts.heard {
        if !taken.contains(&h.hardware_address.to_ascii_lowercase()) {
            behind.entry(h.port).or_default().insert(Someone::Address(h.hardware_address.to_ascii_lowercase()));
        }
    }

    let mut wiring = Wiring::default();
    // The switches gone silent placed so far: each is on one port.
    let mut recalled = BTreeSet::new();
    for &port in facts.ports {
        let speed = facts.speeds.get(&port);
        let speed_mbps = speed.and_then(|s| s.speed_mbps);
        let both_can_mbps = speed.and_then(both_can);
        let mut box_port = WiredPort {
            port,
            wan: Some(port) == facts.wan,
            wifi: false,
            connected: speed.and_then(connected),
            speed_mbps,
            both_can_mbps,
            link: None,
            device: None,
            poe: None,
            traffic: facts.readings.rate(&appliance(), port),
        };
        let here = ItemPort { item: appliance(), port: Some(port) };
        let everyone = match box_port.wan {
            true => BTreeSet::new(),
            false => behind.remove(&Some(port)).unwrap_or_default(),
        };
        let heard_here = heard_at(&facts, Some(port));
        // The switches and access points here, reported, not trusted yet or in the Black hole: the
        // reported ones first, each in the order they were found.
        let mut members: Vec<&(InfrastructureId, String)> = facts
            .known
            .iter()
            .chain(facts.untrusted)
            .chain(facts.black_holed)
            .filter(|(id, _)| everyone.contains(&Someone::Known(id.clone())))
            .collect();
        if !members.is_empty() {
            // Only a reported one behind it has the port carry the group VLANs: the router relies on
            // none it doesn't know.
            if members.iter().any(|m| facts.known.contains(m)) {
                wiring.trunks.push(port);
            }
            let mut tree = Tree::grow(&facts, &members, &heard_here);
            while let Some(silent) =
                gone_silent(&facts, &tree, &members).filter(|(id, _)| recall && !recalled.contains(id))
            {
                recalled.insert(silent.0.clone());
                // First, so that it is the root where nothing leads to it.
                members.insert(0, silent);
                tree = Tree::grow(&facts, &members, &heard_here);
                if let Some(up) = facts.readings.held.get(&silent.0).and_then(|link| link.ends[1].port) {
                    tree.uplinks.entry(silent.0.clone()).or_insert(up);
                }
            }
            for (id, _) in &members {
                if !tree.reached.iter().any(|(r, _)| r == id) {
                    wiring.unplaced.push((id.clone(), port));
                }
            }
            let root = tree.root.clone();
            // What both ends can do, as the box's NIC tells, or else as the switch's uplink does.
            let uplink =
                reading_of(&facts, &root).and_then(|r| r.ports.iter().find(|p| Some(p.port) == tree.up_port(&root)));
            wiring.links.push(Link {
                ends: [here.clone(), ItemPort { item: root.clone(), port: tree.up_port(&root) }],
                source: LinkSource::BoxPort,
                speed_mbps,
                both_can_mbps: both_can_mbps.or(uplink.and_then(|p| p.both_can_mbps)),
                signal_dbm: None,
            });
            let behind_root = ItemPort { item: root.clone(), port: None };
            box_port.link = Some(root);
            let mut lost = tree.wire(&facts, &everyone, &|id| counted_on(&counted, id, Some(port)), &mut wiring);
            if recall {
                let apart = members.iter().filter(|(id, _)| !tree.reached.iter().any(|(r, _)| r == id)).copied();
                lost = behind_unplaced(&facts, apart.collect(), &heard_here, lost, &mut wiring);
            }
            for (device, addresses) in lost {
                wiring.attach(device, Attachment { unknown: true, ..weakly(behind_root.clone(), None, addresses) });
            }
        } else if everyone.len() > 1 {
            let id = inferred_id(&appliance(), port);
            wiring.inferred.push(InferredSwitch {
                id: id.clone(),
                on: here.clone(),
                heard: heard_here.into_iter().collect(),
            });
            wiring.links.push(Link {
                ends: [here.clone(), ItemPort { item: id.clone(), port: None }],
                source: LinkSource::SeveralAddresses,
                speed_mbps,
                both_can_mbps,
                signal_dbm: None,
            });
            for device in devices(&everyone) {
                let point = ItemPort { item: id.clone(), port: None };
                let addresses = counted_on(&counted, &device, Some(port));
                wiring.attach(device, weakly(point, None, addresses));
            }
            box_port.link = Some(id);
        } else if let Some(device) = devices(&everyone).next() {
            let attachment = Attachment {
                point: here.clone(),
                separation: Separation::Strong,
                link_speed_mbps: speed_mbps,
                signal_dbm: None,
                hardware_addresses: counted_on(&counted, &device, Some(port)),
                unknown: false,
            };
            wiring.attach(device.clone(), attachment);
            box_port.device = Some(device);
        }
        wiring.ports.push(box_port);
    }
    if let Some(everyone) = behind.remove(&None) {
        on_own_wifi(&facts, &everyone, &counted, &mut wiring);
    }

    // Every item that answered has its ports, reached or not, so its sheet lists them and the plan has a
    // reported one's steps; and a reported one its VLAN settings where it tells them, for the plan to
    // check.
    for (id, _) in facts.known.iter().chain(facts.untrusted).chain(facts.black_holed) {
        if let Some(reading) = facts.readings.get(id) {
            wiring.guards.insert(id.clone(), reading.guard);
            wiring
                .items
                .entry(id.clone())
                .or_insert_with(|| reading.ports.iter().map(|p| unlinked(facts.readings, id, reading, p)).collect());
            if let Some(vlans) = reading.vlans.as_ref().filter(|_| facts.known.iter().any(|(k, _)| k == id)) {
                wiring.vlans.insert(id.clone(), vlans.clone());
            }
        }
    }
    settle(&facts, &mut wiring);
    wiring.cut_off = cut_off(&facts, &wiring);
    wiring.learned_at = learned_at(&facts, &wiring);
    wiring
}

/// Everyone the box heard at `place`, lowercased: a port of the box, or none, its own Wi-Fi.
fn heard_at(facts: &Facts, place: Option<u32>) -> BTreeSet<String> {
    facts.heard.iter().filter(|h| h.port == place).map(|h| h.hardware_address.to_ascii_lowercase()).collect()
}

/// Wires `everyone` heard on the box's own Wi-Fi. A device there is attached to the box, with no
/// port, weakly: the radio serves one network, the LAN untagged, to every access group. A switch or
/// an access point found there reaches the box over that Wi-Fi (source `wifi_client`, no port at
/// either end), each that no other of them places with a link of its own, since a radio carries
/// several; what their readings place behind them is there, as behind a box port.
fn on_own_wifi(facts: &Facts, everyone: &BTreeSet<Someone>, counted: &Counted, wiring: &mut Wiring) {
    let here = ItemPort { item: appliance(), port: None };
    let heard_here = heard_at(facts, None);
    let mut members: Vec<&(InfrastructureId, String)> = facts
        .known
        .iter()
        .chain(facts.untrusted)
        .chain(facts.black_holed)
        .filter(|(id, _)| everyone.contains(&Someone::Known(id.clone())))
        .collect();
    // Whom no tree has placed behind it.
    let mut rest = everyone.clone();
    while !members.is_empty() {
        let tree = Tree::grow(facts, &members, &heard_here);
        wiring.links.push(Link {
            ends: [here.clone(), ItemPort { item: tree.root.clone(), port: None }],
            source: LinkSource::WifiClient,
            speed_mbps: None,
            both_can_mbps: None,
            signal_dbm: None,
        });
        let unplaced = tree.wire(facts, &rest, &|id| counted_on(counted, id, None), wiring);
        rest.retain(|someone| match someone {
            Someone::Device(device) => unplaced.iter().any(|(id, _)| id == device),
            _ => true,
        });
        members.retain(|(id, _)| !tree.reached.iter().any(|(reached, _)| reached == id));
    }
    for device in devices(&rest) {
        let addresses = counted_on(counted, &device, None);
        wiring.attach(device, weakly(here.clone(), None, addresses));
    }
}

/// The hardware addresses of each device that place it, lowercase, newest first, each with where it
/// was last heard: a port of the box, or none, its own Wi-Fi ([`wire`]).
type Counted = BTreeMap<DeviceId, Vec<(String, Option<u32>)>>;

/// The addresses of `device` that place it at `place` (a port of the box, or none, its own Wi-Fi),
/// newest first.
fn counted_on(counted: &Counted, device: &DeviceId, place: Option<u32>) -> Vec<String> {
    let all = counted.get(device).into_iter().flatten();
    all.filter(|(_, p)| *p == place).map(|(a, _)| a.clone()).collect()
}

/// Each device's places, gathered in [`Wiring::elsewhere`] as the wiring found them, sorted out: the
/// place of its newest address in [`Wiring::attachments`], the others, newest first, in
/// [`Wiring::elsewhere`]. Two places at the same point are one.
fn settle(facts: &Facts, wiring: &mut Wiring) {
    for (device, mut places) in std::mem::take(&mut wiring.elsewhere) {
        // How new a place is: how late its newest address came to the device.
        let addresses = facts.devices.iter().find(|d| d.id == device).map(|d| d.hardware_addresses.as_slice());
        let age = |a: &Attachment| {
            let newest = a.hardware_addresses.first()?;
            addresses?.iter().position(|h| h.eq_ignore_ascii_case(newest))
        };
        let mut merged: Vec<Attachment> = Vec::new();
        places.sort_by_key(|a| std::cmp::Reverse(age(a)));
        for place in places {
            match merged.iter_mut().find(|m| m.point == place.point) {
                Some(m) => m.hardware_addresses.extend(place.hardware_addresses),
                None => merged.push(place),
            }
        }
        let mut merged = merged.into_iter();
        if let Some(first) = merged.next() {
            wiring.attachments.insert(device.clone(), first);
        }
        let rest: Vec<Attachment> = merged.collect();
        if !rest.is_empty() {
            wiring.elsewhere.insert(device, rest);
        }
    }
}

/// Where the readings place each switch or access point that no link reaches ([`Wiring::learned_at`]):
/// the port furthest from the box, of one a link reaches and that isn't in the Black hole, that
/// learned it, but its way up.
fn learned_at(facts: &Facts, wiring: &Wiring) -> BTreeMap<InfrastructureId, ItemPort> {
    let up = |id: &InfrastructureId| wiring.links.iter().find(|l| l.ends[1].item == *id);
    let depth = |id: &InfrastructureId| {
        let mut at = id;
        let mut depth = 0;
        while let Some(link) = up(at) {
            at = &link.ends[0].item;
            depth += 1;
            if depth > wiring.links.len() {
                break;
            }
        }
        depth
    };
    let all = || facts.known.iter().chain(facts.untrusted).chain(facts.black_holed);
    let readers: Vec<(&InfrastructureId, &ItemReading, u32)> = facts
        .known
        .iter()
        .chain(facts.untrusted)
        .filter_map(|(id, _)| {
            let reading = facts.readings.get(id)?;
            let uplink = up(id)?.ends[1].port.or(reading.uplink)?;
            Some((id, reading, uplink))
        })
        .collect();
    all()
        .filter(|(id, _)| up(id).is_none())
        .filter_map(|(id, address)| {
            let address = address.to_ascii_lowercase();
            let (_, point) = readers
                .iter()
                .filter(|(reader, ..)| *reader != id)
                .filter_map(|(reader, reading, uplink)| {
                    let on = reading.learned.iter().find(|l| l.hardware_address == address)?.port;
                    (on != *uplink).then(|| (depth(reader), ItemPort { item: (*reader).clone(), port: Some(on) }))
                })
                .max_by_key(|(depth, _)| *depth)?;
            Some((id.clone(), point))
        })
        .collect()
}

/// A reported item's port as its reading has it, with nothing on it yet.
fn unlinked(
    readings: &Readings,
    id: &InfrastructureId,
    reading: &crate::readings::ItemReading,
    p: &crate::readings::ReadPort,
) -> WiredPort {
    WiredPort {
        poe: reading.poe.get(&p.port).copied(),
        traffic: readings.rate(id, p.port),
        port: p.port,
        wan: false,
        wifi: p.wifi,
        connected: p.speed_mbps.map(|_| true),
        speed_mbps: p.speed_mbps,
        both_can_mbps: p.both_can_mbps,
        link: None,
        device: None,
    }
}

/// The devices among `everyone`.
fn devices(everyone: &BTreeSet<Someone>) -> impl Iterator<Item = DeviceId> + '_ {
    everyone.iter().filter_map(|s| if let Someone::Device(id) = s { Some(id.clone()) } else { None })
}

/// An attachment behind a switch, by `hardware_addresses`: on the LAN untagged, so weakly separated.
fn weakly(point: ItemPort, link_speed_mbps: Option<u32>, hardware_addresses: Vec<String>) -> Attachment {
    Attachment {
        point,
        separation: Separation::Weak,
        link_speed_mbps,
        signal_dbm: None,
        hardware_addresses,
        unknown: false,
    }
}

/// Adds to `wiring` what the switches and access points the box port's tree doesn't reach (`apart`) tell
/// is behind them, each that none of the others leads to a root of its own with no link to it, for
/// clients to see: a switch knows who is on its ports though nothing tells where its own cable leads.
/// One whose uplink can't be told says nothing: anyone may be that way. Gives back the devices of `lost`
/// none of them places.
fn behind_unplaced(
    facts: &Facts,
    mut apart: Vec<&(InfrastructureId, String)>,
    heard_here: &BTreeSet<String>,
    mut lost: Vec<(DeviceId, Vec<String>)>,
    wiring: &mut Wiring,
) -> Vec<(DeviceId, Vec<String>)> {
    while !apart.is_empty() {
        let tree = Tree::grow(facts, &apart, heard_here);
        apart.retain(|(id, _)| !tree.reached.iter().any(|(reached, _)| reached == id));
        let Some(up) = tree.up_port(&tree.root) else { continue };
        let devices = lost.iter().map(|(id, _)| Someone::Device(id.clone())).collect();
        let by = |id: &DeviceId| lost.iter().find(|(l, _)| l == id).map(|(_, a)| a.clone()).unwrap_or_default();
        let still = tree.wire(facts, &devices, &by, wiring);
        lost = still;
        // Where its uplink leads is what nobody knows.
        if let Some(port) = wiring.items.get_mut(&tree.root).and_then(|ps| ps.iter_mut().find(|p| p.port == up)) {
            port.link = None;
        }
        // Those it leads to are linked to it.
        wiring.unplaced.retain(|(id, _)| *id == tree.root || !tree.reached.iter().any(|(reached, _)| reached == id));
    }
    lost
}

/// The reported switch that joined `members`, heard on one box port, and is heard nowhere itself: two or
/// more of them that `tree` leads to from no other were last linked to it by cable ([`Readings::held`]).
/// Something still joins them. One of them alone may have been plugged in where the switch was.
fn gone_silent<'a>(
    facts: &Facts<'a>,
    tree: &Tree,
    members: &[&(InfrastructureId, String)],
) -> Option<&'a (InfrastructureId, String)> {
    let heard = |address: &str| facts.heard.iter().any(|h| h.hardware_address.eq_ignore_ascii_case(address));
    let mut behind: BTreeMap<&InfrastructureId, usize> = BTreeMap::new();
    for (id, _) in members.iter().filter(|(id, _)| !tree.links.iter().any(|l| l.ends[1].0 == *id)) {
        if let Some(link) = facts.readings.held.get(id).filter(|l| l.source != LinkSource::WifiClient) {
            *behind.entry(&link.ends[0].item).or_default() += 1;
        }
    }
    facts.known.iter().find(|(id, address)| behind.get(id).is_some_and(|n| *n > 1) && !heard(address))
}

/// A link worked out between two reported items behind one box port, before it is known which end is
/// nearer the box.
#[derive(Debug, Clone)]
struct Edge {
    ends: [(InfrastructureId, Option<u32>); 2],
    source: LinkSource,
    /// Over Wi-Fi, the signal the access point hears the other at.
    signal_dbm: Option<i32>,
}

/// Someone at a port of an item a tree reaches, by their addresses that put them there.
type Here<'s> = (&'s Someone, Vec<String>);

/// Where one hardware address is behind a box port ([`Tree::place`]).
enum Placed<'t> {
    /// On the Wi-Fi of the access point that lists it, at that signal.
    Station(&'t InfrastructureId, i32),
    /// At a port of an item the tree reaches (its order there), which learned it.
    At(usize, &'t InfrastructureId, u32),
    /// Nothing tells where.
    Nowhere,
}

/// The reported switches and access points behind one of the box's ports, as a tree from its root.
struct Tree {
    root: InfrastructureId,
    /// Each item's uplink, from its forwarding table.
    uplinks: BTreeMap<InfrastructureId, u32>,
    /// Each item the tree reaches, with how far from the root, in the order it reaches them.
    reached: Vec<(InfrastructureId, usize)>,
    /// Each link of the tree, from the root outwards: the end nearer the box first.
    links: Vec<Edge>,
}

impl Tree {
    /// The tree of `members`, the reported items heard on one box port (in the order they were
    /// found them), where the box heard `heard_here`.
    fn grow(facts: &Facts, members: &[&(InfrastructureId, String)], heard_here: &BTreeSet<String>) -> Tree {
        let reading = |id: &InfrastructureId| facts.readings.get(id);
        let address = |id: &InfrastructureId| {
            members.iter().find(|(m, _)| m == id).map(|(_, a)| a.to_ascii_lowercase()).unwrap_or_default()
        };
        let member_at = |address: &str| members.iter().find(|(_, a)| a.eq_ignore_ascii_case(address)).map(|(id, _)| id);

        // Each one's uplink: the port it tells as its uplink (#214), else the port that learned the
        // box itself (#443), else the one that learned the most addresses the box didn't hear here.
        let uplinks: BTreeMap<InfrastructureId, u32> = members
            .iter()
            .filter_map(|(id, _)| {
                let reading = reading(id)?;
                let the_box =
                    |l: &&wrenway_adoption::reading::Learned| Some(l.hardware_address.as_str()) == facts.box_address;
                let to_the_box = || reading.learned.iter().find(the_box).map(|l| l.port);
                if let Some(uplink) = reading.uplink.or_else(to_the_box) {
                    return Some((id.clone(), uplink));
                }
                let mut away: BTreeMap<u32, usize> = BTreeMap::new();
                for learned in reading.learned.iter().filter(|l| !heard_here.contains(&l.hardware_address)) {
                    *away.entry(learned.port).or_default() += 1;
                }
                let most = away.iter().max_by_key(|(port, n)| (**n, std::cmp::Reverse(**port)))?;
                Some((id.clone(), *most.0))
            })
            .collect();

        // What one in the Black hole tells is as it was when it went in (#180); what the others tell
        // is read now, and the freshest observation wins (#181). `placing(q, c)`: where one read now,
        // `q`, places `c` away from the box: the port it learned `c` on, or its LLDP neighbour is on,
        // or its Wi-Fi's, that isn't its uplink (`Some(None)` where it can't tell the port).
        let holed = |id: &InfrastructureId| facts.black_holed.iter().any(|(h, _)| h == id);
        let placing = |q: &InfrastructureId, c: &InfrastructureId| -> Option<Option<u32>> {
            let reading = reading(q)?;
            let (c, uplink) = (address(c), uplinks.get(q).copied());
            let learned = reading.learned.iter().find(|l| l.hardware_address == c).map(|l| l.port);
            let lldp = reading.neighbours.iter().find(|n| n.chassis.as_deref() == Some(c.as_str())).map(|n| n.port);
            if let Some(port) = learned.or(lldp).filter(|p| Some(*p) != uplink) {
                return Some(Some(port));
            }
            reading.stations.iter().any(|s| s.hardware_address == c).then_some(None)
        };
        let live = || members.iter().map(|(id, _)| id).filter(|id| !holed(id));
        // One in the Black hole that one read now places: where it told it hung is out of date.
        let read_now: BTreeSet<&InfrastructureId> = members
            .iter()
            .map(|(id, _)| id)
            .filter(|id| holed(id) && live().any(|q| placing(q, id).is_some()))
            .collect();
        // What `p`, in the Black hole, told of `c` behind it is out of date when one read now places
        // `c` elsewhere than towards `p`.
        let stale = |p: &InfrastructureId, c: &InfrastructureId| {
            holed(p)
                && live().filter(|q| *q != c).any(|q| match placing(q, c) {
                    Some(at) => placing(q, p) != Some(at),
                    None => false,
                })
        };
        let mut edges: Vec<Edge> = Vec::new();
        let joined = |edges: &[Edge], a: &InfrastructureId, b: &InfrastructureId| {
            edges.iter().any(|e| (e.ends[0].0 == *a && e.ends[1].0 == *b) || (e.ends[0].0 == *b && e.ends[1].0 == *a))
        };
        // Wi-Fi: each one an access point among them lists as a Wi-Fi client is an extender on its
        // Wi-Fi, with no port at either end. Nothing else links it.
        let mut over_wifi = BTreeSet::new();
        for (id, _) in members {
            let Some(reading) = reading(id) else { continue };
            for station in &reading.stations {
                let Some(other) = member_at(&station.hardware_address) else { continue };
                if other == id || over_wifi.contains(other) || joined(&edges, id, other) || stale(id, other) {
                    continue;
                }
                over_wifi.insert(other.clone());
                edges.push(Edge {
                    ends: [(id.clone(), None), (other.clone(), None)],
                    source: LinkSource::WifiClient,
                    signal_dbm: Some(station.signal_dbm),
                });
            }
        }
        // LLDP: each neighbour that is another of them.
        for (id, _) in members {
            if read_now.contains(id) {
                continue;
            }
            let Some(reading) = reading(id) else { continue };
            for neighbour in &reading.neighbours {
                let Some(other) = neighbour.chassis.as_deref().and_then(member_at) else { continue };
                if other == id || joined(&edges, id, other) || stale(id, other) {
                    continue;
                }
                let mine = address(id);
                let far = reading_of(facts, other)
                    .and_then(|r| r.neighbours.iter().find(|n| n.chassis.as_deref() == Some(mine.as_str())))
                    .map(|n| n.port)
                    .or(neighbour.far_port);
                edges.push(Edge {
                    ends: [(id.clone(), Some(neighbour.port)), (other.clone(), far)],
                    source: LinkSource::Lldp,
                    signal_dbm: None,
                });
            }
        }
        // Forwarding tables: each one learned by another on a port that isn't its uplink, at the
        // nearest such port.
        let mut learned_by_another = over_wifi.clone();
        for (child, child_address) in members {
            if over_wifi.contains(child) {
                continue;
            }
            let child_address = child_address.to_ascii_lowercase();
            let parent = members
                .iter()
                .filter(|(id, _)| id != child && !stale(id, child))
                .filter_map(|(id, _)| {
                    let reading = reading(id)?;
                    let uplink = *uplinks.get(id)?;
                    let on = reading.learned.iter().find(|l| l.hardware_address == child_address)?.port;
                    let here = reading.learned.iter().filter(|l| l.port == on).count();
                    (on != uplink).then_some((id, on, here))
                })
                .min_by_key(|(_, _, here)| *here);
            if let Some((parent, on, _)) = parent {
                learned_by_another.insert(child.clone());
                if !joined(&edges, parent, child) {
                    let ends = [(parent.clone(), Some(on)), (child.clone(), uplinks.get(child).copied())];
                    edges.push(Edge { ends, source: LinkSource::ForwardingTable, signal_dbm: None });
                }
            }
        }

        let lldp_end = |edges: &[Edge], id: &InfrastructureId, port: Option<u32>| {
            port.is_some()
                && edges
                    .iter()
                    .any(|e| e.source == LinkSource::Lldp && e.ends.iter().any(|end| end.0 == *id && end.1 == port))
        };
        // One in the Black hole that nothing above tells the way up of, as when the port to it was
        // disabled, hangs where the wiring last had it (#180); and so does an adopted one while it is
        // offline (#260), as when it is unplugged: whichever has a link held ([`Readings::held`]).
        for (id, _) in members.iter().filter(|(id, _)| facts.readings.held.contains_key(id)) {
            if learned_by_another.contains(id) || lldp_end(&edges, id, uplinks.get(id).copied()) {
                continue;
            }
            let Some(link) = facts.readings.held.get(id) else { continue };
            let near = &link.ends[0];
            if !members.iter().any(|(m, _)| *m == near.item) || joined(&edges, &near.item, id) {
                continue;
            }
            learned_by_another.insert(id.clone());
            edges.push(Edge {
                ends: [(near.item.clone(), near.port), (id.clone(), link.ends[1].port)],
                source: link.source,
                signal_dbm: link.signal_dbm,
            });
        }

        // The root: learned by no other, its uplink no LLDP link's end.
        let lldp_end = |id: &InfrastructureId, port: Option<u32>| lldp_end(&edges, id, port);
        let unlearned: Vec<&InfrastructureId> =
            members.iter().map(|(id, _)| id).filter(|id| !learned_by_another.contains(*id)).collect();
        let root = unlearned
            .iter()
            .find(|id| !lldp_end(id, uplinks.get(**id).copied()))
            .or(unlearned.first())
            .map(|id| (*id).clone())
            .unwrap_or_else(|| members[0].0.clone());

        // From the root outwards, each edge once, nearer end first.
        let mut reached = vec![(root.clone(), 0)];
        let mut links = Vec::new();
        let mut next = 0;
        while let Some((id, depth)) = reached.get(next).cloned() {
            next += 1;
            for edge in &edges {
                let far = match (&edge.ends[0], &edge.ends[1]) {
                    (a, b) if a.0 == id => Some((a.clone(), b.clone())),
                    (a, b) if b.0 == id => Some((b.clone(), a.clone())),
                    _ => None,
                };
                let Some((near, far)) = far else { continue };
                if reached.iter().any(|(r, _)| *r == far.0) {
                    continue;
                }
                reached.push((far.0.clone(), depth + 1));
                links.push(Edge { ends: [near, far], source: edge.source, signal_dbm: edge.signal_dbm });
            }
        }
        Tree { root, uplinks, reached, links }
    }

    /// The port of `id` that leads towards the box: the far end of the link that reached it, or for
    /// the root, its uplink.
    fn up_port(&self, id: &InfrastructureId) -> Option<u32> {
        match self.links.iter().find(|l| l.ends[1].0 == *id) {
            Some(link) => link.ends[1].1,
            None => self.uplinks.get(id).copied(),
        }
    }

    /// The item at the far end of the link from `port` of `id`, outwards.
    fn child_at(&self, id: &InfrastructureId, port: u32) -> Option<&InfrastructureId> {
        self.links.iter().find(|l| l.ends[0].0 == *id && l.ends[0].1 == Some(port)).map(|l| &l.ends[1].0)
    }

    /// Whether `port` of `id` leads towards `to`: the link from `id` on the way up from `to` leaves
    /// that port, or that port is `id`'s Wi-Fi and the link is over it.
    fn leads_to(&self, facts: &Facts, id: &InfrastructureId, port: u32, to: &InfrastructureId) -> bool {
        let mut at = to;
        let mut passed = 0;
        while let Some(link) = self.links.iter().find(|l| l.ends[1].0 == *at) {
            if link.ends[0].0 == *id {
                let wifi = reading_of(facts, id).is_some_and(|r| r.ports.iter().any(|p| p.port == port && p.wifi));
                return link.ends[0].1 == Some(port) || (link.ends[0].1.is_none() && wifi);
            }
            at = &link.ends[0].0;
            passed += 1;
            if passed > self.links.len() {
                return false;
            }
        }
        false
    }

    /// Where `address` (lowercase), heard on the box's port, is behind it: on the Wi-Fi of an access
    /// point that lists it (a device's, `listed`), else at the port nearest it, but an uplink, that
    /// learned it.
    fn place<'t>(&'t self, facts: &Facts, address: &str, listed: bool) -> Placed<'t> {
        let held = |id: &InfrastructureId| facts.black_holed.iter().any(|(h, _)| h == id);
        let points = self.reached.iter().enumerate().filter_map(|(order, (id, depth))| {
            let reading = reading_of(facts, id)?;
            let on = reading.learned.iter().find(|l| l.hardware_address == address)?.port;
            // An extender's way up is its radio, by its forwarding table.
            let up = self.up_port(id).or_else(|| self.uplinks.get(id).copied());
            (Some(on) != up).then_some((*depth, order, id, on))
        });
        // What one in the Black hole learned is as it was when it went in (#180): it places someone
        // only where what is read now leads that way, or tells nothing. The freshest observation wins
        // (#181).
        let (live, holed): (Vec<_>, Vec<_>) = points.partition(|(_, _, id, _)| !held(id));
        let live = live.into_iter().max_by_key(|(depth, ..)| *depth);
        let holed = holed.into_iter().max_by_key(|(depth, ..)| *depth);
        let still_there = |to: &InfrastructureId| live.is_none_or(|live| self.leads_to(facts, live.2, live.3, to));
        // On the Wi-Fi of an access point that lists it, nearest the box first where several do; one
        // in the Black hole, which tells of when it went in, only where none other does and what is
        // read now doesn't place it elsewhere.
        let reached =
            self.reached.iter().filter(|(id, _)| !held(id)).chain(self.reached.iter().filter(|(id, _)| held(id)));
        let station = reached.filter(|(id, _)| !held(id) || still_there(id)).find_map(|(id, _)| {
            let stations = &reading_of(facts, id)?.stations;
            let station = stations.iter().find(|s| s.hardware_address == address)?;
            Some((id, station.signal_dbm))
        });
        if let Some((id, signal)) = station.filter(|_| listed) {
            return Placed::Station(id, signal);
        }
        let point = match (live, holed) {
            (Some(_), Some(holed)) if still_there(holed.2) => Some(holed),
            (Some(live), _) => Some(live),
            (None, holed) => holed,
        };
        match point {
            Some((_, order, id, on)) => Placed::At(order, id, on),
            None => Placed::Nowhere,
        }
    }

    /// Adds to `wiring` the tree's links, its items' ports, the inferred switches on their ports, and
    /// where each of `everyone` (heard where the tree is: on the box's port, or on its own Wi-Fi) is
    /// behind it: a device by its addresses that place it there (`counted`). Gives back the devices no
    /// reading places, each with those addresses, for the caller to put where the tree hangs.
    fn wire(
        &self,
        facts: &Facts,
        everyone: &BTreeSet<Someone>,
        counted: &dyn Fn(&DeviceId) -> Vec<String>,
        wiring: &mut Wiring,
    ) -> Vec<(DeviceId, Vec<String>)> {
        let speed = |id: &InfrastructureId, port: Option<u32>| {
            let reading = reading_of(facts, id)?;
            reading.ports.iter().find(|p| Some(p.port) == port)?.speed_mbps
        };
        let both_can = |id: &InfrastructureId, port: Option<u32>| {
            let reading = reading_of(facts, id)?;
            reading.ports.iter().find(|p| Some(p.port) == port)?.both_can_mbps
        };
        for link in &self.links {
            let [(near, near_port), (far, far_port)] = &link.ends;
            wiring.links.push(Link {
                ends: [
                    ItemPort { item: near.clone(), port: *near_port },
                    ItemPort { item: far.clone(), port: *far_port },
                ],
                source: link.source,
                speed_mbps: speed(near, *near_port).or_else(|| speed(far, *far_port)),
                both_can_mbps: both_can(near, *near_port).or_else(|| both_can(far, *far_port)),
                signal_dbm: link.signal_dbm,
            });
        }

        // Where each one heard here is: the port nearest them, but an uplink, that learned them. A
        // device is placed by each of its addresses that counts here, and is in each place they put
        // it once (#256); one of them that nothing places counts only where none of the others is
        // placed.
        let mut at: BTreeMap<(usize, InfrastructureId, u32), Vec<Here>> = BTreeMap::new();
        let mut nowhere = Vec::new();
        for someone in everyone {
            let wanted = match someone {
                Someone::Device(id) => counted(id),
                Someone::Address(address) => vec![address.clone()],
                Someone::Known(_) => continue,
            };
            let mut placed = false;
            let mut stations: Vec<(&InfrastructureId, i32, Vec<String>)> = Vec::new();
            for address in &wanted {
                match self.place(facts, address, matches!(someone, Someone::Device(_))) {
                    Placed::Station(id, signal) => match stations.iter_mut().find(|(s, ..)| *s == id) {
                        Some((.., addresses)) => addresses.push(address.clone()),
                        None => stations.push((id, signal, vec![address.clone()])),
                    },
                    Placed::At(order, id, on) => {
                        let here = at.entry((order, id.clone(), on)).or_default();
                        match here.iter_mut().find(|(s, _)| *s == someone) {
                            Some((_, addresses)) => addresses.push(address.clone()),
                            None => here.push((someone, vec![address.clone()])),
                        }
                    }
                    Placed::Nowhere => continue,
                }
                placed = true;
            }
            if let Someone::Device(device) = someone {
                for (id, signal, addresses) in stations {
                    let attachment = Attachment {
                        signal_dbm: Some(signal),
                        // A VLAN per Wi-Fi client, from RADIUS, once the access point asks for them.
                        separation: wifi_separation(facts, id),
                        ..weakly(ItemPort { item: id.clone(), port: None }, None, addresses)
                    };
                    wiring.attach(device.clone(), attachment);
                }
            }
            if !placed {
                nowhere.push((someone, wanted));
            }
        }

        // Each item's ports, and what is on each.
        let mut items: BTreeMap<InfrastructureId, Vec<WiredPort>> = BTreeMap::new();
        for (id, _) in &self.reached {
            let Some(reading) = reading_of(facts, id) else { continue };
            let parent =
                self.links.iter().find(|l| l.ends[1].0 == *id).map(|l| l.ends[0].0.clone()).unwrap_or_else(appliance);
            let ports = reading.ports.iter().map(|p| WiredPort {
                poe: reading.poe.get(&p.port).copied(),
                traffic: facts.readings.rate(id, p.port),
                port: p.port,
                wan: false,
                wifi: p.wifi,
                connected: p.speed_mbps.map(|_| true),
                speed_mbps: p.speed_mbps,
                both_can_mbps: p.both_can_mbps,
                link: match Some(p.port) == self.up_port(id) {
                    true => Some(parent.clone()),
                    false => self.child_at(id, p.port).cloned(),
                },
                device: None,
            });
            items.insert(id.clone(), ports.collect());
        }
        for ((_, id, on), here) in at {
            let on_wifi = reading_of(facts, &id).is_some_and(|r| r.ports.iter().any(|p| p.port == on && p.wifi));
            let devices = here.iter().filter_map(|(s, addresses)| match s {
                Someone::Device(d) => Some((d.clone(), addresses.clone())),
                _ => None,
            });
            if let Some(child) = self.child_at(&id, on) {
                for (device, addresses) in devices {
                    wiring.attach(device, weakly(ItemPort { item: child.clone(), port: None }, None, addresses));
                }
            } else if on_wifi {
                // A VLAN per Wi-Fi client, from RADIUS, once the access point asks for them.
                let separation = wifi_separation(facts, &id);
                for (device, hardware_addresses) in devices {
                    let attachment = Attachment {
                        point: ItemPort { item: id.clone(), port: None },
                        separation,
                        link_speed_mbps: None,
                        signal_dbm: None,
                        hardware_addresses,
                        unknown: false,
                    };
                    wiring.attach(device, attachment);
                }
            } else if here.len() > 1 {
                let inferred = inferred_id(&id, on);
                let heard = reading_of(facts, &id)
                    .map(|r| r.learned.iter().filter(|l| l.port == on).map(|l| l.hardware_address.clone()).collect())
                    .unwrap_or_default();
                let near = ItemPort { item: id.clone(), port: Some(on) };
                wiring.inferred.push(InferredSwitch { id: inferred.clone(), on: near.clone(), heard });
                wiring.links.push(Link {
                    ends: [near, ItemPort { item: inferred.clone(), port: None }],
                    source: LinkSource::SeveralAddresses,
                    speed_mbps: speed(&id, Some(on)),
                    both_can_mbps: both_can(&id, Some(on)),
                    signal_dbm: None,
                });
                for (device, addresses) in devices {
                    wiring.attach(device, weakly(ItemPort { item: inferred.clone(), port: None }, None, addresses));
                }
                if let Some(port) = items.get_mut(&id).and_then(|ports| ports.iter_mut().find(|p| p.port == on)) {
                    port.link = Some(inferred);
                }
            } else {
                // A router without wired MAB can still have asked RADIUS for a Wi-Fi client.
                let separation = match facts.asked_radius.get(&id) {
                    None | Some(MacAuthentication::Unsupported) => Separation::Weak,
                    Some(_) => Separation::Strong,
                };
                for (device, hardware_addresses) in devices {
                    let point = ItemPort { item: id.clone(), port: Some(on) };
                    let link_speed_mbps = speed(&id, Some(on));
                    let attachment = Attachment {
                        point,
                        separation,
                        link_speed_mbps,
                        signal_dbm: None,
                        hardware_addresses,
                        unknown: false,
                    };
                    wiring.attach(device.clone(), attachment);
                    if let Some(port) = items.get_mut(&id).and_then(|ports| ports.iter_mut().find(|p| p.port == on)) {
                        port.device = Some(device);
                    }
                }
            }
        }
        wiring.items.extend(items);
        let devices = nowhere.into_iter().filter_map(|(someone, addresses)| match someone {
            Someone::Device(device) => Some((device.clone(), addresses)),
            _ => None,
        });
        devices.collect()
    }
}

/// What the switches and access points in the Black hole that `wiring` places cut off ([`CutOff`]).
fn cut_off(facts: &Facts, wiring: &Wiring) -> CutOff {
    let mut cut = CutOff::default();
    let up = |id: &InfrastructureId| wiring.links.iter().find(|l| l.ends[1].item == *id);
    let holed: Vec<&(InfrastructureId, String)> = facts.black_holed.iter().filter(|(id, _)| up(id).is_some()).collect();
    // Each one, and everything behind it, outwards from it.
    let mut behind: Vec<InfrastructureId> = holed.iter().map(|(id, _)| id.clone()).collect();
    let mut next = 0;
    while let Some(id) = behind.get(next).cloned() {
        next += 1;
        for link in wiring.links.iter().filter(|l| l.ends[0].item == id) {
            if !behind.contains(&link.ends[1].item) {
                behind.push(link.ends[1].item.clone());
            }
        }
    }
    cut.items = behind.into_iter().collect();
    // A device behind one is cut off there: by every address it has where that is its only place, and
    // by the addresses that put it there where it is elsewhere too (#256).
    let lower = |a: &String| a.to_ascii_lowercase();
    for device in facts.devices {
        let (cut_here, rest): (Vec<&Attachment>, Vec<&Attachment>) =
            wiring.attachment_points(&device.id).partition(|a| cut.items.contains(&a.point.item));
        if cut_here.is_empty() {
            continue;
        }
        cut.devices.insert(device.id.clone());
        match rest.is_empty() {
            true => cut.addresses.extend(device.hardware_addresses.iter().map(lower)),
            false => cut.addresses.extend(cut_here.iter().flat_map(|a| a.hardware_addresses.iter().cloned())),
        }
    }
    for (id, address) in facts.known.iter().chain(facts.untrusted).chain(facts.black_holed) {
        if cut.items.contains(id) {
            cut.addresses.insert(lower(address));
        }
    }
    for inferred in wiring.inferred.iter().filter(|i| cut.items.contains(&i.id)) {
        cut.addresses.extend(inferred.heard.iter().map(lower));
    }
    // Where each that isn't behind another is reached from.
    for (id, address) in holed {
        let Some(link) = up(id) else { continue };
        let near = &link.ends[0];
        if cut.items.contains(&near.item) {
            continue;
        }
        if near.item == appliance() {
            cut.ports.extend(near.port);
            continue;
        }
        let Some(reading) = facts.known.iter().any(|(k, _)| *k == near.item).then(|| reading_of(facts, &near.item))
        else {
            continue;
        };
        let open = match near.port {
            Some(port) => {
                // Everything the switch learned on that port.
                let learned = reading.iter().flat_map(|r| r.learned.iter().filter(|l| l.port == port));
                cut.addresses.extend(learned.map(|l| lower(&l.hardware_address)));
                reading.is_some_and(|r| r.ports.iter().any(|p| p.port == port && p.speed_mbps.is_some()))
            }
            None => {
                reading.is_some_and(|r| r.stations.iter().any(|s| s.hardware_address.eq_ignore_ascii_case(address)))
            }
        };
        cut.through.push(Through { on: near.clone(), to: id.clone(), open });
    }
    // The freshest observation wins (#181): an address the box last heard on a port none of them
    // hangs off (or on its own Wi-Fi, when none is there) is somewhere else now, whatever a switch
    // read before says it learned.
    // Where on the box each hangs: a port, or none, its own Wi-Fi.
    let place = |id: &InfrastructureId| {
        let mut at = id;
        for _ in 0..=wiring.links.len() {
            let near = &up(at)?.ends[0];
            if near.item == appliance() {
                return Some(near.port);
            }
            at = &near.item;
        }
        None
    };
    let theirs: BTreeSet<Option<u32>> = facts.black_holed.iter().filter_map(|(id, _)| place(id)).collect();
    let elsewhere: BTreeSet<String> =
        facts.heard.iter().filter(|h| !theirs.contains(&h.port)).map(|h| lower(&h.hardware_address)).collect();
    cut.addresses.retain(|a| !elsewhere.contains(a));
    cut.ports.sort_unstable();
    cut.ports.dedup();
    cut
}

/// A Wi-Fi client is on its group's VLAN once its access point has asked RADIUS, or tells that its Wi-Fi
/// is set so (#434).
fn wifi_separation(facts: &Facts, id: &InfrastructureId) -> Separation {
    let by_group = facts.asked_radius.contains_key(id) || reading_of(facts, id).is_some_and(|r| r.wifi_by_group);
    if by_group { Separation::Strong } else { Separation::Weak }
}

fn reading_of<'a>(facts: &Facts<'a>, id: &InfrastructureId) -> Option<&'a ItemReading> {
    facts.readings.get(id)
}

/// Whether a port has a link: it has while it runs at a speed, and a NIC that tells what it advertises but
/// no speed has none. `None` where the NIC tells neither, as a virtual one.
fn connected(speed: &PortSpeed) -> Option<bool> {
    match speed.speed_mbps {
        Some(_) => Some(true),
        None => (!speed.advertised_mbps.is_empty()).then_some(false),
    }
}

/// The fastest speed a port and the far end both advertise; `None` when either doesn't tell.
fn both_can(speed: &PortSpeed) -> Option<u32> {
    speed.advertised_mbps.iter().filter(|s| speed.partner_mbps.contains(s)).max().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLET: &str = "02:00:00:00:00:01";
    const LAPTOP: &str = "02:00:00:00:00:02";
    const HALL_SWITCH: &str = "02:00:00:00:00:21";

    fn device(id: &str, addresses: &[&str]) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    fn heard(on: &[(&str, u32)]) -> Vec<HeardAddress> {
        on.iter().map(|(a, port)| HeardAddress::on_port(*a, *port)).collect()
    }

    /// As [`heard`], with `wifi` heard on the box's own Wi-Fi.
    fn heard_with_wifi(on: &[(&str, u32)], wifi: &[&str]) -> Vec<HeardAddress> {
        heard(on).into_iter().chain(wifi.iter().map(|a| HeardAddress::on_wifi(*a))).collect()
    }

    fn speeds(on: &[(u32, PortSpeed)]) -> BTreeMap<u32, PortSpeed> {
        on.iter().cloned().collect()
    }

    fn running(port: u32, speed: u32, advertised: &[u32], partner: &[u32]) -> (u32, PortSpeed) {
        (
            port,
            PortSpeed {
                port,
                speed_mbps: Some(speed),
                advertised_mbps: advertised.into(),
                partner_mbps: partner.into(),
            },
        )
    }

    /// The household: a box with four ports, the WAN on port 1.
    fn wired(heard: &[HeardAddress], devices: &[SeenDevice], known: &[(InfrastructureId, String)]) -> Wiring {
        wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard,
            online: &BTreeSet::new(),
            speeds: &BTreeMap::new(),
            devices,
            known,
            untrusted: &[],
            black_holed: &[],
            readings: &Readings::new(),
            asked_radius: &BTreeMap::new(),
        })
    }

    fn on_the_box(port: u32) -> ItemPort {
        ItemPort { item: appliance(), port: Some(port) }
    }

    fn port(wiring: &Wiring, number: u32) -> &WiredPort {
        wiring.ports.iter().find(|p| p.port == number).unwrap()
    }

    #[test]
    fn a_device_alone_on_a_port_is_attached_to_it_with_strong_separation_and_the_ports_speed() {
        let wiring = wire(Facts {
            box_address: None,
            ports: &[1, 2],
            wan: Some(1),
            heard: &heard(&[(TABLET, 2)]),
            online: &BTreeSet::new(),
            speeds: &speeds(&[running(2, 1000, &[1000, 100], &[1000, 100])]),
            devices: &[device("1", &[TABLET])],
            known: &[],
            untrusted: &[],
            black_holed: &[],
            readings: &Readings::new(),
            asked_radius: &BTreeMap::new(),
        });

        assert_eq!(
            wiring.attachments[&DeviceId("1".into())],
            Attachment {
                point: on_the_box(2),
                separation: Separation::Strong,
                link_speed_mbps: Some(1000),
                signal_dbm: None,
                hardware_addresses: vec![TABLET.into()],
                unknown: false,
            }
        );
        assert_eq!(
            port(&wiring, 2),
            &WiredPort {
                port: 2,
                wan: false,
                wifi: false,
                connected: Some(true),
                speed_mbps: Some(1000),
                both_can_mbps: Some(1000),
                link: None,
                device: Some(DeviceId("1".into())),
                poe: None,
                traffic: None,
            }
        );
        assert!(wiring.links.is_empty(), "a device is no item of infrastructure: it has an attachment point, no link");
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn only_a_port_whose_link_is_to_a_reported_switch_carries_the_group_vlans() {
        let hall = InfrastructureId("1".into());
        const PRINTER: &str = "02:00:00:00:00:03";
        let wiring = wired(
            &heard(&[(HALL_SWITCH, 2), (TABLET, 2), (LAPTOP, 3), (PRINTER, 3)]),
            &[device("1", &[TABLET]), device("2", &[LAPTOP]), device("3", &[PRINTER])],
            &[(hall, HALL_SWITCH.into())],
        );
        let alone = wired(&heard(&[(TABLET, 4)]), &[device("1", &[TABLET])], &[]);

        assert_eq!(wiring.trunks, [2], "port 3 has an inferred switch on it");
        assert_eq!(alone.trunks, Vec::<u32>::new(), "a device alone on a port tags nothing");
    }

    #[test]
    fn a_reported_switch_on_a_port_is_its_link_and_the_devices_behind_it_have_weak_separation() {
        let hall = InfrastructureId("1".into());
        let wiring = wired(
            &heard(&[(HALL_SWITCH, 3), (TABLET, 3), (LAPTOP, 3)]),
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[(hall.clone(), HALL_SWITCH.into())],
        );

        assert_eq!(port(&wiring, 3).link, Some(hall.clone()));
        assert_eq!(port(&wiring, 3).device, None);
        assert_eq!(wiring.links.len(), 1);
        assert_eq!(wiring.links[0].ends, [on_the_box(3), ItemPort { item: hall.clone(), port: None }]);
        assert_eq!(wiring.links[0].source, LinkSource::BoxPort);
        assert_eq!(wiring.links[0].id(), "appliance:3");
        assert!(wiring.inferred.is_empty(), "a switch the appliance knows is no inferred switch");
        for id in ["1", "2"] {
            let attachment = &wiring.attachments[&DeviceId(id.into())];
            assert_eq!(
                attachment.point,
                ItemPort { item: hall.clone(), port: None },
                "which port of it, SNMP tells later"
            );
            assert_eq!(attachment.separation, Separation::Weak, "on the LAN untagged behind a switch");
        }
    }

    #[test]
    fn a_reported_switch_alone_on_a_port_is_its_link_still() {
        let hall = InfrastructureId("1".into());
        let wiring = wired(&heard(&[(HALL_SWITCH, 2)]), &[], &[(hall.clone(), HALL_SWITCH.into())]);

        assert_eq!(port(&wiring, 2).link, Some(hall));
    }

    #[test]
    fn several_addresses_on_a_port_and_no_switch_known_there_are_an_inferred_switch() {
        // A desktop running a virtual machine (an address no device has yet), and the tablet, behind
        // an unmanaged switch on port 4.
        let wiring = wired(&heard(&[(TABLET, 4), ("02:00:00:00:00:99", 4)]), &[device("1", &[TABLET])], &[]);

        let inferred = inferred_id(&appliance(), 4);
        assert_eq!(inferred, InfrastructureId("inferred-appliance-4".into()));
        assert_eq!(
            wiring.inferred,
            vec![InferredSwitch {
                id: inferred.clone(),
                on: on_the_box(4),
                heard: vec![TABLET.into(), "02:00:00:00:00:99".into()],
            }]
        );
        assert_eq!(port(&wiring, 4).link, Some(inferred.clone()));
        assert_eq!(wiring.links[0].source, LinkSource::SeveralAddresses);
        assert_eq!(
            wiring.attachments[&DeviceId("1".into())],
            Attachment {
                point: ItemPort { item: inferred, port: None },
                separation: Separation::Weak,
                link_speed_mbps: None,
                signal_dbm: None,
                hardware_addresses: vec![TABLET.into()],
                unknown: false,
            }
        );
    }

    #[test]
    fn a_switch_the_appliance_never_found_counts_as_one_more_address_behind_its_port() {
        // Neither reported, nor nobody's-trusted-yet, nor in the Black hole: one more address.
        let wiring = wired(&heard(&[(HALL_SWITCH, 2), (TABLET, 2)]), &[device("1", &[TABLET])], &[]);

        assert_eq!(port(&wiring, 2).link, Some(inferred_id(&appliance(), 2)));
        assert_eq!(wiring.attachments[&DeviceId("1".into())].separation, Separation::Weak);
    }

    #[test]
    fn a_device_counts_once_whichever_of_its_addresses_was_heard() {
        // A phone that changed its private address, both heard on port 2.
        let wiring = wired(&heard(&[(TABLET, 2), (LAPTOP, 2)]), &[device("1", &[TABLET, LAPTOP])], &[]);

        assert!(wiring.inferred.is_empty());
        assert_eq!(port(&wiring, 2).device, Some(DeviceId("1".into())));
    }

    #[test]
    fn a_device_that_moves_port_is_attached_where_it_was_last_heard() {
        let devices = [device("1", &[TABLET])];
        let before = wired(&heard(&[(TABLET, 2)]), &devices, &[]);
        let after = wired(&heard(&[(TABLET, 3)]), &devices, &[]);

        assert_eq!(before.attachments[&DeviceId("1".into())].point, on_the_box(2));
        assert_eq!(after.attachments[&DeviceId("1".into())].point, on_the_box(3));
        assert_eq!(port(&after, 2).device, None, "it left port 2");
        assert_eq!(port(&after, 3).device, Some(DeviceId("1".into())));
    }

    #[test]
    fn a_device_back_with_a_new_address_on_another_port_is_where_its_newest_was_heard() {
        let wiring = wired(&heard(&[(TABLET, 2), (LAPTOP, 3)]), &[device("1", &[TABLET, LAPTOP])], &[]);

        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, on_the_box(3));
        assert_eq!(port(&wiring, 2).device, None, "its old address counts no more");
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn nothing_heard_on_the_wans_port_is_wired() {
        let wiring = wired(&heard(&[(TABLET, 1), ("02:00:00:00:00:77", 1)]), &[device("1", &[TABLET])], &[]);

        assert!(port(&wiring, 1).wan);
        assert_eq!((port(&wiring, 1).link.clone(), port(&wiring, 1).device.clone()), (None, None));
        assert!(wiring.attachments.is_empty());
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn one_address_that_is_no_device_leaves_its_port_without_a_link() {
        let wiring = wired(&heard(&[("02:00:00:00:00:77", 2)]), &[], &[]);

        assert_eq!((port(&wiring, 2).link.clone(), port(&wiring, 2).device.clone()), (None, None));
    }

    #[test]
    fn a_device_never_heard_has_no_attachment_point() {
        let wiring = wired(&[], &[device("1", &[TABLET])], &[]);

        assert!(wiring.attachments.is_empty());
        assert_eq!(wiring.ports.len(), 4, "every port is there, with nothing on it");
    }

    #[test]
    fn a_link_runs_at_its_box_ports_speed_and_could_run_at_the_fastest_both_ends_advertise() {
        let wiring = wire(Facts {
            box_address: None,
            ports: &[2],
            wan: None,
            heard: &heard(&[(TABLET, 2), (LAPTOP, 2)]),
            online: &BTreeSet::new(),
            speeds: &speeds(&[running(2, 100, &[2500, 1000, 100, 10], &[1000, 100, 10])]),
            devices: &[],
            known: &[],
            untrusted: &[],
            black_holed: &[],
            readings: &Readings::new(),
            asked_radius: &BTreeMap::new(),
        });

        assert_eq!((wiring.links[0].speed_mbps, wiring.links[0].both_can_mbps), (Some(100), Some(1000)));
    }

    #[test]
    fn a_port_has_a_link_or_none_where_its_nic_tells() {
        let told = |speed_mbps, advertised_mbps: &[u32]| {
            connected(&PortSpeed { port: 2, speed_mbps, advertised_mbps: advertised_mbps.into(), partner_mbps: vec![] })
        };

        assert_eq!(told(Some(1000), &[1000, 100]), Some(true));
        assert_eq!(told(None, &[1000, 100]), Some(false), "its cable was pulled");
        assert_eq!(told(None, &[]), None, "a virtual NIC tells nothing");
    }

    #[test]
    fn what_both_ends_can_do_is_unknown_where_a_nic_doesnt_tell() {
        let none =
            both_can(&PortSpeed { port: 2, speed_mbps: Some(10000), advertised_mbps: vec![], partner_mbps: vec![] });
        let one =
            both_can(&PortSpeed { port: 2, speed_mbps: Some(1000), advertised_mbps: vec![1000], partner_mbps: vec![] });

        assert_eq!((none, one), (None, None));
    }

    // ---- behind a reported switch, from its readings over SNMP ----

    const DESK_SWITCH: &str = "02:00:00:00:00:22";
    const ATTIC_AP: &str = "02:00:00:00:00:23";
    const PHONE: &str = "02:00:00:00:00:05";
    /// The appliance's own address on the LAN, which its switches learn on their uplinks and its HAL
    /// never hears.
    const THE_APPLIANCE: &str = "02:00:00:00:00:fe";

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

    /// A switch with `ports` ports, every one up at 1 Gbit/s, which learned `learned` and hears an
    /// LLDP neighbour (its hardware address, and its own port) on each of `neighbours`' ports.
    fn reading(ports: u32, learned: &[(&str, u32)], neighbours: &[(u32, &str, u32)]) -> ItemReading {
        use crate::readings::{Learned, Neighbour, ReadPort};
        ItemReading {
            firmware: None,
            ports: (1..=ports)
                .map(|port| ReadPort { port, speed_mbps: Some(1000), both_can_mbps: None, wifi: false })
                .collect(),
            neighbours: neighbours
                .iter()
                .map(|(port, chassis, far)| Neighbour {
                    port: *port,
                    chassis: Some(chassis.to_string()),
                    far_port: Some(*far),
                    name: None,
                })
                .collect(),
            learned: learned
                .iter()
                .map(|(address, port)| Learned { hardware_address: address.to_string(), port: *port })
                .collect(),
            forwarding_table: true,
            stations: vec![],
            wifi_by_group: false,
            vlans: None,
            uplink: None,
            guard: Default::default(),
            poe: Default::default(),
            octets: Default::default(),
            octets_at: None,
        }
    }

    /// The household: a box with four ports, the WAN on port 1, and everything in `heard` heard on
    /// port 3, behind the reported `known`, as they read.
    fn behind_port_3(
        heard: &[&str],
        devices: &[SeenDevice],
        known: &[(InfrastructureId, &str)],
        readings: &[(InfrastructureId, ItemReading)],
    ) -> Wiring {
        with_untrusted_behind_port_3(heard, devices, known, &[], readings)
    }

    /// The same, with `untrusted` there too: switches and access points nobody trusted yet.
    fn with_untrusted_behind_port_3(
        heard: &[&str],
        devices: &[SeenDevice],
        known: &[(InfrastructureId, &str)],
        untrusted: &[(InfrastructureId, &str)],
        readings: &[(InfrastructureId, ItemReading)],
    ) -> Wiring {
        let heard: Vec<HeardAddress> = heard.iter().map(|a| HeardAddress::on_port(a.to_string(), 3)).collect();
        let owned = |items: &[(InfrastructureId, &str)]| -> Vec<(InfrastructureId, String)> {
            items.iter().map(|(id, a)| (id.clone(), a.to_string())).collect()
        };
        let readings: Readings = readings.iter().cloned().collect();
        wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard,
            online: &BTreeSet::new(),
            speeds: &BTreeMap::new(),
            devices,
            known: &owned(known),
            untrusted: &owned(untrusted),
            black_holed: &[],
            readings: &readings,
            asked_radius: &BTreeMap::new(),
        })
    }

    fn link<'a>(wiring: &'a Wiring, id: &str) -> &'a Link {
        wiring.links.iter().find(|l| l.id() == id).unwrap_or_else(|| panic!("no link {id}: {:?}", wiring.links))
    }

    fn item_port<'a>(wiring: &'a Wiring, item: &InfrastructureId, number: u32) -> &'a WiredPort {
        wiring.items[item].iter().find(|p| p.port == number).unwrap()
    }

    // ---- a switch gone silent: drawn where it was, and nothing set by it ----

    /// The home with the hall switch on the box's port 3, and behind it the desk switch (port 6, its own
    /// port 2), the attic access point (port 2) and the landing's (port 1), each with its link held. Only
    /// `heard` are heard on port 3; the access points answer and tell who they learned.
    fn behind_a_silent_hall(heard: &[(&str, u32)], wire: fn(Facts) -> Wiring) -> Wiring {
        let held = |near: u32, far: InfrastructureId, far_port: u32| {
            let link = Link {
                ends: [at(&hall(), Some(near)), at(&far, Some(far_port))],
                source: LinkSource::ForwardingTable,
                speed_mbps: Some(1000),
                both_can_mbps: None,
                signal_dbm: None,
            };
            (far, link)
        };
        let mut readings: Readings = [
            (attic(), reading(1, &[(THE_APPLIANCE, 1), (TABLET, 1)], &[])),
            (silent_landing(), reading(1, &[(THE_APPLIANCE, 1), (TABLET, 1)], &[])),
        ]
        .into_iter()
        .collect();
        readings.held.extend([held(6, desk(), 2), held(2, attic(), 1), held(1, silent_landing(), 1)]);
        readings.held.insert(
            hall(),
            Link {
                ends: [on_the_box(1), at(&hall(), Some(10))],
                source: LinkSource::BoxPort,
                speed_mbps: Some(1000),
                both_can_mbps: None,
                signal_dbm: None,
            },
        );
        let heard: Vec<HeardAddress> = heard.iter().map(|(a, p)| HeardAddress::on_port(a.to_string(), *p)).collect();
        let known = [
            (attic(), ATTIC_AP.to_string()),
            (hall(), HALL_SWITCH.to_string()),
            (desk(), DESK_SWITCH.to_string()),
            (silent_landing(), SILENT_LANDING.to_string()),
        ];
        wire(Facts {
            box_address: Some(THE_APPLIANCE),
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard,
            online: &[TABLET.to_string()].into(),
            speeds: &BTreeMap::new(),
            devices: &[device("1", &[TABLET])],
            known: &known,
            untrusted: &[],
            black_holed: &[],
            readings: &readings,
            asked_radius: &BTreeMap::new(),
        })
    }

    const SILENT_LANDING: &str = "02:00:00:00:00:25";

    fn silent_landing() -> InfrastructureId {
        InfrastructureId("7".into())
    }

    fn up_of(wiring: &Wiring, id: &InfrastructureId) -> Option<[ItemPort; 2]> {
        wiring.links.iter().find(|l| l.ends[1].item == *id).map(|l| l.ends.clone())
    }

    #[test]
    fn a_switch_gone_silent_is_drawn_where_it_joined_what_is_still_heard_on_the_port_it_is_heard_on_now() {
        // Restored onto a box whose port 3 the switch is on now, not port 1.
        let all = [(DESK_SWITCH, 3), (ATTIC_AP, 3), (SILENT_LANDING, 3), (TABLET, 3)];
        let wiring = behind_a_silent_hall(&all, drawn);

        assert_eq!(up_of(&wiring, &hall()), Some([on_the_box(3), at(&hall(), Some(10))]));
        assert_eq!(up_of(&wiring, &desk()), Some([at(&hall(), Some(6)), at(&desk(), Some(2))]));
        assert_eq!(up_of(&wiring, &attic()), Some([at(&hall(), Some(2)), at(&attic(), Some(1))]));
        assert_eq!(up_of(&wiring, &silent_landing()), Some([at(&hall(), Some(1)), at(&silent_landing(), Some(1))]));
        assert!(wiring.unplaced.is_empty(), "{:?}", wiring.unplaced);
        let tablet = &wiring.attachments[&DeviceId("1".into())];
        assert_eq!((&tablet.point, tablet.unknown), (&at(&hall(), None), true), "behind it, nobody tells where");
    }

    #[test]
    fn what_the_appliance_sets_never_goes_by_a_switch_gone_silent() {
        let all = [(DESK_SWITCH, 3), (ATTIC_AP, 3), (SILENT_LANDING, 3), (TABLET, 3)];
        let wiring = behind_a_silent_hall(&all, wire);

        assert_eq!(up_of(&wiring, &hall()), None);
        assert_eq!(up_of(&wiring, &desk()), None, "its uplink may be another port by now");
        assert_eq!(wiring.trunks, [3], "as it is without it");
        let tablet = &wiring.attachments[&DeviceId("1".into())];
        assert_eq!((&tablet.point, tablet.unknown), (&at(&attic(), None), true), "not on the attic's Wi-Fi");
    }

    #[test]
    fn a_silent_switch_with_one_left_of_those_behind_it_or_heard_itself_is_not_recalled() {
        // The attic's alone: it may have been plugged in where the switch was.
        let one = behind_a_silent_hall(&[(ATTIC_AP, 3)], drawn);
        assert_eq!(up_of(&one, &hall()), None);
        assert_eq!(up_of(&one, &attic()), Some([on_the_box(3), at(&attic(), Some(1))]));
        // The switch itself is on port 4 now, and two of those it joined still on port 3.
        let moved = behind_a_silent_hall(&[(HALL_SWITCH, 4), (DESK_SWITCH, 3), (ATTIC_AP, 3)], drawn);
        assert_eq!(up_of(&moved, &hall()).map(|ends| ends[0].clone()), Some(on_the_box(4)));
    }

    #[test]
    fn a_device_is_drawn_on_the_port_of_the_switch_that_knows_it_though_nothing_tells_where_that_switch_is() {
        // The attic's access point, found first, and the desk switch behind a switch that is silent and
        // that nobody remembers: the tablet on the desk switch's port 8, its uplink its port 2.
        let place = |wire: fn(Facts) -> Wiring, learned: &[(&str, u32)]| {
            let readings: Readings =
                [(attic(), reading(1, &[(THE_APPLIANCE, 1), (TABLET, 1)], &[])), (desk(), reading(8, learned, &[]))]
                    .into_iter()
                    .collect();
            wire(Facts {
                box_address: Some(THE_APPLIANCE),
                ports: &[1, 2, 3, 4],
                wan: Some(1),
                heard: &[ATTIC_AP, DESK_SWITCH, TABLET].map(|a| HeardAddress::on_port(a.to_string(), 3)),
                online: &[TABLET.to_string()].into(),
                speeds: &BTreeMap::new(),
                devices: &[device("1", &[TABLET])],
                known: &[(attic(), ATTIC_AP.to_string()), (desk(), DESK_SWITCH.to_string())],
                untrusted: &[],
                black_holed: &[],
                readings: &readings,
                asked_radius: &BTreeMap::new(),
            })
        };
        let tells = [(THE_APPLIANCE, 2), (ATTIC_AP, 2), (TABLET, 8)];
        let wiring = place(drawn, &tells);

        let tablet = &wiring.attachments[&DeviceId("1".into())];
        assert_eq!((&tablet.point, tablet.unknown), (&at(&desk(), Some(8)), false));
        assert_eq!(wiring.unplaced, [(desk(), 3)], "its own cable leads nobody knows where");
        assert_eq!(up_of(&wiring, &desk()), None);
        assert_eq!(item_port(&wiring, &desk(), 2).link, None);
        assert_eq!(item_port(&wiring, &desk(), 8).device, Some(DeviceId("1".into())));

        let set = &place(wire, &tells).attachments[&DeviceId("1".into())];
        assert_eq!((&set.point, set.unknown), (&at(&attic(), None), true), "what the appliance sets is as it was");
        let no_uplink = &place(drawn, &[(TABLET, 8)]).attachments[&DeviceId("1".into())];
        assert!(no_uplink.unknown, "the tablet may be up that way");
    }

    #[test]
    fn a_device_the_only_access_point_there_says_it_hasnt_is_nowhere_known_and_one_it_cant_tell_of_is_on_its_wifi() {
        let place = |tells: bool, online: bool| {
            let mut told = reading(1, &[(THE_APPLIANCE, 1)], &[]);
            told.forwarding_table = tells;
            let readings: Readings = [(attic(), told)].into_iter().collect();
            let heard = [ATTIC_AP, TABLET].map(|a| HeardAddress::on_port(a.to_string(), 3));
            let facts = Facts {
                box_address: Some(THE_APPLIANCE),
                ports: &[1, 2, 3, 4],
                wan: Some(1),
                heard: &heard,
                online: &if online { [TABLET.to_string()].into() } else { BTreeSet::new() },
                speeds: &BTreeMap::new(),
                devices: &[device("1", &[TABLET])],
                known: &[(attic(), ATTIC_AP.to_string())],
                untrusted: &[],
                black_holed: &[],
                readings: &readings,
                asked_radius: &BTreeMap::new(),
            };
            let mut wiring = wire(facts);
            wiring.on_the_only_access_point(&facts, |id| *id == attic());
            wiring.attachments[&DeviceId("1".into())].unknown
        };

        assert!(place(true, true), "it would have told of it");
        assert!(!place(false, true), "it tells of nobody");
        assert!(!place(true, false), "it left, and was on its Wi-Fi as far as anyone knows");
    }

    // ---- switches and access points nobody trusted yet: placed, relied on for nothing (#175) ----

    #[test]
    fn a_switch_nobody_trusted_yet_is_placed_on_its_port_with_its_devices_behind_it_but_its_port_is_no_trunk() {
        // The hall switch, untrusted, on the box's port 3 by its port 8: the tablet on its port 2, the
        // laptop on its port 5.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (TABLET, 2), (LAPTOP, 5)], &[]);
        let wiring = with_untrusted_behind_port_3(
            &[HALL_SWITCH, TABLET, LAPTOP],
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[],
            &[(hall(), HALL_SWITCH)],
            &[(hall(), hall_reading)],
        );

        assert_eq!(port(&wiring, 3).link, Some(hall()), "no inferred switch: the switch it is");
        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), Some(8))]);
        assert!(wiring.inferred.is_empty());
        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, at(&hall(), Some(2)));
        assert_eq!(wiring.attachments[&DeviceId("1".into())].separation, Separation::Weak);
        assert_eq!(item_port(&wiring, &hall(), 2).device, Some(DeviceId("1".into())));
        assert_eq!(wiring.trunks, Vec::<u32>::new(), "the router relies on no switch nobody trusted");
    }

    #[test]
    fn an_access_point_behind_a_switch_nobody_trusted_yet_hangs_behind_it_not_off_the_box() {
        // The attic access point on the hall switch's port 4, both untrusted; only the switch answers.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (PHONE, 4)], &[]);
        let wiring = with_untrusted_behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[],
            &[(hall(), HALL_SWITCH), (attic(), ATTIC_AP)],
            &[(hall(), hall_reading)],
        );

        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), Some(8))]);
        assert_eq!(link(&wiring, "1:4").ends, [at(&hall(), Some(4)), at(&attic(), None)]);
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&attic(), None), "on its Wi-Fi");
        assert_eq!(wiring.trunks, Vec::<u32>::new());
    }

    #[test]
    fn a_reported_access_point_behind_a_switch_nobody_trusted_has_its_box_port_carry_the_group_vlans() {
        // As a store from before #175 may have it: the access point trusted, the switch in front not.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4)], &[]);
        let wiring = with_untrusted_behind_port_3(
            &[HALL_SWITCH, ATTIC_AP],
            &[],
            &[(attic(), ATTIC_AP)],
            &[(hall(), HALL_SWITCH)],
            &[(hall(), hall_reading)],
        );

        assert_eq!(port(&wiring, 3).link, Some(hall()));
        assert_eq!(link(&wiring, "1:4").ends, [at(&hall(), Some(4)), at(&attic(), None)]);
        assert_eq!(wiring.trunks, [3]);
    }

    #[test]
    fn a_chain_of_two_reported_switches_is_linked_port_to_port_by_lldp() {
        // The hall switch on the box's port 3 by its port 8; the desk switch on the hall switch's
        // port 2 by its port 1, each naming the other over LLDP; the tablet on the desk switch's
        // port 3. The switches have aged each other out of their forwarding tables. The desk switch
        // was found first.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (TABLET, 2), (LAPTOP, 5)], &[(2, DESK_SWITCH, 1)]);
        let desk_reading = reading(4, &[(THE_APPLIANCE, 1), (LAPTOP, 1), (TABLET, 3)], &[(1, HALL_SWITCH, 2)]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH, TABLET, LAPTOP],
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[(desk(), DESK_SWITCH), (hall(), HALL_SWITCH)],
            &[(hall(), hall_reading), (desk(), desk_reading)],
        );

        assert_eq!(port(&wiring, 3).link, Some(hall()), "the box's port is linked to the switch nearest it");
        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), Some(8))]);
        let chain = link(&wiring, "1:2");
        assert_eq!(chain.ends, [at(&hall(), Some(2)), at(&desk(), Some(1))]);
        assert_eq!((chain.source, chain.speed_mbps, chain.both_can_mbps), (LinkSource::Lldp, Some(1000), None));
        assert_eq!(wiring.links.len(), 2);
        assert_eq!(item_port(&wiring, &hall(), 8).link, Some(appliance()), "its uplink");
        assert_eq!(item_port(&wiring, &hall(), 2).link, Some(desk()));
        assert_eq!(item_port(&wiring, &desk(), 1).link, Some(hall()));
        assert_eq!(
            wiring.attachments[&DeviceId("1".into())],
            Attachment {
                point: at(&desk(), Some(3)),
                separation: Separation::Weak,
                link_speed_mbps: Some(1000),
                signal_dbm: None,
                hardware_addresses: vec![TABLET.into()],
                unknown: false,
            },
            "on the port of the switch nearest it, on the LAN untagged"
        );
        assert_eq!(wiring.attachments[&DeviceId("2".into())].point, at(&hall(), Some(5)));
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn what_both_ends_of_a_switchs_cable_can_do_is_what_its_port_tells_over_mau_mib() {
        // The same chain: the desk switch's uplink, its port 1, runs at 100 Mbit/s although it and the
        // hall switch both advertise 1 Gbit/s, which only the desk switch tells; the laptop on the hall
        // switch's port 5 runs at 100 Mbit/s, as far as its NIC can.
        let mut hall_reading = reading(8, &[(THE_APPLIANCE, 8), (TABLET, 2), (LAPTOP, 5)], &[(2, DESK_SWITCH, 1)]);
        hall_reading.ports[1].speed_mbps = None;
        (hall_reading.ports[4].speed_mbps, hall_reading.ports[4].both_can_mbps) = (Some(100), Some(100));
        let mut desk_reading = reading(4, &[(THE_APPLIANCE, 1), (LAPTOP, 1), (TABLET, 3)], &[(1, HALL_SWITCH, 2)]);
        (desk_reading.ports[0].speed_mbps, desk_reading.ports[0].both_can_mbps) = (Some(100), Some(1000));
        let wiring = behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH, TABLET, LAPTOP],
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[(hall(), HALL_SWITCH), (desk(), DESK_SWITCH)],
            &[(hall(), hall_reading), (desk(), desk_reading)],
        );

        let chain = link(&wiring, "1:2");
        assert_eq!((chain.speed_mbps, chain.both_can_mbps), (Some(100), Some(1000)), "as its far end tells");
        assert_eq!(item_port(&wiring, &desk(), 1).both_can_mbps, Some(1000));
        let laptop = item_port(&wiring, &hall(), 5);
        assert_eq!((laptop.speed_mbps, laptop.both_can_mbps), (Some(100), Some(100)));
        assert_eq!(item_port(&wiring, &hall(), 8).both_can_mbps, None, "a port that tells nothing");
    }

    #[test]
    fn the_same_chain_is_linked_by_the_forwarding_tables_alone() {
        // Neither switch speaks LLDP: each learned the other, the hall switch the desk switch on its
        // port 2, the desk switch the hall switch on its uplink.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (DESK_SWITCH, 2), (TABLET, 2), (LAPTOP, 5)], &[]);
        let desk_reading = reading(4, &[(THE_APPLIANCE, 1), (HALL_SWITCH, 1), (LAPTOP, 1), (TABLET, 3)], &[]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH, TABLET, LAPTOP],
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[(desk(), DESK_SWITCH), (hall(), HALL_SWITCH)],
            &[(hall(), hall_reading), (desk(), desk_reading)],
        );

        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), Some(8))]);
        let chain = link(&wiring, "1:2");
        assert_eq!(chain.ends, [at(&hall(), Some(2)), at(&desk(), Some(1))]);
        assert_eq!(chain.source, LinkSource::ForwardingTable);
        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, at(&desk(), Some(3)));
        assert_eq!(wiring.attachments[&DeviceId("2".into())].point, at(&hall(), Some(5)));
    }

    /// Two switches that tell their uplink and nothing they learned of their own, as an OpenWrt read
    /// over ubus does, with what the bursts located in its place (#221): the hall switch has the desk
    /// switch and the tablet behind its port 2 and the laptop behind its port 1, the desk switch the
    /// tablet behind its port 1. Its uplink is port 4.
    fn located_chain(hall_learned: &[(&str, u32)], desk_learned: &[(&str, u32)]) -> Wiring {
        let told = |learned: &[(&str, u32)]| ItemReading { uplink: Some(4), ..reading(4, learned, &[]) };
        behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH, TABLET, LAPTOP],
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[(hall(), HALL_SWITCH), (desk(), DESK_SWITCH)],
            &[(hall(), told(hall_learned)), (desk(), told(desk_learned))],
        )
    }

    #[test]
    fn a_chain_of_switches_with_no_forwarding_table_is_linked_by_what_the_bursts_located() {
        let wiring = located_chain(&[(DESK_SWITCH, 2), (TABLET, 2), (LAPTOP, 1)], &[(TABLET, 1)]);

        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), Some(4))]);
        assert_eq!(link(&wiring, "1:2").ends, [at(&hall(), Some(2)), at(&desk(), Some(4))]);
        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, at(&desk(), Some(1)));
        assert_eq!(wiring.attachments[&DeviceId("2".into())].point, at(&hall(), Some(1)));
        assert_eq!(wiring.unplaced, [], "everything placed");
    }

    #[test]
    fn a_switch_nothing_located_beside_another_on_a_box_port_is_unplaced() {
        let wiring = located_chain(&[], &[]);

        assert_eq!(wiring.unplaced, [(desk(), 3)], "the hall switch, found first, hangs on the box's port");
        assert!(!wiring.links.iter().any(|l| l.ends[1].item == desk()), "no link reaches the desk switch");
    }

    #[test]
    fn one_no_link_reaches_is_learned_at_the_port_furthest_from_the_box_that_learned_it() {
        // The attic access point sends only tagged, so the box never hears it (#260): the hall switch
        // learned it on its port 6, where the desk switch is too.
        let told =
            |learned: &[(&str, u32)], uplink: u32| ItemReading { uplink: Some(uplink), ..reading(8, learned, &[]) };
        let known = [(hall(), HALL_SWITCH), (desk(), DESK_SWITCH), (attic(), ATTIC_AP)];
        let wiring = behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH],
            &[],
            &known,
            &[(hall(), told(&[(THE_APPLIANCE, 8), (DESK_SWITCH, 6), (ATTIC_AP, 6)], 8))],
        );
        assert!(!wiring.links.iter().any(|l| l.ends[1].item == attic()), "no link reaches it");
        assert_eq!(wiring.learned_at, BTreeMap::from([(attic(), at(&hall(), Some(6)))]));

        // The desk switch read too, behind the hall switch's port 6: it learned it on its port 5.
        let wiring = behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH],
            &[],
            &known,
            &[
                (hall(), told(&[(THE_APPLIANCE, 8), (DESK_SWITCH, 6), (ATTIC_AP, 6)], 8)),
                (desk(), told(&[(THE_APPLIANCE, 1), (HALL_SWITCH, 1), (ATTIC_AP, 5)], 1)),
            ],
        );
        assert_eq!(wiring.learned_at, BTreeMap::from([(attic(), at(&desk(), Some(5)))]), "the furthest");

        // Nothing learned it: nowhere.
        let wiring = behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH],
            &[],
            &known,
            &[(hall(), told(&[(THE_APPLIANCE, 8), (DESK_SWITCH, 6)], 8))],
        );
        assert_eq!(wiring.learned_at, BTreeMap::new());
    }

    #[test]
    fn a_switch_further_down_a_chain_is_linked_to_the_nearest_switch_that_learned_it() {
        // The attic access point on the desk switch's port 4: the hall switch learned it too, on its
        // port 2, behind the desk switch, where it learned more addresses.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (DESK_SWITCH, 2), (ATTIC_AP, 2)], &[]);
        let desk_reading = reading(4, &[(THE_APPLIANCE, 1), (HALL_SWITCH, 1), (ATTIC_AP, 4)], &[]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH, ATTIC_AP],
            &[],
            &[(hall(), HALL_SWITCH), (desk(), DESK_SWITCH), (attic(), ATTIC_AP)],
            &[(hall(), hall_reading), (desk(), desk_reading)],
        );

        assert_eq!(link(&wiring, "2:4").ends, [at(&desk(), Some(4)), at(&attic(), None)]);
        assert_eq!(wiring.links.len(), 3, "the box to the hall switch, to the desk switch, to the access point");
    }

    #[test]
    fn a_switch_that_tells_its_uplink_hangs_by_it_though_it_learned_nothing() {
        // An OpenWrt switch on the box's port 3 by its port 4, which it tells by a burst (#214): it
        // tells no forwarding table, so nothing else would say which port its uplink is.
        let mut hall_reading = reading(4, &[], &[]);
        hall_reading.uplink = Some(4);
        let wiring = behind_port_3(
            &[HALL_SWITCH, TABLET],
            &[device("1", &[TABLET])],
            &[(hall(), HALL_SWITCH)],
            &[(hall(), hall_reading.clone())],
        );
        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), Some(4))]);
        assert_eq!(item_port(&wiring, &hall(), 4).link, Some(appliance()), "its uplink");

        hall_reading.uplink = None;
        let wiring = behind_port_3(
            &[HALL_SWITCH, TABLET],
            &[device("1", &[TABLET])],
            &[(hall(), HALL_SWITCH)],
            &[(hall(), hall_reading)],
        );
        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), None)], "a port it can't tell");
    }

    #[test]
    fn a_switchs_uplink_is_where_it_learned_the_box_though_the_box_heard_nobody_behind_its_other_ports_yet() {
        // The box just started, and has heard only the switch: it hasn't heard the three behind the
        // switch's port 4 either, so they look as much away from the switch as the box does (#443).
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (PHONE, 4), (TABLET, 4)], &[]);
        let uplink = |box_address| {
            let wiring = wire(Facts {
                ports: &[1, 2, 3, 4],
                wan: Some(1),
                heard: &heard(&[(HALL_SWITCH, 3)]),
                box_address,
                online: &BTreeSet::new(),
                speeds: &BTreeMap::new(),
                devices: &[],
                known: &[(hall(), HALL_SWITCH.into())],
                untrusted: &[],
                black_holed: &[],
                readings: &[(hall(), hall_reading.clone())].into_iter().collect(),
                asked_radius: &BTreeMap::new(),
            });
            link(&wiring, "appliance:3").ends[1].clone()
        };

        assert_eq!(uplink(Some(THE_APPLIANCE)), at(&hall(), Some(8)));
        assert_eq!(uplink(None), at(&hall(), Some(4)), "the most addresses the box didn't hear, for want of better");
        assert_eq!(uplink(Some(LAPTOP)), at(&hall(), Some(4)), "the same where the switch didn't learn the box");
    }

    #[test]
    fn an_access_point_on_a_switch_port_is_linked_there_and_its_wifi_clients_are_on_it() {
        // The attic access point, which reads nothing over SNMP, on the hall switch's port 4; the
        // phone on its Wi-Fi, which the hall switch learned on port 4 too.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (PHONE, 4)], &[]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[(hall(), HALL_SWITCH), (attic(), ATTIC_AP)],
            &[(hall(), hall_reading)],
        );

        let to_attic = link(&wiring, "1:4");
        assert_eq!(to_attic.ends, [at(&hall(), Some(4)), at(&attic(), None)]);
        assert_eq!(to_attic.source, LinkSource::ForwardingTable);
        assert_eq!(item_port(&wiring, &hall(), 4).link, Some(attic()));
        assert_eq!(
            wiring.attachments[&DeviceId("5".into())],
            Attachment {
                point: at(&attic(), None),
                separation: Separation::Weak,
                link_speed_mbps: None,
                signal_dbm: None,
                hardware_addresses: vec![PHONE.into()],
                unknown: false,
            }
        );
        assert!(wiring.inferred.is_empty(), "a reported access point is no inferred switch");
    }

    #[test]
    fn a_wifi_client_an_access_point_learned_on_its_radio_is_on_its_wifi() {
        use crate::readings::ReadPort;
        let mut attic_reading = reading(1, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[(1, HALL_SWITCH, 4)]);
        attic_reading.ports.push(ReadPort { port: 2, speed_mbps: Some(866), both_can_mbps: None, wifi: true });
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (PHONE, 4)], &[(4, ATTIC_AP, 1)]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[(hall(), HALL_SWITCH), (attic(), ATTIC_AP)],
            &[(hall(), hall_reading), (attic(), attic_reading)],
        );

        assert_eq!(link(&wiring, "1:4").ends, [at(&hall(), Some(4)), at(&attic(), Some(1))]);
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&attic(), None));
        assert_eq!(wiring.attachments[&DeviceId("5".into())].signal_dbm, None, "it lists no Wi-Fi clients");
    }

    /// The attic access point on the hall switch's port 4 (its uplink port 1, its radio port 2), and
    /// the phone and the tablet heard behind them, the hall switch having learned the tablet on its
    /// port `tablet_on`, with the readings the access point gives.
    fn attic_with_wifi(attic_learned: &[(&str, u32)], stations: &[(&str, i32)], tablet_on: u32) -> Wiring {
        use crate::readings::{ReadPort, Station};
        let mut learned = vec![(THE_APPLIANCE, 1)];
        learned.extend_from_slice(attic_learned);
        let mut attic_reading = reading(1, &learned, &[(1, HALL_SWITCH, 4)]);
        attic_reading.ports.push(ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true });
        attic_reading.stations = stations
            .iter()
            .map(|(address, signal)| Station { hardware_address: address.to_string(), signal_dbm: *signal })
            .collect();
        let hall_reading =
            reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (PHONE, 4), (TABLET, tablet_on)], &[(4, ATTIC_AP, 1)]);
        behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE, TABLET],
            &[device("5", &[PHONE]), device("1", &[TABLET])],
            &[(hall(), HALL_SWITCH), (attic(), ATTIC_AP)],
            &[(hall(), hall_reading), (attic(), attic_reading)],
        )
    }

    #[test]
    fn a_wifi_client_an_access_point_lists_is_on_its_wifi_with_its_signal() {
        let wiring = attic_with_wifi(&[(PHONE, 2), (TABLET, 2)], &[(PHONE, -71), (TABLET, -45)], 4);

        assert_eq!(
            wiring.attachments[&DeviceId("5".into())],
            Attachment {
                point: at(&attic(), None),
                separation: Separation::Weak,
                link_speed_mbps: None,
                signal_dbm: Some(-71),
                hardware_addresses: vec![PHONE.into()],
                unknown: false,
            }
        );
        assert_eq!(wiring.attachments[&DeviceId("1".into())].signal_dbm, Some(-45));
    }

    #[test]
    fn a_wifi_client_is_where_its_access_point_lists_it_whatever_the_forwarding_tables_say() {
        // The tablet was unplugged from the hall switch's port 5 and has just joined the attic's
        // Wi-Fi: the access point lists it, but its forwarding table hasn't learned it yet, and the hall
        // switch still has it on port 5.
        let wiring = attic_with_wifi(&[(PHONE, 2)], &[(PHONE, -60), (TABLET, -52)], 5);

        let tablet = &wiring.attachments[&DeviceId("1".into())];
        assert_eq!((&tablet.point, tablet.signal_dbm), (&at(&attic(), None), Some(-52)));
    }

    #[test]
    fn an_access_point_that_lists_no_wifi_clients_has_them_on_its_wifi_by_its_forwarding_table_with_no_signal() {
        let wiring = attic_with_wifi(&[(PHONE, 2), (TABLET, 2)], &[], 4);

        for device in ["5", "1"] {
            let attachment = &wiring.attachments[&DeviceId(device.into())];
            assert_eq!((&attachment.point, attachment.signal_dbm), (&at(&attic(), None), None));
        }
    }

    const EXTENDER: &str = "02:00:00:00:00:24";

    fn landing() -> InfrastructureId {
        InfrastructureId("4".into())
    }

    /// An access point's reading: its Ethernet port 1 (up or not), its radio port 2, what it learned
    /// and its Wi-Fi clients with their signal.
    fn access_point(
        cabled: bool,
        learned: &[(&str, u32)],
        neighbours: &[(u32, &str, u32)],
        stations: &[(&str, i32)],
    ) -> ItemReading {
        use crate::readings::{ReadPort, Station};
        let mut read = reading(1, learned, neighbours);
        read.ports[0].speed_mbps = cabled.then_some(1000);
        read.ports.push(ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true });
        read.stations = stations
            .iter()
            .map(|(address, signal)| Station { hardware_address: address.to_string(), signal_dbm: *signal })
            .collect();
        read
    }

    /// The hall switch on the box's port 3; the attic access point on its port 4, by LLDP, with the
    /// phone on its Wi-Fi; the landing extender on the attic's Wi-Fi, its radio its way up and its
    /// Ethernet port empty, with the tablet on its own Wi-Fi; the laptop on the hall switch's port 5.
    /// Everyone was found in `found` order.
    fn with_an_extender(found: &[(InfrastructureId, &str)]) -> Wiring {
        with_an_extender_partly_trusted(found, &[])
    }

    /// The same, with `untrusted` found too, nobody having trusted them yet.
    fn with_an_extender_partly_trusted(
        known: &[(InfrastructureId, &str)],
        untrusted: &[(InfrastructureId, &str)],
    ) -> Wiring {
        let hall_reading = reading(
            8,
            &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (EXTENDER, 4), (PHONE, 4), (TABLET, 4), (LAPTOP, 5)],
            &[(4, ATTIC_AP, 1)],
        );
        let attic_reading = access_point(
            true,
            &[(THE_APPLIANCE, 1), (LAPTOP, 1), (PHONE, 2), (EXTENDER, 2), (TABLET, 2)],
            &[(1, HALL_SWITCH, 4)],
            &[(PHONE, -50), (EXTENDER, -67)],
        );
        let landing_reading = access_point(
            false,
            &[(THE_APPLIANCE, 2), (LAPTOP, 2), (PHONE, 2), (ATTIC_AP, 2), (TABLET, 2)],
            &[],
            &[(TABLET, -58)],
        );
        with_untrusted_behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, EXTENDER, PHONE, TABLET, LAPTOP],
            &[device("5", &[PHONE]), device("1", &[TABLET]), device("2", &[LAPTOP])],
            known,
            untrusted,
            &[(hall(), hall_reading), (attic(), attic_reading), (landing(), landing_reading)],
        )
    }

    #[test]
    fn an_extender_nobody_trusted_yet_hangs_on_the_wifi_of_an_access_point_nobody_trusted_either() {
        // Only the hall switch is trusted: the attic and the extender are placed all the same.
        let wiring =
            with_an_extender_partly_trusted(&[(hall(), HALL_SWITCH)], &[(attic(), ATTIC_AP), (landing(), EXTENDER)]);

        let over_wifi = link(&wiring, "3:wifi:4");
        assert_eq!(over_wifi.ends, [at(&attic(), None), at(&landing(), None)]);
        assert_eq!((over_wifi.source, over_wifi.signal_dbm), (LinkSource::WifiClient, Some(-67)));
        assert!(wiring.over_wifi(&landing()));
        assert_eq!(link(&wiring, "1:4").ends, [at(&hall(), Some(4)), at(&attic(), Some(1))]);
        assert_eq!(wiring.trunks, [3], "the trusted hall switch is on port 3");
        // Its own Wi-Fi client is on its Wi-Fi, weakly separated, as on any access point nobody trusted.
        let tablet = &wiring.attachments[&DeviceId("1".into())];
        assert_eq!((&tablet.point, tablet.separation), (&at(&landing(), None), Separation::Weak));
    }

    #[test]
    fn an_access_point_among_anothers_wifi_clients_is_linked_over_wifi_with_its_own_clients_behind_it() {
        let wiring = with_an_extender(&[(hall(), HALL_SWITCH), (attic(), ATTIC_AP), (landing(), EXTENDER)]);

        // Over the attic's Wi-Fi, with the signal the attic hears it at: no port at either end.
        let over_wifi = link(&wiring, "3:wifi:4");
        assert_eq!(over_wifi.ends, [at(&attic(), None), at(&landing(), None)]);
        assert_eq!(
            (over_wifi.source, over_wifi.signal_dbm, over_wifi.speed_mbps, over_wifi.both_can_mbps),
            (LinkSource::WifiClient, Some(-67), None, None)
        );
        assert!(wiring.over_wifi(&landing()));
        assert!(!wiring.over_wifi(&attic()), "the attic is cabled");
        assert_eq!(link(&wiring, "1:4").ends, [at(&hall(), Some(4)), at(&attic(), Some(1))]);
        assert_eq!(wiring.links.len(), 3, "the box to the hall switch, to the attic, to the extender");
        assert_eq!(port(&wiring, 3).link, Some(hall()));

        // Its own clients are on its Wi-Fi; the attic's on the attic's.
        let tablet = &wiring.attachments[&DeviceId("1".into())];
        assert_eq!((&tablet.point, tablet.signal_dbm), (&at(&landing(), None), Some(-58)));
        let phone = &wiring.attachments[&DeviceId("5".into())];
        assert_eq!((&phone.point, phone.signal_dbm), (&at(&attic(), None), Some(-50)));
        // What it learned over its way up is no client of its.
        assert_eq!(wiring.attachments[&DeviceId("2".into())].point, at(&hall(), Some(5)));
        // Neither of its ports leads anywhere: its way up is the Wi-Fi.
        assert!(wiring.items[&landing()].iter().all(|p| p.link.is_none() && p.device.is_none()));
        assert_eq!(item_port(&wiring, &attic(), 2).link, None, "the attic's radio carries it, as any client");
    }

    #[test]
    fn an_extender_found_before_the_access_point_it_joins_still_hangs_off_it() {
        let wiring = with_an_extender(&[(landing(), EXTENDER), (attic(), ATTIC_AP), (hall(), HALL_SWITCH)]);

        assert_eq!(port(&wiring, 3).link, Some(hall()), "the root is the switch nearest the box");
        assert_eq!(link(&wiring, "3:wifi:4").ends, [at(&attic(), None), at(&landing(), None)]);
        assert_eq!(wiring.links.len(), 3);
    }

    #[test]
    fn several_addresses_behind_a_switch_port_with_no_lldp_neighbour_are_an_inferred_switch() {
        // An unmanaged switch on the hall switch's port 6, with the tablet and the laptop behind it.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (TABLET, 6), (LAPTOP, 6)], &[]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, TABLET, LAPTOP],
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[(hall(), HALL_SWITCH)],
            &[(hall(), hall_reading)],
        );

        let inferred = inferred_id(&hall(), 6);
        assert_eq!(inferred, InfrastructureId("inferred-1-6".into()));
        assert_eq!(
            wiring.inferred,
            vec![InferredSwitch {
                id: inferred.clone(),
                on: at(&hall(), Some(6)),
                heard: vec![TABLET.into(), LAPTOP.into()]
            }]
        );
        let to_it = link(&wiring, "1:6");
        assert_eq!(to_it.ends, [at(&hall(), Some(6)), at(&inferred, None)]);
        assert_eq!((to_it.source, to_it.speed_mbps), (LinkSource::SeveralAddresses, Some(1000)));
        assert_eq!(item_port(&wiring, &hall(), 6).link, Some(inferred.clone()));
        for id in ["1", "2"] {
            assert_eq!(
                wiring.attachments[&DeviceId(id.into())],
                Attachment {
                    point: at(&inferred, None),
                    separation: Separation::Weak,
                    link_speed_mbps: None,
                    signal_dbm: None,
                    hardware_addresses: vec![if id == "1" { TABLET } else { LAPTOP }.into()],
                    unknown: false,
                }
            );
        }
    }

    #[test]
    fn a_device_alone_on_a_switch_port_is_attached_to_that_port() {
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (LAPTOP, 5)], &[]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, LAPTOP],
            &[device("2", &[LAPTOP])],
            &[(hall(), HALL_SWITCH)],
            &[(hall(), hall_reading)],
        );

        assert_eq!(
            wiring.attachments[&DeviceId("2".into())],
            Attachment {
                point: at(&hall(), Some(5)),
                separation: Separation::Weak,
                link_speed_mbps: Some(1000),
                signal_dbm: None,
                hardware_addresses: vec![LAPTOP.into()],
                unknown: false,
            },
            "weak: on the LAN untagged, until the plan puts it on its group VLAN"
        );
        assert_eq!(item_port(&wiring, &hall(), 5).device, Some(DeviceId("2".into())));
        assert_eq!(
            item_port(&wiring, &hall(), 1),
            &WiredPort {
                port: 1,
                wan: false,
                wifi: false,
                connected: Some(true),
                speed_mbps: Some(1000),
                both_can_mbps: None,
                link: None,
                device: None,
                poe: None,
                traffic: None,
            }
        );
        assert_eq!(wiring.links.len(), 1, "a device is no item of infrastructure: no link");
    }

    #[test]
    fn behind_a_switch_or_access_point_that_asked_radius_a_device_alone_on_a_port_or_on_its_wifi_is_strongly_separated()
    {
        // The hall switch on the box's port 3 asked the appliance's RADIUS server: the laptop alone on
        // its port 5 is on its group's VLAN. The tablet and the printer share its port 6, behind an
        // unmanaged switch, which gets no MAB. The attic access point on its port 4 asked too: the
        // phone on its Wi-Fi is on its group's VLAN.
        use crate::readings::ReadPort;
        const PRINTER: &str = "02:00:00:00:00:03";
        let hall_reading = reading(
            8,
            &[(THE_APPLIANCE, 8), (LAPTOP, 5), (TABLET, 6), (PRINTER, 6), (ATTIC_AP, 4), (PHONE, 4)],
            &[(4, ATTIC_AP, 1)],
        );
        let mut attic_reading = reading(1, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[(1, HALL_SWITCH, 4)]);
        attic_reading.ports.push(ReadPort { port: 2, speed_mbps: Some(866), both_can_mbps: None, wifi: true });
        let heard: Vec<HeardAddress> = [HALL_SWITCH, ATTIC_AP, LAPTOP, TABLET, PRINTER, PHONE]
            .iter()
            .map(|a| HeardAddress::on_port(a.to_string(), 3))
            .collect();
        let devices = [device("1", &[TABLET]), device("2", &[LAPTOP]), device("3", &[PRINTER]), device("5", &[PHONE])];
        let known = [(hall(), HALL_SWITCH.to_string()), (attic(), ATTIC_AP.to_string())];
        let readings: Readings = [(hall(), hall_reading), (attic(), attic_reading)].into_iter().collect();
        let wired = |asked_radius: &BTreeMap<InfrastructureId, MacAuthentication>| {
            wire(Facts {
                box_address: None,
                ports: &[1, 2, 3, 4],
                wan: Some(1),
                heard: &heard,
                online: &BTreeSet::new(),
                speeds: &BTreeMap::new(),
                devices: &devices,
                known: &known,
                untrusted: &[],
                black_holed: &[],
                readings: &readings,
                asked_radius,
            })
        };
        let separation = |wiring: &Wiring, id: &str| wiring.attachments[&DeviceId(id.into())].separation;

        let capabilities = |hall_mab| BTreeMap::from([(hall(), hall_mab), (attic(), MacAuthentication::Unsupported)]);
        let asked = wired(&capabilities(MacAuthentication::Unknown));
        assert_eq!(separation(&asked, "2"), Separation::Strong, "alone on a port, so on its VLAN by MAB");
        assert_eq!(separation(&asked, "5"), Separation::Strong, "on Wi-Fi, a VLAN per client from RADIUS");
        assert_eq!(separation(&asked, "1"), Separation::Weak, "behind an unmanaged switch");
        assert_eq!(separation(&asked, "3"), Separation::Weak, "behind an unmanaged switch");
        assert!(item_port(&asked, &attic(), 2).wifi, "the access point's radio");

        let wifi_only = wired(&capabilities(MacAuthentication::Unsupported));
        assert_eq!(
            separation(&wifi_only, "2"),
            Separation::Weak,
            "RADIUS for Wi-Fi cannot separate a port without MAB"
        );
        assert_eq!(separation(&wifi_only, "5"), Separation::Strong, "the radio still puts each client on its VLAN");

        let not_yet = wired(&BTreeMap::new());
        for id in ["1", "2", "3", "5"] {
            assert_eq!(separation(&not_yet, id), Separation::Weak, "on the LAN untagged until it asks");
        }
    }

    #[test]
    fn a_device_roaming_between_access_points_of_both_kinds_has_the_separation_of_the_one_it_is_on() {
        // Mixed access points (#253), both behind the hall switch on the box's port 3: the attic's,
        // on its port 4, puts each device on its group's VLAN (it asked the appliance's RADIUS
        // server); the cellar's, on its port 7, can't, and bridges its Wi-Fi onto the LAN untagged.
        use crate::readings::{ReadPort, Station};
        const CELLAR_AP: &str = "02:00:00:00:00:24";
        let cellar = InfrastructureId("4".into());
        let access_point = |uplink_to: u32, phone: bool| {
            let mut read = reading(1, &[(THE_APPLIANCE, 1)], &[(1, HALL_SWITCH, uplink_to)]);
            read.ports.push(ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true });
            if phone {
                read.learned.push(crate::readings::Learned { hardware_address: PHONE.into(), port: 2 });
                read.stations.push(Station { hardware_address: PHONE.into(), signal_dbm: -60 });
            }
            read
        };
        let heard: Vec<HeardAddress> =
            [HALL_SWITCH, ATTIC_AP, CELLAR_AP, PHONE].iter().map(|a| HeardAddress::on_port(a.to_string(), 3)).collect();
        let devices = [device("5", &[PHONE])];
        let known = [
            (hall(), HALL_SWITCH.to_string()),
            (attic(), ATTIC_AP.to_string()),
            (cellar.clone(), CELLAR_AP.to_string()),
        ];
        let asked_radius =
            BTreeMap::from([(hall(), MacAuthentication::Unknown), (attic(), MacAuthentication::Unknown)]);
        let phone_on = |in_the_attic: bool| {
            let phone_at = if in_the_attic { 4 } else { 7 };
            let hall_reading = reading(
                8,
                &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (CELLAR_AP, 7), (PHONE, phone_at)],
                &[(4, ATTIC_AP, 1), (7, CELLAR_AP, 1)],
            );
            let readings: Readings = [
                (hall(), hall_reading),
                (attic(), access_point(4, in_the_attic)),
                (cellar.clone(), access_point(7, !in_the_attic)),
            ]
            .into_iter()
            .collect();
            let wiring = wire(Facts {
                box_address: None,
                ports: &[1, 2, 3, 4],
                wan: Some(1),
                heard: &heard,
                online: &BTreeSet::new(),
                speeds: &BTreeMap::new(),
                devices: &devices,
                known: &known,
                untrusted: &[],
                black_holed: &[],
                readings: &readings,
                asked_radius: &asked_radius,
            });
            let phone = &wiring.attachments[&DeviceId("5".into())];
            (phone.point.clone(), phone.separation)
        };

        assert_eq!(phone_on(true), (at(&attic(), None), Separation::Strong), "on its group's VLAN");
        assert_eq!(phone_on(false), (at(&cellar, None), Separation::Weak), "on the LAN untagged, as behind a hub");
        assert_eq!(phone_on(true), (at(&attic(), None), Separation::Strong), "and back");
    }

    #[test]
    fn a_phone_on_an_access_point_that_tells_its_wifi_is_by_group_is_strongly_separated_without_radius() {
        use crate::readings::{ReadPort, Station};
        let separation = |wifi_by_group: bool| {
            let mut attic_reading = reading(1, &[(THE_APPLIANCE, 1)], &[]);
            attic_reading.ports.push(ReadPort { port: 2, speed_mbps: Some(1000), both_can_mbps: None, wifi: false });
            attic_reading.learned.push(crate::readings::Learned { hardware_address: LAPTOP.into(), port: 2 });
            attic_reading.stations.push(Station { hardware_address: PHONE.into(), signal_dbm: -60 });
            attic_reading.wifi_by_group = wifi_by_group;
            let wiring = behind_port_3(
                &[ATTIC_AP, PHONE, LAPTOP],
                &[device("5", &[PHONE]), device("2", &[LAPTOP])],
                &[(attic(), ATTIC_AP)],
                &[(attic(), attic_reading)],
            );
            ["5", "2"].map(|id| wiring.attachments[&DeviceId(id.into())].separation)
        };

        assert_eq!(
            separation(true),
            [Separation::Strong, Separation::Weak],
            "its cabled laptop is on the LAN untagged"
        );
        assert_eq!(separation(false), [Separation::Weak, Separation::Weak]);
    }

    #[test]
    fn a_device_no_reported_switch_learned_is_on_the_switch_nearest_the_box() {
        // Its entry aged out of the hall switch's forwarding table.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8)], &[]);
        let wiring = behind_port_3(
            &[HALL_SWITCH, LAPTOP],
            &[device("2", &[LAPTOP])],
            &[(hall(), HALL_SWITCH)],
            &[(hall(), hall_reading)],
        );

        assert_eq!(wiring.attachments[&DeviceId("2".into())].point, at(&hall(), None));
    }

    // ---- what the Black hole cuts off (#180) ----

    /// The household's box, with everything in `heard` heard on port 3: the reported `known`, those
    /// nobody trusted yet (`untrusted`) and those in the Black hole (`holed`), as `readings` has them.
    fn in_the_black_hole_behind_port_3(
        heard: &[&str],
        devices: &[SeenDevice],
        known: &[(InfrastructureId, &str)],
        untrusted: &[(InfrastructureId, &str)],
        holed: &[(InfrastructureId, &str)],
        readings: &Readings,
    ) -> Wiring {
        let heard: Vec<(&str, u32)> = heard.iter().map(|a| (*a, 3)).collect();
        in_the_black_hole(&heard, devices, known, untrusted, holed, readings)
    }

    /// The same, with each of `heard` heard on the box's port it says.
    fn in_the_black_hole(
        heard: &[(&str, u32)],
        devices: &[SeenDevice],
        known: &[(InfrastructureId, &str)],
        untrusted: &[(InfrastructureId, &str)],
        holed: &[(InfrastructureId, &str)],
        readings: &Readings,
    ) -> Wiring {
        let heard: Vec<HeardAddress> =
            heard.iter().map(|(a, port)| HeardAddress::on_port(a.to_string(), *port)).collect();
        let owned = |items: &[(InfrastructureId, &str)]| -> Vec<(InfrastructureId, String)> {
            items.iter().map(|(id, a)| (id.clone(), a.to_string())).collect()
        };
        wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard,
            online: &BTreeSet::new(),
            speeds: &BTreeMap::new(),
            devices,
            known: &owned(known),
            untrusted: &owned(untrusted),
            black_holed: &owned(holed),
            readings,
            asked_radius: &BTreeMap::new(),
        })
    }

    const STRANGER: &str = "02:00:00:00:00:77";

    /// The attic access point in the Black hole on the hall switch's port 4 (its uplink port 1), the
    /// phone on its port 2; the hall switch, which `hall` says, reported or not, learned what
    /// `hall_learned` says besides the box. The access point's reading is as it went in.
    fn attic_in_the_black_hole(hall: &str, hall_learned: &[(&str, u32)], held: Option<Link>) -> Wiring {
        let mut learned = vec![(THE_APPLIANCE, 8)];
        learned.extend_from_slice(hall_learned);
        let mut readings: Readings = [
            (super::tests::hall(), reading(8, &learned, &[])),
            (attic(), reading(2, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[])),
        ]
        .into_iter()
        .collect();
        readings.held.extend(held.map(|l| (attic(), l)));
        let switch = [(super::tests::hall(), HALL_SWITCH)];
        let (known, untrusted): (&[_], &[_]) = if hall == "reported" { (&switch, &[]) } else { (&[], &switch) };
        in_the_black_hole_behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE, STRANGER],
            &[device("5", &[PHONE])],
            known,
            untrusted,
            &[(attic(), ATTIC_AP)],
            &readings,
        )
    }

    #[test]
    fn a_switch_in_the_black_hole_alone_on_a_box_port_cuts_the_port_with_everything_behind_it() {
        // Read before it went in: the tablet on its port 2.
        let readings: Readings = [(hall(), reading(8, &[(THE_APPLIANCE, 8), (TABLET, 2)], &[]))].into_iter().collect();
        let wiring = in_the_black_hole_behind_port_3(
            &[HALL_SWITCH, TABLET, STRANGER],
            &[device("1", &[TABLET])],
            &[],
            &[],
            &[(hall(), HALL_SWITCH)],
            &readings,
        );

        assert_eq!(link(&wiring, "appliance:3").ends, [on_the_box(3), at(&hall(), Some(8))], "where it is");
        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, at(&hall(), Some(2)), "the tablet stays");
        assert_eq!(wiring.trunks, Vec::<u32>::new());
        let cut = &wiring.cut_off;
        assert_eq!(cut.ports, [3]);
        assert_eq!(cut.through, []);
        assert_eq!(cut.items, BTreeSet::from([hall()]));
        assert_eq!(cut.devices, BTreeSet::from([DeviceId("1".into())]));
        assert!(cut.addresses.contains(TABLET) && cut.addresses.contains(HALL_SWITCH));
    }

    #[test]
    fn an_access_point_in_the_black_hole_behind_a_reported_switch_cuts_off_all_its_port_learned_and_wants_it_disabled()
    {
        let wiring =
            attic_in_the_black_hole("reported", &[(ATTIC_AP, 4), (PHONE, 4), (STRANGER, 4), (TABLET, 2)], None);

        assert_eq!(link(&wiring, "1:4").ends, [at(&hall(), Some(4)), at(&attic(), Some(1))]);
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&attic(), Some(2)));
        let cut = &wiring.cut_off;
        assert_eq!(cut.ports, Vec::<u32>::new(), "the box's port carries the hall switch too");
        assert_eq!(cut.through, [Through { on: at(&hall(), Some(4)), to: attic(), open: true }]);
        assert_eq!(cut.devices, BTreeSet::from([DeviceId("5".into())]));
        let cut: Vec<&str> = cut.addresses.iter().map(String::as_str).collect();
        assert_eq!(cut, [PHONE, ATTIC_AP, STRANGER], "all the hall switch learned on port 4, and nothing else");
    }

    #[test]
    fn behind_a_switch_nobody_trusted_yet_only_what_is_placed_behind_it_is_cut_off() {
        let wiring = attic_in_the_black_hole("untrusted", &[(ATTIC_AP, 4), (PHONE, 4), (STRANGER, 4)], None);

        let cut = &wiring.cut_off;
        assert_eq!(cut.through, [], "the router asks nothing of a switch it doesn't trust");
        let cut: Vec<&str> = cut.addresses.iter().map(String::as_str).collect();
        assert_eq!(cut, [PHONE, ATTIC_AP]);
    }

    #[test]
    fn once_the_port_to_it_is_disabled_it_and_what_is_behind_it_stay_where_they_were() {
        let before = attic_in_the_black_hole("reported", &[(ATTIC_AP, 4), (PHONE, 4)], None);
        let held = link(&before, "1:4").clone();

        // The hall switch's port 4 is down, and its forwarding table has forgotten them.
        let mut wiring = attic_in_the_black_hole("reported", &[], Some(held));
        assert_eq!(link(&wiring, "1:4").ends, [at(&hall(), Some(4)), at(&attic(), Some(1))]);
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&attic(), Some(2)));
        assert!(wiring.cut_off.through[0].open, "its reading says port 4 is up");

        let mut readings = Readings::new();
        let mut hall_reading = reading(8, &[(THE_APPLIANCE, 8)], &[]);
        hall_reading.ports[3].speed_mbps = None;
        readings.items.insert(hall(), hall_reading);
        readings.items.insert(attic(), reading(2, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[]));
        readings.held.insert(attic(), link(&before, "1:4").clone());
        wiring = in_the_black_hole_behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[(hall(), HALL_SWITCH)],
            &[],
            &[(attic(), ATTIC_AP)],
            &readings,
        );
        assert_eq!(wiring.cut_off.through, [Through { on: at(&hall(), Some(4)), to: attic(), open: false }]);
        assert!(wiring.cut_off.devices.contains(&DeviceId("5".into())), "the phone is still cut off");
    }

    #[test]
    fn a_device_that_turns_up_on_another_port_is_no_longer_cut_off() {
        // The phone moved to the hall switch's port 6; the access point's reading still has it.
        let wiring = attic_in_the_black_hole("reported", &[(ATTIC_AP, 4), (PHONE, 6)], None);

        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&hall(), Some(6)));
        assert!(wiring.cut_off.devices.is_empty());
        assert!(!wiring.cut_off.addresses.contains(PHONE));
    }

    #[test]
    fn an_extender_in_the_black_hole_on_a_reported_access_points_wifi_is_open_while_it_is_listed() {
        use crate::readings::{ReadPort, Station};
        const EXTENDER: &str = "02:00:00:00:00:24";
        let extender = InfrastructureId("4".into());
        let wired = |listed: bool| {
            // Off its Wi-Fi, the access point has forgotten it and what is behind it.
            let learned: &[_] =
                if listed { &[(THE_APPLIANCE, 1), (EXTENDER, 2), (PHONE, 2)] } else { &[(THE_APPLIANCE, 1)] };
            let mut attic_reading = reading(1, learned, &[]);
            attic_reading.ports.push(ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true });
            attic_reading.stations =
                if listed { vec![Station { hardware_address: EXTENDER.into(), signal_dbm: -67 }] } else { vec![] };
            let mut extender_reading = reading(1, &[(PHONE, 1)], &[]);
            extender_reading.ports[0].wifi = true;
            extender_reading.stations = vec![Station { hardware_address: PHONE.into(), signal_dbm: -50 }];
            let mut readings: Readings =
                [(attic(), attic_reading), (extender.clone(), extender_reading)].into_iter().collect();
            if !listed {
                readings.held.insert(
                    extender.clone(),
                    Link {
                        ends: [at(&attic(), None), at(&extender, None)],
                        source: LinkSource::WifiClient,
                        speed_mbps: None,
                        both_can_mbps: None,
                        signal_dbm: Some(-67),
                    },
                );
            }
            in_the_black_hole_behind_port_3(
                &[ATTIC_AP, EXTENDER, PHONE],
                &[device("5", &[PHONE])],
                &[(attic(), ATTIC_AP)],
                &[],
                &[(extender.clone(), EXTENDER)],
                &readings,
            )
        };

        let listed = wired(true);
        assert_eq!(listed.cut_off.through, [Through { on: at(&attic(), None), to: extender.clone(), open: true }]);
        assert_eq!(listed.attachments[&DeviceId("5".into())].point, at(&extender, None), "on the extender's Wi-Fi");
        assert!(listed.cut_off.addresses.contains(PHONE));

        let off = wired(false);
        assert_eq!(off.cut_off.through, [Through { on: at(&attic(), None), to: extender.clone(), open: false }]);
        assert!(off.cut_off.devices.contains(&DeviceId("5".into())), "still where it was");
    }

    #[test]
    fn one_in_the_black_hole_behind_another_adds_nothing_of_its_own() {
        // The hall switch alone on port 3 and the attic access point on its port 4, both in the Black
        // hole, as each read before it went in.
        let readings: Readings = [
            (hall(), reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (PHONE, 4)], &[])),
            (attic(), reading(2, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[])),
        ]
        .into_iter()
        .collect();
        let wiring = in_the_black_hole_behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[],
            &[],
            &[(hall(), HALL_SWITCH), (attic(), ATTIC_AP)],
            &readings,
        );

        assert_eq!(wiring.cut_off.ports, [3]);
        assert_eq!(wiring.cut_off.through, []);
        assert_eq!(wiring.cut_off.items, BTreeSet::from([hall(), attic()]));
    }

    // ---- one place on the map, the freshest observation first (#181) ----

    /// The attic access point in the Black hole, held where it was, on the reported hall switch's port
    /// 4, the hall switch on the box's port 3 and read before anything moved: it learned the access
    /// point and the phone on its port 4. Each of `heard` is where the box heard it last.
    fn attic_held_on_the_hall_switch(heard: &[(&str, u32)], attic_reading: ItemReading) -> Wiring {
        let before = attic_in_the_black_hole("reported", &[(ATTIC_AP, 4), (PHONE, 4)], None);
        let mut readings: Readings = [
            (hall(), reading(8, &[(THE_APPLIANCE, 8), (TABLET, 8), (LAPTOP, 8), (ATTIC_AP, 4), (PHONE, 4)], &[])),
            (attic(), attic_reading),
        ]
        .into_iter()
        .collect();
        readings.held.insert(attic(), link(&before, "1:4").clone());
        in_the_black_hole(
            heard,
            &[device("5", &[PHONE])],
            &[(hall(), HALL_SWITCH)],
            &[],
            &[(attic(), ATTIC_AP)],
            &readings,
        )
    }

    fn the_attics_reading() -> ItemReading {
        reading(2, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[])
    }

    #[test]
    fn a_device_from_behind_one_in_the_black_hole_heard_on_another_box_port_is_there_and_no_longer_cut_off() {
        // The phone turns up on the box's port 2, before the hall switch is read again.
        let wiring =
            attic_held_on_the_hall_switch(&[(HALL_SWITCH, 3), (ATTIC_AP, 3), (PHONE, 2)], the_attics_reading());

        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, on_the_box(2));
        assert!(wiring.cut_off.devices.is_empty());
        assert!(!wiring.cut_off.addresses.contains(PHONE), "the box heard it on port 2 since: {:?}", wiring.cut_off);
        assert!(wiring.cut_off.addresses.contains(ATTIC_AP));
    }

    #[test]
    fn one_in_the_black_hole_heard_on_another_box_port_hangs_there_once_not_where_it_was_held() {
        // The access point, with the phone behind it, is plugged into the box's port 4.
        let wiring =
            attic_held_on_the_hall_switch(&[(HALL_SWITCH, 3), (ATTIC_AP, 4), (PHONE, 4)], the_attics_reading());

        let to_attic: Vec<&Link> = wiring.links.iter().filter(|l| l.ends[1].item == attic()).collect();
        assert_eq!(to_attic.len(), 1, "one link to it: {to_attic:?}");
        assert_eq!(to_attic[0].ends[0], on_the_box(4));
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&attic(), Some(2)));
        assert_eq!(wiring.cut_off.ports, [4]);
        assert_eq!(wiring.cut_off.through, [], "the hall switch no longer leads to it");
        assert!(item_port(&wiring, &hall(), 4).link.is_none(), "nothing hangs off the hall switch's port 4");
    }

    #[test]
    fn a_wifi_client_of_one_in_the_black_hole_heard_on_another_switch_port_is_there() {
        use crate::readings::{ReadPort, Station};
        // As the access point read before it went in: the phone on its Wi-Fi.
        let mut attic_reading = reading(1, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[]);
        attic_reading.ports.push(ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true });
        attic_reading.stations = vec![Station { hardware_address: PHONE.into(), signal_dbm: -50 }];
        let before = attic_in_the_black_hole("reported", &[(ATTIC_AP, 4), (PHONE, 4)], None);
        let mut readings: Readings = [
            // Read since: the phone on the hall switch's port 6.
            (hall(), reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (PHONE, 6)], &[])),
            (attic(), attic_reading),
        ]
        .into_iter()
        .collect();
        readings.held.insert(attic(), link(&before, "1:4").clone());
        let wiring = in_the_black_hole_behind_port_3(
            &[HALL_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[(hall(), HALL_SWITCH)],
            &[],
            &[(attic(), ATTIC_AP)],
            &readings,
        );

        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&hall(), Some(6)));
        assert!(wiring.cut_off.devices.is_empty());
    }

    #[test]
    fn one_in_the_black_hole_plugged_into_another_switch_hangs_there_once_whatever_it_told_before() {
        // The access point told over LLDP, before it went in, that it hung off the hall switch's port
        // 4. It is plugged into the desk switch's port 3 since, the desk switch on the hall switch's
        // port 2, and both read since.
        let hall_learned = [(THE_APPLIANCE, 8), (TABLET, 8), (LAPTOP, 8), (DESK_SWITCH, 2), (ATTIC_AP, 2), (PHONE, 2)];
        let desk_learned = [(THE_APPLIANCE, 1), (TABLET, 1), (LAPTOP, 1), (ATTIC_AP, 3), (PHONE, 3)];
        let mut readings: Readings = [
            (hall(), reading(8, &hall_learned, &[(2, DESK_SWITCH, 1)])),
            (desk(), reading(4, &desk_learned, &[(1, HALL_SWITCH, 2), (3, ATTIC_AP, 1)])),
            (attic(), reading(2, &[(THE_APPLIANCE, 1), (PHONE, 2)], &[(1, HALL_SWITCH, 4)])),
        ]
        .into_iter()
        .collect();
        let held = Link {
            ends: [at(&hall(), Some(4)), at(&attic(), Some(1))],
            source: LinkSource::Lldp,
            speed_mbps: Some(1000),
            both_can_mbps: None,
            signal_dbm: None,
        };
        readings.held.insert(attic(), held);
        let wiring = in_the_black_hole_behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[(hall(), HALL_SWITCH), (desk(), DESK_SWITCH)],
            &[],
            &[(attic(), ATTIC_AP)],
            &readings,
        );

        let to_attic: Vec<&Link> = wiring.links.iter().filter(|l| l.ends[1].item == attic()).collect();
        assert_eq!(to_attic.len(), 1, "one link to it: {to_attic:?}");
        assert_eq!(to_attic[0].ends, [at(&desk(), Some(3)), at(&attic(), Some(1))]);
        assert_eq!(item_port(&wiring, &hall(), 4).link, None);
        assert_eq!(wiring.cut_off.through, [Through { on: at(&desk(), Some(3)), to: attic(), open: true }]);
    }

    #[test]
    fn a_switch_from_behind_one_in_the_black_hole_plugged_in_elsewhere_hangs_there_once() {
        // The desk switch was on the attic access point's port 2 when the access point went in, the
        // phone on its port 3. It is plugged into the hall switch's port 6 since, and read since.
        let hall_learned = [(THE_APPLIANCE, 8), (TABLET, 8), (LAPTOP, 8), (ATTIC_AP, 4), (DESK_SWITCH, 6), (PHONE, 6)];
        let desk_learned = [(THE_APPLIANCE, 1), (TABLET, 1), (LAPTOP, 1), (ATTIC_AP, 1), (PHONE, 3)];
        let readings: Readings = [
            (hall(), reading(8, &hall_learned, &[])),
            (desk(), reading(4, &desk_learned, &[])),
            (attic(), reading(2, &[(THE_APPLIANCE, 1), (DESK_SWITCH, 2), (PHONE, 2)], &[(2, DESK_SWITCH, 1)])),
        ]
        .into_iter()
        .collect();
        let wiring = in_the_black_hole_behind_port_3(
            &[HALL_SWITCH, DESK_SWITCH, ATTIC_AP, PHONE],
            &[device("5", &[PHONE])],
            &[(hall(), HALL_SWITCH), (desk(), DESK_SWITCH)],
            &[],
            &[(attic(), ATTIC_AP)],
            &readings,
        );

        let to_desk: Vec<&Link> = wiring.links.iter().filter(|l| l.ends[1].item == desk()).collect();
        assert_eq!(to_desk.len(), 1, "one link to it: {to_desk:?}");
        assert_eq!(to_desk[0].ends[0], at(&hall(), Some(6)));
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, at(&desk(), Some(3)));
        assert_eq!(wiring.cut_off.items, BTreeSet::from([attic()]));
        assert!(!wiring.cut_off.addresses.contains(PHONE) && !wiring.cut_off.addresses.contains(DESK_SWITCH));
    }

    /// The box's own Wi-Fi: no port of it.
    fn own_wifi() -> ItemPort {
        ItemPort { item: appliance(), port: None }
    }

    #[test]
    fn devices_on_the_boxs_own_wifi_are_attached_to_the_box_with_no_port_and_weak_separation() {
        let devices = [device("1", &[TABLET]), device("2", &[LAPTOP]), device("3", &[PHONE])];
        let wiring = wired(&heard_with_wifi(&[(LAPTOP, 2)], &[TABLET, PHONE]), &devices, &[]);

        for (id, address) in [("1", TABLET), ("3", PHONE)] {
            assert_eq!(
                wiring.attachments[&DeviceId(id.into())],
                attached(own_wifi(), Separation::Weak, None, &[address]),
                "the radio serves every access group one network"
            );
        }
        assert_eq!(wiring.attachments[&DeviceId("2".into())].point, on_the_box(2));
        assert_eq!(wiring.attachments[&DeviceId("2".into())].separation, Separation::Strong, "a port is as it was");
        assert!(wiring.ports.iter().all(|p| p.device != Some(DeviceId("1".into()))), "the tablet is on no port");
        assert!(wiring.links.is_empty() && wiring.inferred.is_empty(), "several on a radio are no switch");
        assert!(wiring.trunks.is_empty());
    }

    #[test]
    fn a_device_last_heard_on_the_boxs_own_wifi_has_left_its_port() {
        // Each address is where it was last heard: the tablet was on port 2, and joined the Wi-Fi.
        let wiring = wired(&heard_with_wifi(&[], &[TABLET]), &[device("1", &[TABLET])], &[]);

        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, own_wifi());
        assert_eq!(port(&wiring, 2).device, None);
    }

    /// The landing extender on the box's own Wi-Fi, its radio (port 2) its way up, with the tablet on
    /// its own Wi-Fi, and the phone on the box's Wi-Fi beside it. The extender is reported, or in the
    /// Black hole.
    fn extender_on_the_boxs_wifi(holed: bool) -> Wiring {
        let reading = access_point(false, &[(THE_APPLIANCE, 2), (PHONE, 2), (TABLET, 2)], &[], &[(TABLET, -60)]);
        let readings: Readings = [(landing(), reading)].into_iter().collect();
        let extender = [(landing(), EXTENDER.to_string())];
        let (known, black_holed): (&[_], &[_]) = if holed { (&[], &extender) } else { (&extender, &[]) };
        wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard_with_wifi(&[(LAPTOP, 2)], &[EXTENDER, TABLET, PHONE]),
            online: &BTreeSet::new(),
            speeds: &BTreeMap::new(),
            devices: &[device("1", &[TABLET]), device("2", &[LAPTOP]), device("5", &[PHONE])],
            known,
            untrusted: &[],
            black_holed,
            readings: &readings,
            asked_radius: &BTreeMap::new(),
        })
    }

    #[test]
    fn an_access_point_on_the_boxs_own_wifi_reaches_it_over_wifi_with_its_own_clients_behind_it() {
        let wiring = extender_on_the_boxs_wifi(false);

        assert_eq!(wiring.links.len(), 1);
        assert_eq!(wiring.links[0].ends, [own_wifi(), at(&landing(), None)]);
        assert_eq!(wiring.links[0].source, LinkSource::WifiClient);
        assert_eq!(wiring.links[0].id(), format!("appliance:wifi:{}", landing()));
        assert!(wiring.reached_over_wifi(&landing()), "no cable leads to it");
        assert!(wiring.trunks.is_empty(), "a radio carries no group VLAN");
        let tablet = &wiring.attachments[&DeviceId("1".into())];
        assert_eq!((&tablet.point, tablet.signal_dbm), (&at(&landing(), None), Some(-60)), "the extender lists it");
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, own_wifi(), "nobody lists the phone");
        assert!(wiring.unplaced.is_empty());
    }

    #[test]
    fn two_access_points_on_the_boxs_own_wifi_that_tell_nothing_each_reach_it_over_wifi() {
        let found = [(attic(), ATTIC_AP.to_string()), (landing(), EXTENDER.to_string())];
        let wiring = wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard_with_wifi(&[], &[ATTIC_AP, EXTENDER, PHONE]),
            online: &BTreeSet::new(),
            speeds: &BTreeMap::new(),
            devices: &[device("5", &[PHONE])],
            known: &[],
            untrusted: &found,
            black_holed: &[],
            readings: &Readings::new(),
            asked_radius: &BTreeMap::new(),
        });

        let ends: Vec<&[ItemPort; 2]> = wiring.links.iter().map(|l| &l.ends).collect();
        assert_eq!(ends, [&[own_wifi(), at(&attic(), None)], &[own_wifi(), at(&landing(), None)]]);
        assert!(wiring.links.iter().all(|l| l.source == LinkSource::WifiClient));
        assert!(wiring.unplaced.is_empty(), "a radio carries several, where a port's cable leads to one");
        assert_eq!(wiring.attachments[&DeviceId("5".into())].point, own_wifi());
    }

    #[test]
    fn an_access_point_in_the_black_hole_on_the_boxs_own_wifi_is_cut_off_with_its_clients_and_nobody_beside_it() {
        let wiring = extender_on_the_boxs_wifi(true);

        assert_eq!(wiring.cut_off.items, BTreeSet::from([landing()]));
        assert_eq!(wiring.cut_off.ports, Vec::<u32>::new(), "the radio is never cut whole");
        assert_eq!(wiring.cut_off.devices, BTreeSet::from([DeviceId("1".into())]));
        assert_eq!(wiring.cut_off.addresses, BTreeSet::from([EXTENDER.to_string(), TABLET.to_string()]));
    }

    // ---- a device on the network in several places at once (#256) ----

    /// A laptop's cable and its Wi-Fi, two hardware addresses of one device.
    const CABLE: &str = "02:00:00:00:00:31";
    const WIFI: &str = "02:00:00:00:00:32";

    /// The box with four ports, the WAN on port 1, each of `heard` heard on the port it says, those
    /// in `online` on the network now, the reported `known` and those in the Black hole, `holed`.
    fn online_in(
        heard: &[(&str, u32)],
        online: &[&str],
        devices: &[SeenDevice],
        known: &[(InfrastructureId, &str)],
        holed: &[(InfrastructureId, &str)],
        readings: &Readings,
    ) -> Wiring {
        let heard: Vec<HeardAddress> =
            heard.iter().map(|(a, port)| HeardAddress::on_port(a.to_string(), *port)).collect();
        let owned = |items: &[(InfrastructureId, &str)]| -> Vec<(InfrastructureId, String)> {
            items.iter().map(|(id, a)| (id.clone(), a.to_string())).collect()
        };
        wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard,
            online: &online.iter().map(|a| a.to_string()).collect(),
            speeds: &BTreeMap::new(),
            devices,
            known: &owned(known),
            untrusted: &[],
            black_holed: &owned(holed),
            readings,
            asked_radius: &BTreeMap::new(),
        })
    }

    /// The attic access point, its uplink port 1 and its radio port 2, listing `WIFI` among its Wi-Fi
    /// clients at -60 dBm.
    fn attic_listing_the_laptop() -> ItemReading {
        use crate::readings::{ReadPort, Station};
        let mut attic = reading(1, &[(THE_APPLIANCE, 1), (WIFI, 2)], &[]);
        attic.ports.push(ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true });
        attic.stations = vec![Station { hardware_address: WIFI.into(), signal_dbm: -60 }];
        attic
    }

    fn attached(point: ItemPort, separation: Separation, signal_dbm: Option<i32>, addresses: &[&str]) -> Attachment {
        Attachment {
            point,
            separation,
            link_speed_mbps: None,
            signal_dbm,
            hardware_addresses: addresses.iter().map(|a| a.to_string()).collect(),
            unknown: false,
        }
    }

    #[test]
    fn a_device_on_a_box_port_and_on_the_boxs_own_wifi_at_once_is_in_both_places() {
        // The laptop's cable alone on the box's port 2, its Wi-Fi on the box's own radio (#275).
        let online: BTreeSet<String> = [CABLE, WIFI].iter().map(|a| a.to_string()).collect();
        let wiring = wire(Facts {
            box_address: None,
            ports: &[1, 2, 3, 4],
            wan: Some(1),
            heard: &heard_with_wifi(&[(CABLE, 2)], &[WIFI]),
            online: &online,
            speeds: &BTreeMap::new(),
            devices: &[device("1", &[CABLE, WIFI])],
            known: &[],
            untrusted: &[],
            black_holed: &[],
            readings: &Readings::new(),
            asked_radius: &BTreeMap::new(),
        });

        let laptop = DeviceId("1".into());
        let on_wifi = attached(own_wifi(), Separation::Weak, None, &[WIFI]);
        assert_eq!(wiring.attachments[&laptop], on_wifi, "the place of its newest address");
        assert_eq!(wiring.elsewhere[&laptop], [attached(on_the_box(2), Separation::Strong, None, &[CABLE])]);
        assert_eq!(port(&wiring, 2).device, Some(laptop), "still alone on its port");
        assert!(wiring.links.is_empty() && wiring.inferred.is_empty());
    }

    #[test]
    fn a_device_on_a_box_port_and_an_access_points_wifi_at_once_is_in_both_places() {
        // The laptop's cable alone on the box's port 2, its Wi-Fi on the attic access point on port 3.
        let readings: Readings = [(attic(), attic_listing_the_laptop())].into_iter().collect();
        let place = |addresses: &[&str]| {
            online_in(
                &[(CABLE, 2), (ATTIC_AP, 3), (WIFI, 3)],
                &[CABLE, WIFI, ATTIC_AP],
                &[device("1", addresses)],
                &[(attic(), ATTIC_AP)],
                &[],
                &readings,
            )
        };
        let laptop = DeviceId("1".into());
        let on_wifi = attached(at(&attic(), None), Separation::Weak, Some(-60), &[WIFI]);
        let on_port = attached(on_the_box(2), Separation::Strong, None, &[CABLE]);

        let wifi_newest = place(&[CABLE, WIFI]);
        assert_eq!(wifi_newest.attachments[&laptop], on_wifi, "where its newest address is");
        assert_eq!(wifi_newest.elsewhere[&laptop], std::slice::from_ref(&on_port));
        assert_eq!(port(&wifi_newest, 2).device, Some(laptop.clone()), "alone on its port all the same");
        assert!(wifi_newest.inferred.is_empty());

        let cable_newest = place(&[WIFI, CABLE]);
        assert_eq!(cable_newest.attachments[&laptop], on_port);
        assert_eq!(cable_newest.elsewhere[&laptop], [on_wifi]);
        assert_eq!(cable_newest.attachment_points(&laptop).count(), 2);
    }

    #[test]
    fn a_device_on_a_switch_port_and_on_an_access_point_behind_that_switch_is_in_both_places() {
        // The laptop's cable on the hall switch's port 5, its Wi-Fi on the attic access point on the
        // hall switch's port 4: one box port.
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (ATTIC_AP, 4), (WIFI, 4), (CABLE, 5)], &[]);
        let readings: Readings = [(hall(), hall_reading), (attic(), attic_listing_the_laptop())].into_iter().collect();
        let wiring = online_in(
            &[(HALL_SWITCH, 3), (ATTIC_AP, 3), (CABLE, 3), (WIFI, 3)],
            &[CABLE, WIFI],
            &[device("1", &[CABLE, WIFI])],
            &[(hall(), HALL_SWITCH), (attic(), ATTIC_AP)],
            &[],
            &readings,
        );
        let laptop = DeviceId("1".into());

        assert_eq!(wiring.attachments[&laptop], attached(at(&attic(), None), Separation::Weak, Some(-60), &[WIFI]));
        assert_eq!(
            wiring.elsewhere[&laptop],
            [Attachment {
                link_speed_mbps: Some(1000),
                ..attached(at(&hall(), Some(5)), Separation::Weak, None, &[CABLE])
            }]
        );
        assert_eq!(item_port(&wiring, &hall(), 5).device, Some(laptop));
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn two_addresses_of_a_device_behind_one_port_are_one_place_and_never_an_inferred_switch() {
        let laptop = DeviceId("1".into());
        let devices = [device("1", &[CABLE, WIFI])];
        let on_a_port = online_in(&[(CABLE, 2), (WIFI, 2)], &[CABLE, WIFI], &devices, &[], &[], &Readings::new());
        let hall_reading = reading(8, &[(THE_APPLIANCE, 8), (WIFI, 5), (CABLE, 5)], &[]);
        let on_the_hall = online_in(
            &[(HALL_SWITCH, 3), (CABLE, 3), (WIFI, 3)],
            &[CABLE, WIFI],
            &devices,
            &[(hall(), HALL_SWITCH)],
            &[],
            &[(hall(), hall_reading)].into_iter().collect(),
        );

        assert_eq!(on_a_port.attachments[&laptop], attached(on_the_box(2), Separation::Strong, None, &[WIFI, CABLE]));
        assert!(on_a_port.elsewhere.is_empty());
        assert!(on_a_port.inferred.is_empty());
        assert_eq!(on_the_hall.attachments[&laptop].point, at(&hall(), Some(5)));
        assert_eq!(on_the_hall.attachments[&laptop].hardware_addresses, [WIFI, CABLE]);
        assert!(on_the_hall.elsewhere.is_empty());
        assert!(on_the_hall.inferred.is_empty(), "no shared port either");
        assert_eq!(item_port(&on_the_hall, &hall(), 5).device, Some(laptop));
    }

    #[test]
    fn a_device_whose_other_address_is_off_the_network_is_only_where_its_newest_is() {
        // A phone that changed its private address: the old one was last heard on port 2 and is gone.
        let devices = [device("1", &[TABLET, LAPTOP])];
        let wiring = online_in(&[(TABLET, 2), (LAPTOP, 3)], &[LAPTOP], &devices, &[], &[], &Readings::new());
        let old_online = online_in(&[(TABLET, 2), (LAPTOP, 3)], &[TABLET], &devices, &[], &[], &Readings::new());

        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, on_the_box(3));
        assert!(wiring.elsewhere.is_empty());
        assert_eq!(port(&wiring, 2).device, None);
        assert_eq!(old_online.attachments[&DeviceId("1".into())].point, on_the_box(2), "the one on the network now");
        assert!(old_online.elsewhere.is_empty());
    }

    #[test]
    fn two_devices_that_are_one_machine_stay_two_devices_each_in_its_place() {
        // The appliance has no proof that the Wi-Fi address is the laptop's (#287).
        let readings: Readings = [(attic(), attic_listing_the_laptop())].into_iter().collect();
        let wiring = online_in(
            &[(CABLE, 2), (ATTIC_AP, 3), (WIFI, 3)],
            &[CABLE, WIFI],
            &[device("1", &[CABLE]), device("2", &[WIFI])],
            &[(attic(), ATTIC_AP)],
            &[],
            &readings,
        );

        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, on_the_box(2));
        assert_eq!(wiring.attachments[&DeviceId("2".into())].point, at(&attic(), None));
        assert!(wiring.elsewhere.is_empty());
    }

    #[test]
    fn a_device_also_behind_one_in_the_black_hole_is_cut_off_there_only() {
        // The laptop's cable alone on the box's port 2, its Wi-Fi on the attic access point, in the
        // Black hole on port 3.
        let readings =
            Readings { items: [(attic(), attic_listing_the_laptop())].into_iter().collect(), ..Readings::default() };
        let wiring = online_in(
            &[(CABLE, 2), (ATTIC_AP, 3), (WIFI, 3)],
            &[CABLE, WIFI],
            &[device("1", &[CABLE, WIFI])],
            &[],
            &[(attic(), ATTIC_AP)],
            &readings,
        );

        assert_eq!(wiring.cut_off.ports, [3]);
        assert!(wiring.cut_off.addresses.contains(WIFI));
        assert!(!wiring.cut_off.addresses.contains(CABLE), "its cable gets through: {:?}", wiring.cut_off.addresses);
    }
}
