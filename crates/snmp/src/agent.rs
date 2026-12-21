//! The agent: answers `GET`, `GETNEXT` and `SET` from a table of values, as a switch's or an access
//! point's SNMP agent does, for the communities it is set up with. For the hardware simulator and
//! tests; never in the core.

use std::{
    collections::BTreeMap,
    ops::Bound,
    sync::{Arc, RwLock},
};

use rasn::types::Integer;
use rasn_snmp::v2::{Pdu, Pdus, Response, VarBind, VarBindValue};
use tokio::net::UdpSocket;

use crate::{
    Answer, Oid, PUBLIC, Value, answer_of, message, mib, object_identifier,
    switch_config::{Quirks, SwitchConfig, Writable},
    syntax,
};

/// An agent and the values it holds, and the communities it answers. A clone is the same agent:
/// [`Agent::replace`] or [`Agent::communities`] on either changes what both answer, as a switch's
/// tables change while it runs, and as its owner sets it up.
///
/// Given a switch configuration ([`Agent::switch_config`]), it answers the static VLANs, PVIDs and
/// `ifAdminStatus` from it and takes writes to them, with the quirks of a real switch's agent; a
/// [`Hook`] takes over the writes of one value, as a GS1900's save and restart.
#[derive(Clone)]
pub struct Agent {
    values: Arc<RwLock<BTreeMap<Oid, Value>>>,
    communities: Arc<RwLock<BTreeMap<Vec<u8>, Access>>>,
    config: Arc<std::sync::Mutex<Option<Writable>>>,
    /// The values under these stay as they are when [`Agent::replace`] replaces the rest.
    keep: Arc<RwLock<Vec<Oid>>>,
    hooks: Arc<RwLock<BTreeMap<Oid, Hook>>>,
    /// Whether it answers SNMP-COMMUNITY-MIB's `snmpCommunityName`, from its communities.
    community_table: Arc<std::sync::atomic::AtomicBool>,
    /// Each interface's byte counters, once it counts them ([`Agent::counts_octets`], #340).
    octets: Arc<std::sync::Mutex<Option<Octets>>>,
}

/// The byte counters an agent serves: IF-MIB's 32-bit ones, and the 64-bit ones too where
/// `high_capacity`, of every interface, each rising at the rate set for it.
#[derive(Debug, Default)]
struct Octets {
    high_capacity: bool,
    counts: BTreeMap<u32, Count>,
}

/// One interface's byte counters: what they were at `since`, and how fast each rises, in bits per
/// second; received first, then sent.
#[derive(Debug, Clone, Copy)]
struct Count {
    since: tokio::time::Instant,
    at: [u64; 2],
    bps: [u64; 2],
}

impl Count {
    fn new() -> Count {
        Count { since: tokio::time::Instant::now(), at: [0, 0], bps: [0, 0] }
    }

    /// What each counter is now.
    fn now(&self) -> [u64; 2] {
        let nanos = self.since.elapsed().as_nanos();
        let grown = |at: u64, bps: u64| {
            let grown = u128::from(bps) * nanos / 8_000_000_000;
            at.wrapping_add(u64::try_from(grown).unwrap_or(u64::MAX))
        };
        [grown(self.at[0], self.bps[0]), grown(self.at[1], self.bps[1])]
    }
}

/// What a write of one value does instead of setting it: `Err` with an error-status refuses it.
pub type Hook = Arc<dyn Fn(&Value) -> Result<(), u32> + Send + Sync>;

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent").field("values", &self.values.read().map(|v| v.len()).ok()).finish_non_exhaustive()
    }
}

/// What a community may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read: `GET` and `GETNEXT`. A `SET` is refused with `noAccess`, as a read-only community's is.
    ReadOnly,
    /// Read and write: a `SET` of a value it holds, of the same kind, changes it.
    ReadWrite,
}

impl Default for Agent {
    /// An agent with no values, answering [`PUBLIC`] read-write, as many switches come.
    fn default() -> Self {
        Agent::new([])
    }
}

/// What an agent answers as, by what it says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It bridges frames (`sysServices` 2), over Ethernet.
    Switch,
    /// It bridges frames, and one of its interfaces is a Wi-Fi radio (`ifType` 71).
    AccessPoint,
    /// It doesn't bridge (`sysServices` 72: layers 4 and 7), as a printer or a NAS.
    Printer,
}

