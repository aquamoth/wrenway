//! Finding devices in other access groups (pure, #454): what `wrenway-mdns` (`src/bin/`) passes on
//! between the groups' networks, so that a group finds the devices of the groups it may connect to, and
//! no others.
//!
//! A search and its answers never leave the network they are sent on, so each is passed on by the box, from
//! its own address in each network it goes to:
//!
//! - **a search** from a device of group A goes to every group A may connect to;
//! - **what a device of group B tells** (an answer, or an announcement of its own) goes to every group that
//!   may connect to B.
//!
//! So nothing of A is told to B: of a search only what it asks for goes on, never who asks or what the
//! asker knows already. A group's devices on its VLAN and those on the LAN untagged are one group on two
//! networks, which find each other through the box in the same way, when the group reaches itself.
//!
//! **mDNS** (RFC 6762). A question for one device or service by its name goes only where that name was
//! heard, so a name of A's isn't told to B; one heard nowhere, as after a restart, goes to every group A may
//! connect to. A reverse name goes to the group whose subnet its address is in. The box's own names are its own
//! to answer: neither a question for one nor an answer that names one goes on. A device making sure its own
//! name is free (a probe) asks its own network alone. A one-shot querier (RFC 6762, 6.7), which asks from a
//! port of its own, is answered there. Its question goes on as one that takes a direct answer (`QU`), since a
//! device doesn't tell everyone the same twice in a second.
//!
//! **SSDP** (UPnP). The box searches in its own name from its SSDP port, and hands each answer to the
//! devices that searched for it. The address in an answer is the device's own, so the asker goes on to it by
//! itself.
//!
//! Another box on the network that passes discovery on as well would send ours back to us: the same message
//! goes to the same place once in [`ONCE_WITHIN`]. And a group's devices have at most [`MOST_A_SECOND`]
//! messages a second passed on, [`MOST_ASKERS`] searches waiting and [`MOST_NAMES`] names remembered, so that
//! none of them can take another's.
//!
//! The group is told by the subnet the device's address is in. A device that was moved has its former
//! group's until it asks for an address again; whether it may connect is the firewall's to say, at once.

use std::{
    collections::{BTreeSet, HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    net::{Ipv4Addr, SocketAddrV4},
    time::{Duration, Instant},
};

use crate::mdns::{self, Held};

/// SSDP's port.
pub const SSDP_PORT: u16 = 1900;

/// SSDP's IPv4 group.
pub const SSDP_GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);

/// The DSCP of what is passed on (lower effort, RFC 8622), by which the firewall tells it from the box's own
/// answers: it goes only to the ports its group's devices are on ([`crate::render::nftables`]). The answers that
/// list the box have it too, for the same reason ([`mdns::Answer::for_its_group`]).
pub const PASSED_ON: u8 = 1;

/// How long the same message isn't passed on to the same place again.
const ONCE_WITHIN: Duration = Duration::from_millis(250);

/// How many messages of one group's devices are passed on in a second.
const MOST_A_SECOND: u32 = 200;

/// How long a one-shot querier's question waits for answers.
const ONE_SHOT_WAITS: Duration = Duration::from_secs(3);

/// The longest a device may take to answer an SSDP search, in seconds, whatever the search allows (UPnP
/// Device Architecture 2.0, 1.3.2), and how much longer its answer is still handed on.
const LONGEST_WAIT: u64 = 5;
const LATE: Duration = Duration::from_secs(2);

/// How long a name is known to be of the group it was heard from: longer than a service's records live
/// (75 minutes).
const NAME_KEPT: Duration = Duration::from_secs(2 * 60 * 60);

/// The most names, and the most searches waiting for answers, it remembers of one group's devices.
const MOST_NAMES: usize = 2048;
const MOST_ASKERS: usize = 128;

/// The most questions a one-shot querier may wait on at once: they ask one or two.
const MOST_AT_ONCE: usize = 16;

/// The most bytes a message's names and data may take once they are uncompressed.
const MOST_UNCOMPRESSED: usize = 16 * 1024;

const PTR: u16 = 12;
pub(crate) const SRV: u16 = 33;
const ANY: u16 = 255;
/// The top bit of a class: a question's `QU`, a record's cache-flush.
const TOP_BIT: u16 = 0x8000;

/// An access group: its id, the box's address in its subnet, and the groups it may connect to, itself
/// included when its devices reach each other through the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub held: Held,
    pub reaches: BTreeSet<String>,
}

