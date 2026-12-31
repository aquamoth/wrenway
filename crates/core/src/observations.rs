//! What the appliance only observes: the HAL's reports, as the store keeps them, or as the engine
//! keeps them in memory while one HAL is connected. None of it is part of the state model or of a
//! revision.

use std::collections::{BTreeMap, BTreeSet};

use wrenway_hal::{
    DroppedVlan, HeardAddress, HeldAddress, LldpNeighbour, MobileConnection, PortSpeed, UpstreamLease, VlanServer,
};

use crate::{
    mobile::Line,
    recovery::Hearing,
    state::{DeviceId, InfrastructureId, InfrastructureKind},
};

/// A device the HAL has reported, by the leases it got, or heard at a fixed address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenDevice {
    pub id: DeviceId,
    /// Every hardware address it has used, oldest first.
    pub hardware_addresses: Vec<String>,
    /// Its latest leased address, or for a device that never asked for one, the address it was
    /// heard it at.
    pub ip_address: Option<String>,
    /// The latest name it gave for itself.
    pub hostname: Option<String>,
    /// When the appliance first saw it, by the HAL's clock.
    pub first_seen: jiff::Timestamp,
    /// When the DHCP server first granted it an address since then, by the HAL's clock; `None` until
    /// it does. A device forgotten and heard again starts without.
    pub first_leased: Option<jiff::Timestamp>,
    /// When the appliance last saw it, by the HAL's clock.
    pub last_seen: jiff::Timestamp,
    /// How many times it was heard again once someone forgot it (#165): each time, it is a new device
    /// under the same id, and what was set for it before is a rollback's to bring back
    /// ([`crate::state::State::forgotten_devices`]). 0 for one never forgotten and heard again.
    pub generation: u32,
    /// What it sent that tells which operating system it likely runs (#224), and what to call it (#506),
    /// beside its hostname.
    pub told: Told,
}

/// What a device sent that tells which operating system it likely runs (#224), and what to call it, as
/// the store keeps it: what its DHCP client sent when it last asked, the browser someone last signed in
/// from on it, and the name it announced. Each is the latest the appliance heard; none is ever set by anyone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Told {
    /// Its DHCP client's vendor class (option 60).
    pub vendor_class: Option<String>,
    /// The options its DHCP client asked for (option 55), in its order; empty when none was heard.
    pub parameter_request_list: Vec<u8>,
    /// The User-Agent of the browser someone last signed in from on it.
    pub user_agent: Option<String>,
    /// The name it last announced for itself on the network (#506), which it is named after before the one
    /// it gave the DHCP server.
    pub announced_name: Option<String>,
    /// What it is, by what it announced (#506). It stays when what it announces later doesn't tell.
    pub announced_kind: Option<LikelyKind>,
}

/// What a device likely is, by the services it announces on the network (#506).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LikelyKind {
    Tv,
    Speaker,
    Printer,
}

impl LikelyKind {
    const ALL: [LikelyKind; 3] = [LikelyKind::Tv, LikelyKind::Speaker, LikelyKind::Printer];

    /// As the store keeps it.
    pub fn as_str(self) -> &'static str {
        match self {
            LikelyKind::Tv => "tv",
            LikelyKind::Speaker => "speaker",
            LikelyKind::Printer => "printer",
        }
    }

    pub fn parse(text: &str) -> Option<LikelyKind> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

impl From<wrenway_hal::AnnouncedKind> for LikelyKind {
    fn from(kind: wrenway_hal::AnnouncedKind) -> Self {
        match kind {
            wrenway_hal::AnnouncedKind::Tv => LikelyKind::Tv,
            wrenway_hal::AnnouncedKind::Speaker => LikelyKind::Speaker,
            wrenway_hal::AnnouncedKind::Printer => LikelyKind::Printer,
        }
    }
}

impl SeenDevice {
    /// The operating system it likely runs, from what it told and the name it gave for itself.
    pub fn likely_os(&self) -> Option<crate::likely_os::LikelyOs> {
        crate::likely_os::guess(&crate::likely_os::Evidence {
            vendor_class: self.told.vendor_class.as_deref(),
            parameter_request_list: &self.told.parameter_request_list,
            hostname: self.hostname.as_deref(),
            user_agent: self.told.user_agent.as_deref(),
        })
    }
}