impl Kind {
    /// How it is written: `switch`, `access_point` or `printer`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Switch => "switch",
            Kind::AccessPoint => "access_point",
            Kind::Printer => "printer",
        }
    }

    /// The kind written `name`.
    pub fn named(name: &str) -> Option<Kind> {
        [Kind::Switch, Kind::AccessPoint, Kind::Printer].into_iter().find(|k| k.name() == name)
    }
}

/// One port of a switch or an access point, as its agent tells of it: what it runs at, who is behind
/// it, and the LLDP neighbour it hears there. Ports are numbered from 1, in order; each is a bridge
/// port and an interface of the same number.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Port {
    /// The speed its link runs at, in Mbit/s; `None` while it has no link (`ifOperStatus` down).
    pub speed_mbps: Option<u32>,
    /// Whether it is a Wi-Fi radio (an access point's), rather than an Ethernet port.
    pub wifi: bool,
    /// The hardware addresses it learned there, which its forwarding table lists.
    pub learned: Vec<[u8; 6]>,
    /// The LLDP neighbour it hears there.
    pub neighbour: Option<Neighbour>,
    /// A radio's Wi-Fi clients, each with the signal it hears them at in dBm, which its registration
    /// table lists as RouterOS's does (MIKROTIK-MIB's `mtxrWlRtabTable`).
    pub stations: Vec<([u8; 6], i32)>,
    /// The speeds it advertises while it negotiates its link, in Mbit/s, which MAU-MIB's
    /// `ifMauAutoNegTable` tells (`ifMauAutoNegCapAdvertisedBits`); empty: it answers no MAU-MIB for
    /// the port, as many switches don't.
    pub advertised_mbps: Vec<u32>,
    /// The speeds the far end advertised, as the port heard while negotiating
    /// (`ifMauAutoNegCapReceivedBits`).
    pub partner_mbps: Vec<u32>,
    /// What it is set to carry, which Q-BRIDGE-MIB tells (`dot1qPvid`, `dot1qVlanStaticTable`);
    /// `None` on every port: it doesn't tell its VLAN settings.
    pub vlans: Option<Vlans>,
}

/// A port's VLAN settings, as Q-BRIDGE-MIB tells of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vlans {
    /// The VLAN an untagged frame that arrives on it is put in (`dot1qPvid`).
    pub pvid: u16,
    /// The VLANs it sends tagged.
    pub tagged: Vec<u16>,
    /// The VLANs it sends untagged.
    pub untagged: Vec<u16>,
}

impl Default for Vlans {
    /// A port as switches come: on VLAN 1, untagged, and nothing else.
    fn default() -> Self {
        Vlans { pvid: 1, tagged: Vec::new(), untagged: vec![1] }
    }
}

/// An LLDP neighbour, as a switch's `lldpRemTable` tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    /// Its chassis id: its hardware address.
    pub chassis: [u8; 6],
    /// Its own port the neighbour sends from, by number (`local` port id).
    pub port: u32,
    /// The name it gives for itself.
    pub name: String,
}

impl Agent {
    /// An agent that holds `values`, answering [`PUBLIC`] read-write, as many switches come.
    pub fn new(values: impl IntoIterator<Item = (Oid, Value)>) -> Agent {
        let communities = BTreeMap::from([(PUBLIC.as_bytes().to_vec(), Access::ReadWrite)]);
        Agent {
            values: Arc::new(RwLock::new(values.into_iter().collect())),
            communities: Arc::new(RwLock::new(communities)),
            config: Arc::default(),
            keep: Arc::default(),
            hooks: Arc::default(),
            community_table: Arc::default(),
            octets: Arc::default(),
        }
    }

    /// From now on it serves each interface's byte counters (#340), from 0, each rising at the rate
    /// [`Agent::traffic`] sets (none until then): IF-MIB's `ifInOctets` and `ifOutOctets`
    /// (`Counter32`, wrapping), and where `high_capacity` its `ifHCInOctets` and `ifHCOutOctets` too
    /// (`Counter64`), as a GS1900 does; a GS108T serves the 32-bit ones alone.
    pub fn counts_octets(&self, high_capacity: bool) {
        let mut octets = self.octets.lock().unwrap_or_else(|p| p.into_inner());
        octets.get_or_insert_with(Octets::default).high_capacity = high_capacity;
    }