/// One network of a group: an interface where the box holds the group's address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place<'a> {
    interface: u32,
    group: &'a Group,
}

/// The protocol a message is of, each with a socket of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    Mdns,
    Ssdp,
}

impl Protocol {
    /// Where its searches and announcements go.
    pub fn group(self) -> SocketAddrV4 {
        match self {
            Protocol::Mdns => SocketAddrV4::new(mdns::GROUP, mdns::PORT),
            Protocol::Ssdp => SocketAddrV4::new(SSDP_GROUP, SSDP_PORT),
        }
    }
}

/// A message received: who sent it, on which interface, and whether to everyone or to the box alone.
#[derive(Debug, Clone, Copy)]
pub struct Received<'a> {
    pub protocol: Protocol,
    pub message: &'a [u8],
    pub from: SocketAddrV4,
    pub interface: u32,
    pub to_everyone: bool,
}

/// A message to send out of `interface`, from the box's address `from`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passed {
    pub protocol: Protocol,
    pub message: Vec<u8>,
    pub interface: u32,
    pub from: Ipv4Addr,
    pub to: SocketAddrV4,
}

/// Who waits for answers of its own: a one-shot querier, or an SSDP search.
#[derive(Debug, Clone)]
struct Asker {
    at: SocketAddrV4,
    interface: u32,
    group: String,
    until: Instant,
    asked: Asked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Names { id: u16, questions: Vec<Question> },
    Target(String),
}

/// What is passed on between the groups, and what it takes to do so.
#[derive(Debug, Default)]
pub struct Discovery {
    groups: Vec<Group>,
    /// The names heard from each group, by [`key`], with when each is forgotten.
    names: HashMap<String, HashMap<Vec<u8>, Instant>>,
    askers: Vec<Asker>,
    /// When each message last went to each place, by their hash.
    passed: HashMap<u64, Instant>,
    /// Since when each group's messages are counted, and how many there were.
    counted: HashMap<String, (Instant, u32)>,
}

impl Discovery {
    /// The groups there are now, and what each may connect to.
    pub fn set_groups(&mut self, groups: Vec<Group>) {
        self.names.retain(|id, _| groups.iter().any(|g| g.id == *id));
        self.counted.retain(|id, _| groups.iter().any(|g| g.id == *id));
        self.groups = groups;
    }

    /// What goes on of `received`, `held` being the addresses the box holds on each interface of the LAN side.
    pub fn pass(&mut self, received: Received<'_>, held: &[(u32, Vec<Held>)], now: Instant) -> Vec<Passed> {
        let ours: Vec<Ipv4Addr> = held.iter().flat_map(|(_, held)| held.iter().map(|h| h.address)).collect();
        let sender = *received.from.ip();
        if ours.contains(&sender) {
            return Vec::new();
        }
        let groups = std::mem::take(&mut self.groups);
        let places: Vec<Place<'_>> = held
            .iter()
            .flat_map(|(interface, held)| held.iter().map(move |h| (*interface, h.address)))
            .filter_map(|(interface, address)| {
                Some(Place { interface, group: groups.iter().find(|g| g.held.address == address)? })
            })
            .collect();
        let of = places.iter().find(|p| p.interface == received.interface && p.group.held.subnet_holds(sender));
        let passed = match of {
            Some(of) if self.within_the_most(&of.group.id, now) => {
                self.askers.retain(|a| a.until > now);
                match received.protocol {
                    Protocol::Mdns => self.pass_mdns(received, *of, &places, &ours, now),
                    Protocol::Ssdp => self.pass_ssdp(received, *of, &places, now),
                }
            }
            _ => Vec::new(),
        };
        self.groups = groups;
        self.passed.retain(|_, at| now.duration_since(*at) < ONCE_WITHIN);
        passed.into_iter().filter(|p| self.first(p, now)).collect()
    }

    fn within_the_most(&mut self, group: &str, now: Instant) -> bool {
        let (since, count) = self.counted.entry(group.to_string()).or_insert((now, 0));
        if now.duration_since(*since) >= Duration::from_secs(1) {
            (*since, *count) = (now, 0);
        }
        *count += 1;
        *count <= MOST_A_SECOND
    }