/// A switch or an access point found, by its hardware address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenInfrastructure {
    pub id: InfrastructureId,
    /// What it answered it is, over SNMP.
    pub kind: InfrastructureKind,
    /// Its hardware address, lowercase.
    pub hardware_address: String,
    /// Where it was last found: where it answered over SNMP, or by its latest lease since, for one
    /// that asks for an address. None for one heard on a box port at no address (#207).
    pub ip_address: Option<String>,
    /// The latest name it gave for itself (`sysName`).
    pub name: Option<String>,
    /// Its make and model, as it last described itself (`sysDescr`).
    pub model: Option<String>,
    /// When it was first found, by the HAL's clock.
    pub first_seen: jiff::Timestamp,
    /// When it last answered, by the HAL's clock.
    pub last_seen: jiff::Timestamp,
    /// When it first asked the appliance's RADIUS server, by the HAL's clock: one that has does
    /// RADIUS. `None` while it never has.
    pub radius_asked: Option<jiff::Timestamp>,
    /// When a device first connected on it (a new lease, or it came online) while it was reported and
    /// had never asked the appliance's RADIUS server, by the HAL's clock: the evidence that it doesn't
    /// put devices on their group's VLAN (`no_group_vlan`). `None` while none has.
    pub connected_unasked: Option<jiff::Timestamp>,
    /// Whether the wiring ever had its way up from the box pass over an access point's Wi-Fi (#203):
    /// it is an extender, or behind one, which waits for the owner's trust whenever it was found
    /// ([`crate::derive::infrastructure_spec`]). Kept once set, so one recabled later still waits.
    pub over_wifi: bool,
    /// Whether it was found from Activate on (#487): then it waits for the owner's trust though a cable
    /// reaches it. One found during setup is trusted from the moment it is found.
    pub found_after_activate: bool,
    /// How many times it was heard or found again once someone forgot it, as
    /// [`SeenDevice::generation`] counts a device's.
    pub generation: u32,
}

impl SeenInfrastructure {
    /// Where it was last found, as an IPv4 address: none for one heard at no address (#207).
    pub fn address(&self) -> Option<std::net::Ipv4Addr> {
        self.ip_address.as_deref()?.parse().ok()
    }
}

impl SeenDevice {
    /// Whether the HAL sees the device on the network now: any of its hardware addresses is online.
    pub fn is_online(&self, online: &Online) -> bool {
        self.hardware_addresses.iter().any(|a| online.contains(a))
    }
}

/// The hardware addresses the HAL sees on the network now, lowercase: the devices that are online, and
/// the switches and access points that are reachable.
///
/// This is live state, like [`Ports`]: the engine keeps it in memory for as long as one HAL is
/// connected, never in the store, and the next HAL reports it afresh. While no HAL is connected it
/// is empty, since nothing is seen.
pub type Online = BTreeSet<String>;

/// The lease on each port of the appliance that has one, by port number: what each port sees
/// upstream, as the HAL reported it, with the HAL's times. A port with a lease is a candidate for
/// the WAN; one that isn't the WAN has another router on it, which hands out addresses there.
pub type PortLeases = BTreeMap<u32, UpstreamLease>;