    /// Interface `interface` receives `in_bps` and sends `out_bps` bits per second from now on: its
    /// byte counters rise by as much, once it counts them ([`Agent::counts_octets`]).
    pub fn traffic(&self, interface: u32, in_bps: u64, out_bps: u64) {
        let mut octets = self.octets.lock().unwrap_or_else(|p| p.into_inner());
        let Some(octets) = octets.as_mut() else { return };
        let count = octets.counts.entry(interface).or_insert_with(Count::new);
        *count = Count { since: tokio::time::Instant::now(), at: count.now(), bps: [in_bps, out_bps] };
    }

    /// Interface `interface`'s byte counters are `received` and `sent` now, as after a restart (0)
    /// or a jump; they rise at the rate they did.
    pub fn set_octets(&self, interface: u32, received: u64, sent: u64) {
        let mut octets = self.octets.lock().unwrap_or_else(|p| p.into_inner());
        let Some(octets) = octets.as_mut() else { return };
        let count = octets.counts.entry(interface).or_insert_with(Count::new);
        *count = Count { since: tokio::time::Instant::now(), at: [received, sent], bps: count.bps };
    }

    /// Every byte counter starts again from 0, as when the switch restarts; each rises at the rate it
    /// did.
    pub fn restart_octets(&self) {
        let mut octets = self.octets.lock().unwrap_or_else(|p| p.into_inner());
        let Some(octets) = octets.as_mut() else { return };
        for count in octets.counts.values_mut() {
            *count = Count { since: tokio::time::Instant::now(), at: [0, 0], bps: count.bps };
        }
    }

    /// The rate interface `interface` receives and sends at, in bits per second.
    pub fn traffic_of(&self, interface: u32) -> (u64, u64) {
        let octets = self.octets.lock().unwrap_or_else(|p| p.into_inner());
        let bps = octets.as_ref().and_then(|o| o.counts.get(&interface)).map_or([0, 0], |c| c.bps);
        (bps[0], bps[1])
    }

    /// Each interface's byte counters as they are now, for every interface it lists (`ifType`).
    fn octets_now(&self, values: &BTreeMap<Oid, Value>) -> Vec<(Oid, Value)> {
        let mut octets = self.octets.lock().unwrap_or_else(|p| p.into_inner());
        let Some(octets) = octets.as_mut() else { return Vec::new() };
        let column = Oid::new(mib::IF_TYPE);
        let interfaces: Vec<u32> = values
            .range(column.clone()..)
            .take_while(|(oid, _)| column.contains(oid))
            .filter_map(|(oid, _)| match oid.0[column.0.len()..] {
                [n] => Some(n),
                _ => None,
            })
            .collect();
        let mut served = Vec::new();
        for n in interfaces {
            let [received, sent] = octets.counts.entry(n).or_insert_with(Count::new).now();
            // A Counter32 is the low 32 bits: it wraps.
            let low = |n: u64| Value::Counter32(n as u32);
            served.push((row(mib::IF_IN_OCTETS, &[n]), low(received)));
            served.push((row(mib::IF_OUT_OCTETS, &[n]), low(sent)));
            if octets.high_capacity {
                served.push((row(mib::IF_HC_IN_OCTETS, &[n]), Value::Counter64(received)));
                served.push((row(mib::IF_HC_OUT_OCTETS, &[n]), Value::Counter64(sent)));
            }
        }
        served
    }

    /// From now on it answers its static VLANs, PVIDs and `ifAdminStatus` from `config`, and takes
    /// writes to them as `quirks` say; `None` takes it back to its table of values.
    pub fn switch_config(&self, config: Option<SwitchConfig>, quirks: Quirks) {
        *self.config.lock().unwrap_or_else(|p| p.into_inner()) =
            config.map(|config| Writable { config, quirks, pending: Vec::new() });
    }

    /// Its switch configuration as its tables show it now, writes not applied yet left out.
    pub fn config(&self) -> Option<SwitchConfig> {
        let mut config = self.config.lock().unwrap_or_else(|p| p.into_inner());
        config.as_mut().map(|w| {
            w.settle();
            w.config.clone()
        })
    }