    /// Whether this is the first time in [`ONCE_WITHIN`] that `passed` goes where it goes.
    fn first(&mut self, passed: &Passed, now: Instant) -> bool {
        let mut hasher = DefaultHasher::new();
        (passed.protocol, &passed.message, passed.interface, passed.from, passed.to).hash(&mut hasher);
        let first = !self.passed.contains_key(&hasher.finish());
        self.passed.entry(hasher.finish()).or_insert(now);
        first
    }

    /// Has `asker` wait for answers, once however often it asks.
    fn wait(&mut self, asker: Asker) {
        self.askers.retain(|a| a.at != asker.at || a.asked != asker.asked);
        if self.askers.iter().filter(|a| a.group == asker.group).count() < MOST_ASKERS {
            self.askers.push(asker);
        }
    }

    fn pass_mdns(
        &mut self,
        received: Received<'_>,
        of: Place<'_>,
        places: &[Place<'_>],
        ours: &[Ipv4Addr],
        now: Instant,
    ) -> Vec<Passed> {
        let Some(message) = Message::read(received.message) else { return Vec::new() };
        if !message.response {
            // A probe names what its device wants to be called, which is no other group's business.
            if message.probe || !received.to_everyone {
                return Vec::new();
            }
            let one_shot = received.from.port() != mdns::PORT;
            if one_shot && message.questions.len() <= MOST_AT_ONCE {
                let asked = Asked::Names { id: message.id, questions: message.questions.clone() };
                let (at, interface, group) = (received.from, received.interface, of.group.id.clone());
                self.wait(Asker { at, interface, group, until: now + ONE_SHOT_WAITS, asked });
            }
            return elsewhere(places, of, |to| of.group.reaches.contains(&to.id))
                .filter_map(|to| {
                    let questions: Vec<&Question> = message
                        .questions
                        .iter()
                        .filter(|q| self.asked_in(&q.name, of.group, to.group, ours, now))
                        .collect();
                    let everyone = || to_everyone(Protocol::Mdns, to, query(&questions, one_shot));
                    (!questions.is_empty()).then(everyone)
                })
                .collect();
        }
        // An answer to the group comes from mDNS's own port (RFC 6762, 6).
        if received.from.port() != mdns::PORT || message.answers.is_empty() {
            return Vec::new();
        }
        let claims = |name: &[u8]| the_boxs(&text(name), ours);
        let mut records = message.answers.iter().chain(&message.additional);
        if records.any(|r| claims(&r.name) || (r.kind == PTR && claims(&r.data))) {
            return Vec::new();
        }
        self.learn(&message, &of.group.id, now);
        let mut passed: Vec<Passed> = elsewhere(places, of, |to| to.reaches.contains(&of.group.id))
            .map(|to| to_everyone(Protocol::Mdns, to, received.message.to_vec()))
            .collect();
        for asker in &self.askers {
            let Asked::Names { id, questions } = &asker.asked else { continue };
            let Some(place) = waits_at(asker, places, of) else { continue };
            if questions.iter().any(|q| message.answers.iter().any(|r| q.is_answered_by(r))) {
                let message = one_shot_answer(*id, questions, &message);
                let (interface, from) = (place.interface, place.group.held.address);
                passed.push(Passed { protocol: Protocol::Mdns, message, interface, from, to: asker.at });
            }
        }
        passed
    }

    /// Whether a question for `name` from a device of the group `of` goes to the group `to`.
    fn asked_in(&self, name: &[u8], of: &Group, to: &Group, ours: &[Ipv4Addr], now: Instant) -> bool {
        let text = text(name);
        if the_boxs(&text, ours) || text.ends_with(".ip6.arpa") {
            return false;
        }
        if let Some(address) = reversed(&text) {
            return to.held.subnet_holds(address);
        }
        // A type of service, which every device may have.
        if is_type(name) {
            return true;
        }
        let name = key(name);
        let heard =
            |id: &String| self.names.get(id).and_then(|names| names.get(&name)).is_some_and(|until| *until > now);
        // What a group the asker may not connect to calls its devices says nothing of where to ask.
        heard(&to.id) || !(heard(&of.id) || of.reaches.iter().any(heard))
    }

    /// Remembers the names of the devices and services `message` tells of, heard from `group`.
    fn learn(&mut self, message: &Message, group: &str, now: Instant) {
        let names = self.names.entry(group.to_string()).or_default();
        if names.len() >= MOST_NAMES {
            names.retain(|_, until| *until > now);
        }
        for record in message.answers.iter().chain(&message.additional) {
            // A pointer's own name is a type of service, or an address; what it points to is a name. A service's
            // record names the device it is on as well.
            let told = match record.kind {
                PTR => [Some(&record.data[..]), None],
                SRV => [Some(&record.name[..]), record.data.get(6..)],
                _ => [Some(&record.name[..]), None],
            };
            for name in told.into_iter().flatten().filter(|name| !is_type(name)).map(key) {
                // A goodbye is one record's, as a service's that stops: its device's name is still in use.
                if record.ttl > 0 && (names.len() < MOST_NAMES || names.contains_key(&name)) {
                    names.insert(name, now + NAME_KEPT);
                }
            }
        }
    }

    fn pass_ssdp(&mut self, received: Received<'_>, of: Place<'_>, places: &[Place<'_>], now: Instant) -> Vec<Passed> {
        let Some(message) = Ssdp::read(received.message) else { return Vec::new() };
        match (message.kind, received.to_everyone) {
            (Kind::Search, true) => {
                let target = message.header("ST").filter(|target| !target.contains(char::is_control));
                let Some(target) = target else { return Vec::new() };
                let wait = message.header("MX").and_then(|mx| mx.parse().ok()).unwrap_or(1).clamp(1, LONGEST_WAIT);
                self.wait(Asker {
                    at: received.from,
                    interface: received.interface,
                    group: of.group.id.clone(),
                    until: now + Duration::from_secs(wait) + LATE,
                    asked: Asked::Target(target.into()),
                });
                let search = format!(
                    "M-SEARCH * HTTP/1.1\r\nHOST: {SSDP_GROUP}:{SSDP_PORT}\r\nMAN: \"ssdp:discover\"\r\n\
                     MX: {wait}\r\nST: {target}\r\n\r\n"
                );
                elsewhere(places, of, |to| of.group.reaches.contains(&to.id))
                    .map(|to| to_everyone(Protocol::Ssdp, to, search.clone().into_bytes()))
                    .collect()
            }
            (Kind::Announcement, true) => elsewhere(places, of, |to| to.reaches.contains(&of.group.id))
                .map(|to| to_everyone(Protocol::Ssdp, to, received.message.to_vec()))
                .collect(),
            (Kind::Answer, false) => {
                let target = message.header("ST").unwrap_or_default();
                let waiting = self.askers.iter().filter_map(|asker| {
                    let Asked::Target(asked) = &asker.asked else { return None };
                    let place = waits_at(asker, places, of)?;
                    let answered = asked.eq_ignore_ascii_case("ssdp:all") || asked.eq_ignore_ascii_case(target);
                    answered.then(|| Passed {
                        protocol: Protocol::Ssdp,
                        message: received.message.to_vec(),
                        interface: place.interface,
                        from: place.group.held.address,
                        to: asker.at,
                    })
                });
                waiting.collect()
            }
            _ => Vec::new(),
        }
    }
}

/// The networks but `of` itself whose group is `wanted`.
fn elsewhere<'a>(
    places: &'a [Place<'a>],
    of: Place<'a>,
    wanted: impl Fn(&Group) -> bool + 'a,
) -> impl Iterator<Item = Place<'a>> + 'a {
    places.iter().copied().filter(move |to| *to != of && wanted(to.group))
}