/// The box's ports as the connected HAL sees them: which ports the box has, what each one sees
/// upstream, which ones the HAL has listened on long enough to tell, every hardware address it
/// heard on them, and what each runs at.
///
/// This is live state: the engine keeps it in memory for as long as one HAL is connected, never in
/// the store, and the next HAL names and reports it afresh. So the WAN check runs again after every
/// restart of the core or the HAL, and notices a cable that moved in the meantime.
/// Only where each hardware address was last heard, and the box's own, carry over to the next HAL
/// ([`Ports::heard_before`], [`Ports::box_address`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ports {
    /// Every port of the box, by the number printed on it, as the HAL named them at its handshake.
    pub all: Vec<u32>,
    /// The lease on each port that has one.
    pub leases: PortLeases,
    /// The ports the HAL has listened on, since their link last came up, for long enough to have
    /// heard any DHCP server there. On any other port nobody can tell yet whether another router is
    /// there.
    pub listened: BTreeSet<u32>,
    /// What the HAL has heard on the ports, with since when, as far as the core knows; `None` until
    /// the HAL first reports it, so a HAL that isn't listening admits nobody to the recovery
    /// ([`crate::recovery`]).
    pub hearing: Option<Hearing>,
    /// What each port runs at, and what it and the far end advertise, as the HAL last reported it;
    /// a port it hasn't reported has no entry.
    pub speeds: BTreeMap<u32, PortSpeed>,
    /// The tagged frames the box drops on its served ports, since the port doesn't carry their VLAN
    /// (#192), as the HAL last reported them.
    pub dropped: Vec<DroppedVlan>,
    /// The neighbours the HAL hears LLDP from on the box's ports (#207), as it last reported them.
    pub lldp: Vec<LldpNeighbour>,
    /// Each hardware address online, lowercase, with the VLAN it answers the box on, as the HAL last
    /// reported it (#199): none on the LAN untagged. One offline has no entry.
    pub answers_on: BTreeMap<String, Option<u16>>,
    /// Where each hardware address was last heard before this HAL first reported its hearing,
    /// lowercase: where this HAL said it heard it as the core connected (`Hal::heard_now`), and for
    /// those it didn't name, where the HALs connected before it since the core started last heard
    /// them. The wiring keeps each there until this HAL reports it ([`Ports::heard`]). So a core that
    /// starts again hands its first networks area with each switch where the HAL heard it, and a HAL
    /// that starts again, having heard nobody yet, moves nobody: a port keeps the switch behind it,
    /// and so its trunk, across either's restart (#204).
    pub heard_before: Vec<HeardAddress>,
    /// The box's own hardware address on the LAN, lowercase, as a HAL last told it: kept across a
    /// HAL's restart, as [`Ports::heard_before`] is. A switch's uplink is the port that learned it
    /// (#443).
    pub box_address: Option<String>,
    /// The addresses the appliance holds on the LAN side in another DHCP server's range (#318), as
    /// the HAL last reported them: before Activate, while that server hands out addresses on a
    /// LAN port, and after it is silenced until the lease there ends.
    pub held: Vec<HeldAddress>,
    /// The DHCP servers the HAL hears tagged, on a VLAN the DHCP area has it listen on, on a served
    /// port (#319), as it last reported them.
    pub vlan_servers: Vec<VlanServer>,
    /// The phones plugged into the box (#507), as the HAL last reported them.
    pub phones: Vec<MobileConnection>,
    /// The lease on each phone that shares its internet, by its number.
    pub phone_leases: PortLeases,
    /// Which of the internet cable and the phones the home's internet goes over ([`crate::mobile`]).
    pub line: Line,
}

impl Ports {
    /// Every hardware address heard, lowercase, each with the port it was last heard on: where the
    /// HALs before this one last heard those it hasn't heard yet ([`Ports::heard_before`]), then what
    /// it heard. The wiring goes by it; the recovery counts only what this HAL heard.
    pub fn heard(&self) -> Vec<HeardAddress> {
        let now = self.hearing.as_ref().map(|h| h.addresses.as_slice()).unwrap_or_default();
        heard_over(&self.heard_before, now)
    }

    /// The phone the home's internet goes over now, when it does.
    pub fn phone_in_use(&self) -> Option<&MobileConnection> {
        self.phones.iter().find(|phone| Some(phone.number) == self.line.phone)
    }

    /// What the ports and the phones see upstream together: the subnets that are taken there.
    pub fn all_leases(&self) -> PortLeases {
        self.leases.iter().chain(&self.phone_leases).map(|(number, lease)| (*number, lease.clone())).collect()
    }

    /// Every hardware address heard on a box port now by its LLDP or by tagged frames the box drops,
    /// lowercase (#207): on the network, though it may answer at no address.
    pub fn heard_on_ports(&self) -> BTreeSet<String> {
        let lldp = self.lldp.iter().map(crate::lldp::identity);
        let dropped = self.dropped.iter().map(|d| d.hardware_address.to_ascii_lowercase());
        lldp.chain(dropped).collect()
    }
}

/// Every hardware address heard, each with the port it was last heard on: where `now` heard it, and
/// for those it didn't, where `before` did. Those only `before` heard come first.
pub fn heard_over(before: &[HeardAddress], now: &[HeardAddress]) -> Vec<HeardAddress> {
    let before = before.iter().filter(|a| !now.iter().any(|n| n.hardware_address == a.hardware_address));
    before.chain(now).cloned().collect()
}