    /// Its switch configuration becomes `config`, and the writes not applied yet are dropped, as a
    /// switch that restarts on its saved configuration.
    pub fn restore_config(&self, config: SwitchConfig) {
        if let Some(w) = self.config.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            w.config = config;
            w.pending.clear();
        }
    }

    /// The values under `oid` stay as they are, set or written, when [`Agent::replace`] replaces the
    /// rest.
    pub fn keep(&self, oid: Oid) {
        self.keep.write().unwrap_or_else(|p| p.into_inner()).push(oid);
    }

    /// Sets the value at `oid`, as the switch itself changes it.
    pub fn set_value(&self, oid: Oid, value: Value) {
        self.values.write().unwrap_or_else(|p| p.into_inner()).insert(oid, value);
    }

    /// A write of `oid`, or of any value under it, runs `hook` instead of setting it; `None` takes
    /// the hook away.
    pub fn on_write(&self, oid: Oid, hook: Option<Hook>) {
        let mut hooks = self.hooks.write().unwrap_or_else(|p| p.into_inner());
        match hook {
            Some(hook) => hooks.insert(oid, hook),
            None => hooks.remove(&oid),
        };
    }

    /// Whether it answers SNMP-COMMUNITY-MIB's `snmpCommunityName` from its communities, to any of
    /// them, as a GS1900 does to `public`.
    pub fn community_table(&self, answers: bool) {
        self.community_table.store(answers, std::sync::atomic::Ordering::Relaxed);
    }

    /// The communities it answers, and how.
    pub fn answers(&self) -> Vec<(String, Access)> {
        let communities = self.communities.read().unwrap_or_else(|p| p.into_inner());
        communities.iter().map(|(c, a)| (String::from_utf8_lossy(c).into_owned(), *a)).collect()
    }

    /// Every value it answers now: its table, with its switch configuration's and its communities' in
    /// place of the table's where it has them.
    fn view(&self) -> BTreeMap<Oid, Value> {
        let mut values = self.values.read().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(config) = self.config() {
            values.retain(|oid, _| !SwitchConfig::holds(oid));
            values.extend(config.values());
        }
        if self.community_table.load(std::sync::atomic::Ordering::Relaxed) {
            for (community, _) in self.answers() {
                // INDEX { IMPLIED snmpCommunityIndex }: the index is the name's octets.
                let index: Vec<u32> = community.bytes().map(u32::from).collect();
                values.insert(Oid::new(mib::SNMP_COMMUNITY_NAME).child(&index), Value::text(&community));
            }
        }
        let octets = self.octets_now(&values);
        values.extend(octets);
        values
    }

    /// From now on, it answers `communities`, each as it may, and no other: as its owner sets it
    /// up by hand.
    pub fn communities<'a>(&self, communities: impl IntoIterator<Item = (&'a str, Access)>) {
        let communities = communities.into_iter().map(|(c, access)| (c.as_bytes().to_vec(), access)).collect();
        *self.communities.write().unwrap_or_else(|p| p.into_inner()) = communities;
    }

    /// The value it holds at `oid`, as a `SET` may have left it.
    pub fn value(&self, oid: &Oid) -> Option<Value> {
        self.values.read().unwrap_or_else(|p| p.into_inner()).get(oid).cloned()
    }

    /// An agent that answers as a `kind` of `model` named `name`, with the hardware address
    /// `hardware_address`, does: the system group (`sysDescr`, `sysName`, `sysServices`) and the
    /// interface table (`ifType`, `ifPhysAddress`).
    pub fn answering_as(kind: Kind, hardware_address: [u8; 6], name: &str, model: &str) -> Agent {
        let ports = match kind {
            Kind::AccessPoint => vec![Port::default(), Port { wifi: true, ..Port::default() }],
            _ => vec![Port::default()],
        };
        Agent::new(system(kind, name, model).into_iter().chain(interfaces(hardware_address, &ports)))
    }

    /// An agent that answers as [`Agent::answering_as`] does, with `ports` as its ports: besides the
    /// system group and the interface table (with each port's `ifOperStatus` and `ifHighSpeed`), the
    /// bridge's ports (`dot1dBasePortIfIndex`), its forwarding table as a VLAN-aware switch keeps it
    /// (Q-BRIDGE-MIB's `dot1qTpFdbTable`, in forwarding database 1: its own address, and every address
    /// each port learned), its LLDP neighbours (`lldpRemTable`), and each radio's Wi-Fi clients with
    /// their signal, as RouterOS lists them (`mtxrWlRtabTable`), and what each port that
    /// advertises speeds and the far end advertised while negotiating (MAU-MIB's `ifMauAutoNegTable`).
    /// Where its ports tell their VLAN settings, it answers Q-BRIDGE-MIB's `dot1qPvid` and
    /// `dot1qVlanStaticTable` too.
    pub fn wired(kind: Kind, hardware_address: [u8; 6], name: &str, model: &str, ports: &[Port]) -> Agent {
        Agent::new(system(kind, name, model).into_iter().chain(wiring(hardware_address, ports)))
    }

    /// From now on, it answers with the values `other` holds; its communities stay as they are.
    pub fn replace(&self, other: &Agent) {
        let mut values = other.values.read().unwrap_or_else(|p| p.into_inner()).clone();
        let keep = self.keep.read().unwrap_or_else(|p| p.into_inner()).clone();
        let mut mine = self.values.write().unwrap_or_else(|p| p.into_inner());
        values.retain(|oid, _| !keep.iter().any(|k| k.contains(oid)));
        values.extend(
            mine.iter().filter(|(oid, _)| keep.iter().any(|k| k.contains(oid))).map(|(o, v)| (o.clone(), v.clone())),
        );
        *mine = values;
    }

    /// Answers every request that arrives on `socket`, for as long as the socket is open.
    pub async fn serve(self, socket: UdpSocket) {
        let mut buffer = vec![0; 65_535];
        loop {
            let Ok((n, from)) = socket.recv_from(&mut buffer).await else { continue };
            if let Some(answer) = self.answer(&buffer[..n]) {
                let _ = socket.send_to(&answer, from).await;
            }
        }
    }

    /// The answer to one request, as it goes on the wire; `None` for anything it doesn't answer, as
    /// an agent drops a request with a community it hasn't without a word.
    pub fn answer(&self, request: &[u8]) -> Option<Vec<u8>> {
        let request = rasn::ber::decode::<rasn_snmp::v2c::Message<Pdus>>(request).ok()?;
        if request.version != Integer::from(1) {
            return None;
        }
        let community = request.community.to_vec();
        let access = *self.communities.read().unwrap_or_else(|p| p.into_inner()).get(&community)?;
        let pdu = match request.data {
            Pdus::GetRequest(get) => self.read(get.0, false),
            Pdus::GetNextRequest(get_next) => self.read(get_next.0, true),
            Pdus::SetRequest(set) => self.write(set.0, access),
            _ => return None,
        };
        rasn::ber::encode(&message(&community, Pdus::Response(Response(pdu)))).ok()
    }

    /// The answer to a `GET`, or with `next` a `GETNEXT`.
    fn read(&self, pdu: Pdu, next: bool) -> Pdu {
        let values = self.view();
        let variable_bindings = pdu
            .variable_bindings
            .into_iter()
            .map(|bind| {
                let asked = Oid(bind.name.to_vec());
                match (next, find(&values, &asked, next)) {
                    (_, Some((name, value))) => VarBind { name: object_identifier(name), value: syntax(value) },
                    (false, None) => VarBind { name: bind.name, value: VarBindValue::NoSuchObject },
                    (true, None) => VarBind { name: bind.name, value: VarBindValue::EndOfMibView },
                }
            })
            .collect();
        Pdu { error_status: Pdu::ERROR_STATUS_NO_ERROR, error_index: 0, variable_bindings, ..pdu }
    }

    /// The answer to a `SET` with a community that may do `access`: refused with `noAccess` for a
    /// read-only one, `notWritable` for a value it doesn't hold and `wrongType` for one of another
    /// kind; else every value is set, all or none, and answered as it now is.
    fn write(&self, pdu: Pdu, access: Access) -> Pdu {
        let refused = |status: u32, at: usize| Pdu {
            error_status: status,
            error_index: u32::try_from(at + 1).unwrap_or(u32::MAX),
            ..pdu.clone()
        };
        if access == Access::ReadOnly {
            return refused(Pdu::ERROR_STATUS_NO_ACCESS, 0);
        }
        let mut binds = Vec::new();
        for (at, bind) in pdu.variable_bindings.iter().enumerate() {
            let Answer::Value(oid, value) = answer_of(bind.clone()) else {
                return refused(Pdu::ERROR_STATUS_WRONG_TYPE, at);
            };
            binds.push((at, oid, value));
        }
        // A hook takes over its value's write.
        let hooks = self.hooks.read().unwrap_or_else(|p| p.into_inner()).clone();
        let hooked = binds.iter().find_map(|(at, oid, value)| {
            hooks.iter().find(|(under, _)| under.contains(oid)).map(|(_, hook)| (at, value, hook))
        });
        if let Some((at, value, hook)) = hooked {
            return match hook(value) {
                Ok(()) => Pdu { error_status: Pdu::ERROR_STATUS_NO_ERROR, error_index: 0, ..pdu },
                Err(status) => refused(status, *at),
            };
        }
        // The switch configuration's values, as its quirks say.
        {
            let mut config = self.config.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(writable) = config.as_mut()
                && binds.iter().any(|(_, oid, _)| SwitchConfig::holds(oid))
            {
                if let Some((at, ..)) = binds.iter().find(|(_, oid, _)| !SwitchConfig::holds(oid)) {
                    return refused(Pdu::ERROR_STATUS_NOT_WRITABLE, *at);
                }
                return match writable.write(&binds) {
                    Ok(()) => Pdu { error_status: Pdu::ERROR_STATUS_NO_ERROR, error_index: 0, ..pdu },
                    Err((status, at)) => refused(status, at),
                };
            }
        }
        let mut values = self.values.write().unwrap_or_else(|p| p.into_inner());
        let mut set = Vec::new();
        for (at, oid, value) in binds {
            match values.get(&oid) {
                None => return refused(Pdu::ERROR_STATUS_NOT_WRITABLE, at),
                Some(held) if std::mem::discriminant(held) != std::mem::discriminant(&value) => {
                    return refused(Pdu::ERROR_STATUS_WRONG_TYPE, at);
                }
                Some(_) => set.push((oid, value)),
            }
        }
        values.extend(set);
        Pdu { error_status: Pdu::ERROR_STATUS_NO_ERROR, error_index: 0, ..pdu }
    }
}