/// Where `asker` waits, if its group may connect to the group of `of`, whose device answers, it didn't hear
/// that device itself, and its address is still its group's.
fn waits_at<'a>(asker: &Asker, places: &[Place<'a>], of: Place<'_>) -> Option<Place<'a>> {
    let place = places.iter().find(|p| p.interface == asker.interface && p.group.id == asker.group)?;
    let still = place.group.held.subnet_holds(*asker.at.ip());
    (still && *place != of && place.group.reaches.contains(&of.group.id)).then_some(*place)
}

fn to_everyone(protocol: Protocol, to: Place<'_>, message: Vec<u8>) -> Passed {
    Passed { protocol, message, interface: to.interface, from: to.group.held.address, to: protocol.group() }
}

/// Whether `name` is one the box answers for itself: its own, its services', and the reverse names of its
/// addresses.
fn the_boxs(name: &str, ours: &[Ipv4Addr]) -> bool {
    mdns::is_the_boxs(name) || reversed(name).is_some_and(|address| ours.contains(&address))
}

/// Whether `name` is a type of service, as `_ipp._tcp.local` (RFC 6763, 4.1, 7.1 and 9), not one device's or
/// service's own.
fn is_type(name: &[u8]) -> bool {
    let second = 1 + usize::from(name.first().copied().unwrap_or_default());
    let length = name.get(second).copied().unwrap_or_default();
    let second = name.get(second + 1..second + 1 + usize::from(length)).unwrap_or_default();
    let of_a_type = [&b"_tcp"[..], b"_udp", b"_sub", b"_dns-sd"];
    name.get(1) == Some(&b'_') && of_a_type.iter().any(|label| second.eq_ignore_ascii_case(label))
}