/// How the appliance's latest check of each switch and access point went, by its id: passed, or
/// failed with why (#194). One it hasn't checked since the core started has no entry.
///
/// This is live state, like [`Online`]: what the appliance read just now, kept in memory, never in
/// the store. A check confirms the hand setup of an item the owner trusted; trust stays (that is in
/// the state document), and after a restart the item is simply not checked yet.
pub type Checks = BTreeMap<InfrastructureId, Result<(), crate::resources::CheckFailure>>;

/// What the appliance keeps in memory of the switches and access points' wiring: the latest reading
/// over SNMP of each one that answered, reported or not trusted yet, by its id: its ports, LLDP
/// neighbours and forwarding table ([`crate::readings`]), which the wiring is worked out from; and
/// for each one in the Black hole, the link that last reached it (#180).
///
/// This is live state, like [`Checks`]: what the appliance read lately, kept in memory, and read
/// afresh every few minutes; only the links held are kept in the store too. One that stops answering keeps its last reading for as
/// long as it is known, as the box keeps what it heard; one forgotten has none. One in the Black hole
/// isn't read: it keeps the reading it had when it went in, and the link the wiring last had to it,
/// so that it and what is behind it stay where they were (#180) when the switch it hangs off stops
/// telling of it, as when the owner disables the port to it. An adopted one keeps the link the wiring
/// last had to it too, which places it while it is offline (#260), so its port keeps its role while
/// it is unplugged. A core that starts again has no reading, but the links held: kept in the store
/// (#259), so that a restart while one is unplugged doesn't undo its port.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Readings {
    /// The latest reading of each, by its id.
    pub items: BTreeMap<InfrastructureId, crate::readings::ItemReading>,
    /// The link that last reached each one in the Black hole, and each adopted one, by its id.
    pub held: BTreeMap<InfrastructureId, crate::wiring::Link>,
    /// Each one's byte counters as last read, and each port's traffic rate since the reading
    /// before (#340), by its id.
    pub traffic: BTreeMap<InfrastructureId, crate::traffic::Traffic>,
}

impl Readings {
    pub fn new() -> Readings {
        Readings::default()
    }

    /// The latest reading of `id`.
    pub fn get(&self, id: &InfrastructureId) -> Option<&crate::readings::ItemReading> {
        self.items.get(id)
    }

    /// Port `port` of `id`'s traffic rate, where it can be told (#340).
    pub fn rate(&self, id: &InfrastructureId, port: u32) -> Option<crate::traffic::Rate> {
        self.traffic.get(id)?.rate(port)
    }

    /// Notes the counters `id` told, read when it says, with its ports, for their rates (#340);
    /// `None` when it told nothing this time, which tells no rate until two readings again. Answers
    /// what its ports carried since the reading before, for their history (#386).
    pub fn note_traffic(
        &mut self,
        id: &InfrastructureId,
        counted: Option<(tokio::time::Instant, &BTreeMap<u32, wrenway_adoption::Octets>, &[crate::readings::ReadPort])>,
    ) -> Option<crate::traffic::Carried> {
        use crate::traffic::Traffic;
        let Some((at, octets, ports)) = counted else {
            self.traffic.remove(id);
            return None;
        };
        let speed = |port: u32| ports.iter().find(|p| p.port == port).and_then(|p| p.speed_mbps);
        let (next, carried) = match self.traffic.get(id) {
            Some(before) => {
                let next = before.then(at, octets.clone(), speed);
                // One read too soon after the last is left out.
                let carried = (next.at() != before.at()).then(|| next.carried()).flatten();
                (next, carried)
            }
            None => (Traffic::first(at, octets.clone()), None),
        };
        self.traffic.insert(id.clone(), next);
        carried
    }
}

impl FromIterator<(InfrastructureId, crate::readings::ItemReading)> for Readings {
    fn from_iter<T: IntoIterator<Item = (InfrastructureId, crate::readings::ItemReading)>>(iter: T) -> Readings {
        Readings { items: iter.into_iter().collect(), ..Readings::default() }
    }
}