/// The value at `oid`, or with `next` the first one after it.
fn find<'a>(values: &'a BTreeMap<Oid, Value>, oid: &Oid, next: bool) -> Option<(&'a Oid, &'a Value)> {
    match next {
        false => values.get_key_value(oid),
        true => values.range((Bound::Excluded(oid), Bound::Unbounded)).next(),
    }
}

/// The system group of a `kind` of `model` named `name`, with no location set.
fn system(kind: Kind, name: &str, model: &str) -> Vec<(Oid, Value)> {
    let services = if kind == Kind::Printer { mib::END_TO_END } else { mib::BRIDGES };
    vec![
        (Oid::new(mib::SYS_DESCR), Value::text(model)),
        (Oid::new(mib::SYS_NAME), Value::text(name)),
        (Oid::new(mib::SYS_LOCATION), Value::text("")),
        (Oid::new(mib::SYS_SERVICES), Value::Integer(services)),
    ]
}

fn row(column: &[u32], index: &[u32]) -> Oid {
    Oid::new(column).child(index)
}

/// The interface table's type and hardware address of each port: interface N is port N.
fn interfaces(hardware_address: [u8; 6], ports: &[Port]) -> Vec<(Oid, Value)> {
    let mut values = Vec::new();
    for (n, port) in (1..).zip(ports) {
        let kind = if port.wifi { mib::WIFI } else { mib::ETHERNET };
        values.push((row(mib::IF_TYPE, &[n]), Value::Integer(kind)));
        values.push((row(mib::IF_PHYS_ADDRESS, &[n]), Value::Bytes(hardware_address.to_vec())));
    }
    values
}