/// The address whose reverse name `name` is.
fn reversed(name: &str) -> Option<Ipv4Addr> {
    let address: Ipv4Addr = name.strip_suffix(".in-addr.arpa")?.parse().ok()?;
    let [a, b, c, d] = address.octets();
    Some(Ipv4Addr::new(d, c, b, a))
}

/// A name's text, in lower case. Names are kept as they are on the wire, since a service's may hold any
/// byte, dots included.
fn text(name: &[u8]) -> String {
    let mut labels = Vec::new();
    let mut at = 0;
    while let Some(length) = name.get(at).copied().filter(|l| *l > 0) {
        let label = name.get(at + 1..at + 1 + usize::from(length)).unwrap_or_default();
        labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
        at += 1 + usize::from(length);
    }
    labels.join(".")
}

/// A name whatever its letters' case.
fn key(name: &[u8]) -> Vec<u8> {
    name.to_ascii_lowercase()
}

/// An mDNS question: its name as on the wire, uncompressed, its type and its class.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Question {
    name: Vec<u8>,
    kind: u16,
    class: u16,
}

impl Question {
    fn is_answered_by(&self, record: &Record) -> bool {
        (self.kind == ANY || self.kind == record.kind) && self.name.eq_ignore_ascii_case(&record.name)
    }

    fn write(&self, message: &mut Vec<u8>, class: u16) {
        message.extend(&self.name);
        message.extend(self.kind.to_be_bytes());
        message.extend(class.to_be_bytes());
    }
}

/// An mDNS record, with the names in it uncompressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) name: Vec<u8>,
    pub(crate) kind: u16,
    class: u16,
    pub(crate) ttl: u32,
    pub(crate) data: Vec<u8>,
}

/// An mDNS message, as far as it is read here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    id: u16,
    pub(crate) response: bool,
    /// Whether a query names the records its device wants (RFC 6762, 8.1).
    probe: bool,
    questions: Vec<Question>,
    pub(crate) answers: Vec<Record>,
    /// Those of the authority section too, which an answer has no use for, but which some take in.
    pub(crate) additional: Vec<Record>,
}

impl Message {
    /// None for another opcode than a standard query's, for a message cut short, and for one that takes more
    /// than [`MOST_UNCOMPRESSED`].
    pub(crate) fn read(message: &[u8]) -> Option<Message> {
        let flags = u16_at(message, 2)?;
        if (flags >> 11) & 0xf != 0 {
            return None;
        }
        let response = flags & 0x8000 != 0;
        let authority = u16_at(message, 8)?;
        let mut at = 12;
        let mut left = MOST_UNCOMPRESSED;
        let mut questions = Vec::new();
        for _ in 0..u16_at(message, 4)? {
            let (name, next) = wire_name(message, at)?;
            left = left.checked_sub(name.len())?;
            questions.push(Question { name, kind: u16_at(message, next)?, class: u16_at(message, next + 2)? });
            at = next + 4;
        }
        // What a query's asker knows already isn't passed on, so it isn't read.
        let (mut answers, mut additional) = (Vec::new(), Vec::new());
        if response {
            let mut next = || {
                let record = record(message, &mut at)?;
                left = left.checked_sub(record.name.len() + record.data.len())?;
                Some(record)
            };
            for _ in 0..u16_at(message, 6)? {
                answers.push(next()?);
            }
            for _ in 0..u32::from(authority) + u32::from(u16_at(message, 10)?) {
                additional.push(next()?);
            }
        }
        let probe = !response && authority > 0;
        Some(Message { id: u16_at(message, 0)?, response, probe, questions, answers, additional })
    }
}