/// What a switch or an access point with `ports` tells of its wiring (see [`Agent::wired`]).
fn wiring(hardware_address: [u8; 6], ports: &[Port]) -> Vec<(Oid, Value)> {
    let mut values = interfaces(hardware_address, ports);
    let mac = |address: &[u8; 6]| address.iter().map(|b| u32::from(*b)).collect::<Vec<_>>();
    let in_fdb = |address: &[u8; 6]| [&[1][..], &mac(address)].concat();
    values.push((row(mib::DOT1Q_TP_FDB_PORT, &in_fdb(&hardware_address)), Value::Integer(0)));
    values.push((row(mib::DOT1Q_TP_FDB_STATUS, &in_fdb(&hardware_address)), Value::Integer(mib::SELF)));
    for (n, port) in (1..).zip(ports) {
        let up = if port.speed_mbps.is_some() { mib::UP } else { mib::DOWN };
        values.push((row(mib::IF_OPER_STATUS, &[n]), Value::Integer(up)));
        values.push((row(mib::IF_HIGH_SPEED, &[n]), Value::Gauge(port.speed_mbps.unwrap_or(0))));
        values.push((row(mib::DOT1D_BASE_PORT_IF_INDEX, &[n]), Value::Integer(i64::from(n))));
        for address in &port.learned {
            values.push((row(mib::DOT1Q_TP_FDB_PORT, &in_fdb(address)), Value::Integer(i64::from(n))));
            values.push((row(mib::DOT1Q_TP_FDB_STATUS, &in_fdb(address)), Value::Integer(mib::LEARNED)));
        }
        if let Some(neighbour) = &port.neighbour {
            // lldpRemTimeMark 0, lldpRemLocalPortNum N, lldpRemIndex 1.
            let at = [0, n, 1];
            values.push((row(mib::LLDP_REM_CHASSIS_ID_SUBTYPE, &at), Value::Integer(mib::CHASSIS_MAC)));
            values.push((row(mib::LLDP_REM_CHASSIS_ID, &at), Value::Bytes(neighbour.chassis.to_vec())));
            values.push((row(mib::LLDP_REM_PORT_ID_SUBTYPE, &at), Value::Integer(mib::PORT_LOCAL)));
            values.push((row(mib::LLDP_REM_PORT_ID, &at), Value::text(&neighbour.port.to_string())));
            values.push((row(mib::LLDP_REM_SYS_NAME, &at), Value::text(&neighbour.name)));
        }
        for (address, signal) in &port.stations {
            // mtxrWlRtabAddr, then mtxrWlRtabIface: the radio's interface, N.
            let at = [&mac(address)[..], &[n]].concat();
            values.push((row(mib::MTXR_WL_RTAB_STRENGTH, &at), Value::Integer(i64::from(*signal))));
        }
        if !port.advertised_mbps.is_empty() {
            // ifMauIfIndex N, ifMauIndex 1.
            let at = [n, 1];
            let bits = |speeds: &[u32]| Value::Bytes(mib::auto_neg_bits(speeds));
            values.push((row(mib::IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS, &at), bits(&port.advertised_mbps)));
            values.push((row(mib::IF_MAU_AUTO_NEG_CAP_RECEIVED_BITS, &at), bits(&port.partner_mbps)));
        }
    }
    values.extend(vlans(ports));
    values
}