fn u16_at(message: &[u8], at: usize) -> Option<u16> {
    message.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

/// The record at `at`, which moves on to what follows it.
fn record(message: &[u8], at: &mut usize) -> Option<Record> {
    let (name, next) = wire_name(message, *at)?;
    let (kind, class) = (u16_at(message, next)?, u16_at(message, next + 2)?);
    let ttl = (u32::from(u16_at(message, next + 4)?) << 16) | u32::from(u16_at(message, next + 6)?);
    let start = next + 10;
    let end = start + usize::from(u16_at(message, next + 8)?);
    let raw = message.get(start..end)?;
    // The types whose data holds a name that may be compressed (RFC 6762, 18.14): after how many bytes.
    let name_after = match kind {
        2 | 5 | PTR | 39 | 47 => Some(0),
        15 | 18 => Some(2),
        SRV => Some(6),
        _ => None,
    };
    let data = match name_after {
        Some(before) => {
            let (target, after) = wire_name(message, start + before)?;
            [raw.get(..before)?, &target, message.get(after..end)?].concat()
        }
        None => raw.to_vec(),
    };
    *at = end;
    Some(Record { name, kind, class, ttl, data })
}

/// The name at `at`, as its labels without compression, and where what follows it starts.
fn wire_name(message: &[u8], mut at: usize) -> Option<(Vec<u8>, usize)> {
    let mut name = Vec::new();
    let mut after = None;
    let mut jumps = 0;
    loop {
        let length = *message.get(at)?;
        match length & 0xc0 {
            0xc0 => {
                after.get_or_insert(at + 2);
                jumps += 1;
                if jumps > 32 {
                    return None;
                }
                at = usize::from(u16_at(message, at)? & 0x3fff);
            }
            0 => {
                name.extend(message.get(at..at + 1 + usize::from(length))?);
                at += 1 + usize::from(length);
                if length == 0 {
                    return (name.len() <= 255).then_some((name, after.unwrap_or(at)));
                }
                if name.len() > 255 {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

/// A query for `questions` and nothing else, each taking a `direct` answer when it did already or all do.
fn query(questions: &[&Question], direct: bool) -> Vec<u8> {
    let mut message = vec![0; 12];
    message[4..6].copy_from_slice(&count(questions.len()));
    questions.iter().for_each(|q| q.write(&mut message, if direct { q.class | TOP_BIT } else { q.class }));
    message
}

fn count(of: usize) -> [u8; 2] {
    u16::try_from(of).unwrap_or(u16::MAX).to_be_bytes()
}

/// What `answer` tells, as a one-shot querier takes it: with its ID and its questions, and a short TTL.
fn one_shot_answer(id: u16, questions: &[Question], answer: &Message) -> Vec<u8> {
    let mut message = id.to_be_bytes().to_vec();
    message.extend([0x84, 0x00]);
    message.extend(count(questions.len()));
    message.extend(count(answer.answers.len()));
    message.extend([0, 0]);
    message.extend(count(answer.additional.len()));
    questions.iter().for_each(|q| q.write(&mut message, q.class & !TOP_BIT));
    for record in answer.answers.iter().chain(&answer.additional) {
        message.extend(&record.name);
        message.extend(record.kind.to_be_bytes());
        message.extend((record.class & !TOP_BIT).to_be_bytes());
        message.extend(record.ttl.min(mdns::ONE_SHOT_TTL).to_be_bytes());
        message.extend(count(record.data.len()));
        message.extend(&record.data);
    }
    message
}

/// What an SSDP message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Search,
    Announcement,
    Answer,
}

/// An SSDP message: HTTP's form in one datagram.
struct Ssdp<'a> {
    kind: Kind,
    headers: Vec<(&'a str, &'a str)>,
}

impl<'a> Ssdp<'a> {
    fn read(message: &'a [u8]) -> Option<Self> {
        let mut lines = std::str::from_utf8(message).ok()?.lines();
        let first = lines.next()?;
        let kind = match first.split_whitespace().next()? {
            "M-SEARCH" => Kind::Search,
            "NOTIFY" => Kind::Announcement,
            "HTTP/1.1" | "HTTP/1.0" => Kind::Answer,
            _ => return None,
        };
        let headers = lines.map_while(|line| line.split_once(':')).map(|(k, v)| (k.trim(), v.trim())).collect();
        Some(Ssdp { kind, headers })
    }

    fn header(&self, name: &str) -> Option<&'a str> {
        self.headers.iter().find(|(k, v)| k.eq_ignore_ascii_case(name) && !v.is_empty()).map(|(_, v)| *v)
    }
}

#[cfg(test)]
mod tests;