/// Q-BRIDGE-MIB's VLAN settings of `ports`, those that tell them: each one's `dot1qPvid`, and for
/// each VLAN on any of them, the ports that send it (`dot1qVlanStaticEgressPorts`) and those that send
/// it untagged (`dot1qVlanStaticUntaggedPorts`), as port lists.
fn vlans(ports: &[Port]) -> Vec<(Oid, Value)> {
    let mut values = Vec::new();
    // Each VLAN with the ports that send it, and whether untagged.
    let mut sent: BTreeMap<u16, Vec<(u32, bool)>> = BTreeMap::new();
    for (n, port) in (1..).zip(ports) {
        let Some(vlans) = &port.vlans else { continue };
        values.push((row(mib::DOT1Q_PVID, &[n]), Value::Gauge(u32::from(vlans.pvid))));
        for vlan in &vlans.tagged {
            sent.entry(*vlan).or_default().push((n, false));
        }
        for vlan in &vlans.untagged {
            sent.entry(*vlan).or_default().push((n, true));
        }
    }
    let octets = ports.len().div_ceil(8);
    let port_list = |members: &[u32]| {
        let mut list = vec![0u8; octets];
        for port in members {
            let at = (port - 1) as usize;
            list[at / 8] |= 0x80 >> (at % 8);
        }
        Value::Bytes(list)
    };
    for (vlan, on) in sent {
        let egress: Vec<u32> = on.iter().map(|(port, _)| *port).collect();
        let untagged: Vec<u32> = on.iter().filter(|(_, untagged)| *untagged).map(|(port, _)| *port).collect();
        values.push((row(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, &[u32::from(vlan)]), port_list(&egress)));
        values.push((row(mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS, &[u32::from(vlan)]), port_list(&untagged)));
    }
    values
}
