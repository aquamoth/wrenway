//! The mDNS responder's answers (pure), which `wrenway-mdns` (`src/bin/`) sends: `router.local` and
//! `wrenway.local` ([`NAMES`], #317), and the reverse name of each of the box's addresses, answered on the LAN side only, each from the
//! box's address in the asking device's own subnet and carrying that address.
//!
//! One interface holds several subnets (the LAN bridge holds the LAN subnet, each group subnet and
//! the Infrastructure network's), and a device checks that an mDNS answer comes from an address in
//! its own subnet (RFC 6762, 11), so a responder answering from one address of the interface, as
//! avahi-daemon does, reaches the devices of one subnet alone. So each query is answered on its
//! own: [`answer`] picks the box's address whose subnet holds the asker's address, and answers from
//! it, with it. A device in none of the interface's subnets gets no answer, as it can't reach the
//! box at any of them.
//!
//! - **A query from port 5353** (a full mDNS querier: systemd-resolved, avahi) is answered by
//!   multicast to the group, from that address, or by unicast to the asker when every question it
//!   answers asked for one (the `QU` bit), or when it was sent to the box's own address (RFC 6762,
//!   5.4 and 6). The records carry no cache-flush bit: devices in different subnets hear answers to
//!   one another's queries, and one that doesn't check the source keeps both, rather than the last.
//!   An answer the asker already knows, with at least half its TTL left, is left out (7.1).
//! - **A query from any other port** (a one-shot querier, as `dig -p 5353` or the testbed's) is
//!   answered by unicast to its port, repeating its ID and its questions, with a TTL of 10 seconds
//!   (RFC 6762, 6.7).
//!
//! **The box is listed when someone browses the network** (DNS-SD, RFC 6763, #506): it is `Wrenway`
//! among the web sites ([`SERVICES`]), on port 80 (the doorway, which leads on to the web UI and also
//! answers a browser that opens the box by its address) and on port 443 (the web UI), at `router.local`,
//! which its certificate names. Only a device that may open them is told: [`answer`] takes whether it
//! is. An answer that lists the box is for the asker's group alone ([`Answer::for_its_group`]).
//!
//! Nothing else: no probing, no announcing, and no other name. A browser asks when it is opened, and
//! goes on asking (RFC 6762, 5.2), so it finds the box without being told unasked. A reverse name points
//! at `router.local` alone, the box's one name for it. The TTLs are RFC 6762's (10): 120 s for a record
//! that names a host, 75 minutes for the others.

use std::net::{Ipv4Addr, SocketAddrV4};

/// mDNS's port.
pub const PORT: u16 = 5353;

/// mDNS's IPv4 group.
pub const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

/// The box's mDNS name, the one a reverse name points at.
pub const NAME: &str = "router.local";

/// Every mDNS name the box answers: [`NAME`], and the same by the project's name (#317).
pub const NAMES: [&str; 2] = [NAME, "wrenway.local"];

/// The TTL of a record that names a host, in seconds (RFC 6762, 10).
pub const TTL: u32 = 120;

/// The TTL of the others, in seconds: a type's list of services, and a service's text.
pub const SERVICE_TTL: u32 = 75 * 60;

/// A service the box lists when someone browses the network.
#[derive(Debug, PartialEq, Eq)]
pub struct Service {
    /// Its type, as browsers ask for it.
    pub kind: &'static str,
    /// Its own name, which a browser shows the first part of.
    pub name: &'static str,
    pub port: u16,
}

/// The services the box lists: its web UI, by way of the doorway and directly.
pub static SERVICES: [Service; 2] = [
    Service { kind: "_http._tcp.local", name: "Wrenway._http._tcp.local", port: 80 },
    Service { kind: "_https._tcp.local", name: "Wrenway._https._tcp.local", port: 443 },
];

/// What a browser asks for every type of service there is (RFC 6763, 9).
const TYPES: &str = "_services._dns-sd._udp.local";

/// A service's text with nothing in it: one empty string (RFC 6763, 6.1).
const NO_TEXT: [u8; 1] = [0];

/// The TTL of an answer to a one-shot querier, in seconds (RFC 6762, 6.7).
pub const ONE_SHOT_TTL: u32 = 10;

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const ANY: u16 = 255;
const IN: u16 = 1;
/// The top bit of a question's class: the asker would take a unicast answer (`QU`).
const UNICAST_ANSWER: u16 = 0x8000;

/// An address the box holds on the interface a query came in on, with its prefix length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    pub address: Ipv4Addr,
    pub prefix: u8,
}

impl Held {
    /// Whether `address` is in this address's subnet.
    pub fn subnet_holds(&self, address: Ipv4Addr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix.min(32))).unwrap_or(0);
        u32::from(address) & mask == u32::from(self.address) & mask
    }
}

/// Where an answer goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    /// To the group, on mDNS's port, out of the interface the query came in on.
    Group,
    /// Back to the asker's address and port alone.
    Asker,
}

/// An answer to send, out of the interface the query came in on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The box's address it comes from: the one in the asker's subnet.
    pub from: Ipv4Addr,
    pub to: To,
    /// Whether it is for the devices of the asker's group alone: it lists the box, which other groups'
    /// devices on the same interface may not open.
    pub for_its_group: bool,
    pub message: Vec<u8>,
}

/// The answer to `query`, which came from `asker`, to the group (`to_group`) or to one of the box's
/// own addresses, on an interface where the box holds `held`. A device is told of [`SERVICES`] unless
/// its address is in one of the subnets of `unlisted`. None when it isn't a query, asks for
/// nothing the box answers, or comes from an address in none of `held`'s subnets, or from one of
/// `held` itself.
pub fn answer(query: &[u8], asker: SocketAddrV4, to_group: bool, held: &[Held], unlisted: &[Held]) -> Option<Answer> {
    if held.iter().any(|h| h.address == *asker.ip()) {
        return None;
    }
    let ours = held.iter().find(|h| h.subnet_holds(*asker.ip()))?.address;
    let query = Query::read(query)?;
    let one_shot = asker.port() != PORT;
    let listed = !unlisted.iter().any(|h| h.subnet_holds(*asker.ip()));

    let mut records: Vec<Record> = Vec::new();
    let mut every_one_unicast = true;
    for question in &query.questions {
        let found = question.answers(ours, held, listed);
        if !found.is_empty() {
            every_one_unicast &= question.class & UNICAST_ANSWER != 0;
        }
        for record in found {
            let known = !one_shot && query.known.iter().any(|(k, ttl)| *k == record && *ttl >= record.ttl() / 2);
            if !known && !records.contains(&record) {
                records.push(record);
            }
        }
    }
    if records.is_empty() {
        return None;
    }

    // What the asker needs next, so that it doesn't have to ask (RFC 6763, 12).
    let mut more: Vec<Record> = Vec::new();
    for record in records.iter().flat_map(|record| record.goes_with(ours)) {
        if !records.contains(&record) && !more.contains(&record) {
            more.push(record);
        }
    }
    let for_its_group = records.iter().any(Record::lists_the_box);

    let to = if one_shot || !to_group || every_one_unicast { To::Asker } else { To::Group };
    let (id, questions, most) =
        if one_shot { (query.id, &query.questions[..], ONE_SHOT_TTL) } else { (0, &[][..], u32::MAX) };
    let mut message = Vec::with_capacity(512);
    message.extend(id.to_be_bytes());
    // A response, authoritative.
    message.extend([0x84, 0x00]);
    message.extend(u16::try_from(questions.len()).unwrap_or(0).to_be_bytes());
    message.extend(u16::try_from(records.len()).unwrap_or(0).to_be_bytes());
    message.extend([0, 0]);
    message.extend(u16::try_from(more.len()).unwrap_or(0).to_be_bytes());
    for question in questions {
        write_name(&mut message, &question.name);
        message.extend(question.kind.to_be_bytes());
        message.extend((question.class & !UNICAST_ANSWER).to_be_bytes());
    }
    for record in records.iter().chain(&more) {
        record.write(&mut message, record.ttl().min(most));
    }
    Some(Answer { from: ours, to, for_its_group, message })
}

/// Whether `name`, in lower case, is one the box alone answers for: a name of its own, or a service's.
pub fn is_the_boxs(name: &str) -> bool {
    NAMES.contains(&name) || SERVICES.iter().any(|service| service.name.eq_ignore_ascii_case(name))
}

/// The reverse name of `address`: `1.2.0.192.in-addr.arpa` for `192.0.2.1`.
pub fn reverse_name(address: Ipv4Addr) -> String {
    let [a, b, c, d] = address.octets();
    format!("{d}.{c}.{b}.{a}.in-addr.arpa")
}

/// A record the box answers with.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Record {
    /// This name, one of [`NAMES`], is at this address.
    A(&'static str, Ipv4Addr),
    /// This reverse name is `router.local`'s.
    Ptr(String),
    /// There are services of this one's type.
    Type(&'static Service),
    /// This service is one of its type.
    Listed(&'static Service),
    /// This service is at this port of `router.local`.
    At(&'static Service),
    /// This service's text, which says nothing.
    Text(&'static Service),
}

impl Record {
    fn ttl(&self) -> u32 {
        match self {
            Record::A(..) | Record::Ptr(_) | Record::At(_) => TTL,
            Record::Type(_) | Record::Listed(_) | Record::Text(_) => SERVICE_TTL,
        }
    }

    fn lists_the_box(&self) -> bool {
        !matches!(self, Record::A(..) | Record::Ptr(_))
    }

    /// The records that whoever asked for this one asks for next, `ours` being the box's address there.
    fn goes_with(&self, ours: Ipv4Addr) -> Vec<Record> {
        match self {
            Record::Listed(service) => vec![Record::At(service), Record::Text(service), Record::A(NAME, ours)],
            Record::At(_) => vec![Record::A(NAME, ours)],
            _ => Vec::new(),
        }
    }

    fn write(&self, message: &mut Vec<u8>, ttl: u32) {
        let named = |name: &str| {
            let mut data = Vec::new();
            write_name(&mut data, name);
            data
        };
        let (name, kind, data) = match self {
            Record::A(name, address) => (*name, A, address.octets().to_vec()),
            Record::Ptr(reverse) => (reverse.as_str(), PTR, named(NAME)),
            Record::Type(service) => (TYPES, PTR, named(service.kind)),
            Record::Listed(service) => (service.kind, PTR, named(service.name)),
            // No priority and no weight: there is one of it.
            Record::At(service) => {
                (service.name, SRV, [&[0, 0, 0, 0], &service.port.to_be_bytes()[..], &named(NAME)].concat())
            }
            Record::Text(service) => (service.name, TXT, NO_TEXT.to_vec()),
        };
        write_name(message, name);
        message.extend(kind.to_be_bytes());
        message.extend(IN.to_be_bytes());
        message.extend(ttl.to_be_bytes());
        message.extend(u16::try_from(data.len()).unwrap_or(0).to_be_bytes());
        message.extend(data);
    }
}

/// A question: its name in lower case, its type, and its class with the `QU` bit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Question {
    name: String,
    kind: u16,
    class: u16,
}

impl Question {
    /// What the box answers this question with, asked on an interface where it holds `held`, by a
    /// device in the subnet of `ours`, which is told of the box's services if they are `listed` for it.
    fn answers(&self, ours: Ipv4Addr, held: &[Held], listed: bool) -> Vec<Record> {
        if !matches!(self.class & !UNICAST_ANSWER, IN | ANY) {
            return Vec::new();
        }
        if let Some(name) = NAMES.into_iter().find(|name| self.name == *name)
            && matches!(self.kind, A | ANY)
        {
            return vec![Record::A(name, ours)];
        }
        if matches!(self.kind, PTR | ANY) && held.iter().any(|h| reverse_name(h.address) == self.name) {
            return vec![Record::Ptr(self.name.clone())];
        }
        if !listed {
            return Vec::new();
        }
        let asks_for = |kind: u16| self.kind == kind || self.kind == ANY;
        let mut records = Vec::new();
        for service in &SERVICES {
            if self.name == TYPES && asks_for(PTR) {
                records.push(Record::Type(service));
            }
            if self.name == service.kind && asks_for(PTR) {
                records.push(Record::Listed(service));
            }
            if self.name.eq_ignore_ascii_case(service.name) {
                records.extend(asks_for(SRV).then_some(Record::At(service)));
                records.extend(asks_for(TXT).then_some(Record::Text(service)));
            }
        }
        records
    }
}

/// A query, as far as the responder reads it: its ID, its questions, and the answers the asker
/// already knows that the box could give, each with its TTL.
#[derive(Debug)]
struct Query {
    id: u16,
    questions: Vec<Question>,
    known: Vec<(Record, u32)>,
}

impl Query {
    /// `message` read as a standard query, or none if it isn't one (a response, another opcode, or
    /// a message cut short).
    fn read(message: &[u8]) -> Option<Query> {
        let u16_at = |at: usize| message.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
        let flags = u16_at(2)?;
        // A response (QR), or anything but a standard query (OPCODE), isn't answered.
        if flags & 0x8000 != 0 || (flags >> 11) & 0xf != 0 {
            return None;
        }
        let (id, questions, answers) = (u16_at(0)?, u16_at(4)?, u16_at(6)?);
        let mut at = 12;
        let mut read = Vec::new();
        for _ in 0..questions {
            let (name, next) = read_name(message, at)?;
            read.push(Question { name, kind: u16_at(next)?, class: u16_at(next + 2)? });
            at = next + 4;
        }
        let mut known = Vec::new();
        for _ in 0..answers {
            let (name, next) = read_name(message, at)?;
            let (kind, length) = (u16_at(next)?, usize::from(u16_at(next + 8)?));
            let ttl = (u32::from(u16_at(next + 4)?) << 16) | u32::from(u16_at(next + 6)?);
            let data_at = next + 10;
            let data = message.get(data_at..data_at + length)?;
            match kind {
                A => {
                    if let (Some(name), Ok(octets)) =
                        (NAMES.into_iter().find(|n| name == *n), <[u8; 4]>::try_from(data))
                    {
                        known.push((Record::A(name, Ipv4Addr::from(octets)), ttl));
                    }
                }
                PTR => {
                    let target = read_name(message, data_at).map(|(target, _)| target).unwrap_or_default();
                    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
                    let record = if target == NAME {
                        Some(Record::Ptr(name))
                    } else if name == TYPES {
                        SERVICES.iter().find(|s| is(&target, s.kind)).map(Record::Type)
                    } else {
                        SERVICES.iter().find(|s| name == s.kind && is(&target, s.name)).map(Record::Listed)
                    };
                    known.extend(record.map(|record| (record, ttl)));
                }
                _ => {}
            }
            at = data_at + length;
        }
        Some(Query { id, questions: read, known })
    }
}

/// The name at `at` in `message`, in lower case, following compression pointers, and where what
/// follows it starts. None for a name cut short, too long, or with a pointer loop.
fn read_name(message: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let mut after = None;
    let mut jumps = 0;
    loop {
        let length = *message.get(at)?;
        match length {
            0 => {
                let name = labels.join(".");
                return (name.len() <= 253).then_some((name, after.unwrap_or(at + 1)));
            }
            _ if length & 0xc0 == 0xc0 => {
                let pointer = (usize::from(length & 0x3f) << 8) | usize::from(*message.get(at + 1)?);
                after.get_or_insert(at + 2);
                jumps += 1;
                if jumps > 32 {
                    return None;
                }
                at = pointer;
            }
            _ if length & 0xc0 == 0 => {
                let label = message.get(at + 1..at + 1 + usize::from(length))?;
                labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
                at += 1 + usize::from(length);
            }
            _ => return None,
        }
    }
}

/// Writes `name` as its labels, uncompressed.
fn write_name(message: &mut Vec<u8>, name: &str) {
    for label in name.trim_end_matches('.').split('.').filter(|l| !l.is_empty()) {
        let label = &label.as_bytes()[..label.len().min(63)];
        message.push(label.len() as u8);
        message.extend(label);
    }
    message.push(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bridge, as on a box with group subnets: the LAN subnet, Home's and the Infrastructure
    /// network's.
    fn bridge() -> Vec<Held> {
        vec![
            Held { address: Ipv4Addr::new(192, 168, 37, 1), prefix: 24 },
            Held { address: Ipv4Addr::new(192, 168, 42, 1), prefix: 24 },
            Held { address: Ipv4Addr::new(192, 168, 99, 1), prefix: 24 },
        ]
    }

    fn asker(address: [u8; 4], port: u16) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::from(address), port)
    }

    /// A query with `id` for `name`, of `kind`, with `class` (`IN`, or `IN` with the `QU` bit).
    fn query(id: u16, questions: &[(&str, u16, u16)], known: &[(&str, u16, &[u8], u32)]) -> Vec<u8> {
        let mut message = id.to_be_bytes().to_vec();
        message.extend([0, 0]);
        message.extend((questions.len() as u16).to_be_bytes());
        message.extend((known.len() as u16).to_be_bytes());
        message.extend([0, 0, 0, 0]);
        for (name, kind, class) in questions {
            write_name(&mut message, name);
            message.extend(kind.to_be_bytes());
            message.extend(class.to_be_bytes());
        }
        for (name, kind, data, ttl) in known {
            write_name(&mut message, name);
            message.extend(kind.to_be_bytes());
            message.extend(IN.to_be_bytes());
            message.extend(ttl.to_be_bytes());
            message.extend((data.len() as u16).to_be_bytes());
            message.extend(*data);
        }
        message
    }

    /// A question read back: (name, type, class).
    type ReadQuestion = (String, u16, u16);

    /// A record read back: (name, type, class, TTL, data).
    type ReadRecord = (String, u16, u16, u32, Vec<u8>);

    /// An answer's ID, questions and records, those that follow the answers included.
    fn read(answer: &[u8]) -> (u16, Vec<ReadQuestion>, Vec<ReadRecord>) {
        let u16_at = |at: usize| u16::from_be_bytes([answer[at], answer[at + 1]]);
        assert_eq!(u16_at(2), 0x8400, "a response, authoritative");
        let mut at = 12;
        let mut questions = Vec::new();
        for _ in 0..u16_at(4) {
            let (name, next) = read_name(answer, at).unwrap();
            questions.push((name, u16_at(next), u16_at(next + 2)));
            at = next + 4;
        }
        let mut records = Vec::new();
        for _ in 0..u16_at(6) + u16_at(10) {
            let (name, next) = read_name(answer, at).unwrap();
            let ttl = (u32::from(u16_at(next + 4)) << 16) | u32::from(u16_at(next + 6));
            let length = usize::from(u16_at(next + 8));
            records.push((name, u16_at(next), u16_at(next + 2), ttl, answer[next + 10..next + 10 + length].to_vec()));
            at = next + 10 + length;
        }
        assert_eq!(at, answer.len(), "nothing after the records");
        (u16_at(0), questions, records)
    }

    #[test]
    fn a_device_in_each_subnet_of_the_bridge_gets_the_boxs_address_in_its_own_from_that_address() {
        let ask = query(0, &[("router.local", A, IN)], &[]);

        for (device, box_there) in [([192, 168, 37, 20], [192, 168, 37, 1]), ([192, 168, 42, 7], [192, 168, 42, 1])] {
            let answer = answer(&ask, asker(device, PORT), true, &bridge(), &[]).expect("an answer");

            assert_eq!(answer.from, Ipv4Addr::from(box_there));
            assert_eq!(answer.to, To::Group);
            let (id, questions, records) = read(&answer.message);
            assert_eq!((id, questions), (0, vec![]));
            assert_eq!(records, [("router.local".into(), A, IN, TTL, box_there.to_vec())], "no cache-flush bit");
        }
    }

    #[test]
    fn wrenway_local_is_the_box_too_and_both_names_asked_at_once_get_both() {
        let device = asker([192, 168, 42, 7], PORT);
        let ask = |questions: &[(&str, u16, u16)]| {
            read(&answer(&query(0, questions, &[]), device, true, &bridge(), &[]).expect("an answer").message).2
        };
        let at = |name: &str| (name.to_string(), A, IN, TTL, vec![192, 168, 42, 1]);

        assert_eq!(ask(&[("wrenway.local", A, IN)]), [at("wrenway.local")]);
        assert_eq!(ask(&[("Wrenway.LOCAL", ANY, IN)]), [at("wrenway.local")]);
        assert_eq!(
            ask(&[("router.local", A, IN), ("wrenway.local", A, IN)]),
            [at("router.local"), at("wrenway.local")]
        );
        let known = query(0, &[("wrenway.local", A, IN)], &[("wrenway.local", A, &[192, 168, 42, 1], TTL)]);
        assert_eq!(answer(&known, device, true, &bridge(), &[]), None, "an answer it knows is left out");
    }

    #[test]
    fn a_device_in_none_of_the_subnets_and_the_box_itself_get_no_answer() {
        let ask = query(0, &[("router.local", A, IN)], &[]);

        assert_eq!(answer(&ask, asker([169, 254, 3, 4], PORT), true, &bridge(), &[]), None);
        assert_eq!(answer(&ask, asker([192, 168, 42, 1], PORT), true, &bridge(), &[]), None);
    }

    #[test]
    fn a_question_for_another_name_or_type_or_class_and_a_response_get_no_answer() {
        let device = asker([192, 168, 37, 20], PORT);
        let ask = |questions: &[(&str, u16, u16)]| answer(&query(0, questions, &[]), device, true, &bridge(), &[]);

        assert_eq!(ask(&[("printer.local", A, IN)]), None);
        assert_eq!(ask(&[("router.local", 28, IN)]), None, "no AAAA");
        assert_eq!(ask(&[("router.local", A, 3)]), None, "class CH");
        assert_eq!(ask(&[("_ipp._tcp.local", PTR, IN)]), None, "it is no printer");
        let mut response = query(0, &[("router.local", A, IN)], &[]);
        response[2] = 0x84;
        assert_eq!(answer(&response, device, true, &bridge(), &[]), None);
        assert_eq!(answer(&[0, 0, 0], device, true, &bridge(), &[]), None, "cut short");
    }

    #[test]
    fn the_name_matches_in_any_case_and_any_answers_too_once_each() {
        let device = asker([192, 168, 42, 7], PORT);
        let ask = query(0, &[("Router.LOCAL", A, IN), ("router.local", ANY, IN)], &[]);

        let (_, _, records) = read(&answer(&ask, device, true, &bridge(), &[]).unwrap().message);

        assert_eq!(records, [("router.local".into(), A, IN, TTL, vec![192, 168, 42, 1])]);
    }

    #[test]
    fn the_reverse_name_of_each_of_the_boxs_addresses_there_is_router_local() {
        let device = asker([192, 168, 37, 20], PORT);
        let ask = query(0, &[("1.42.168.192.in-addr.arpa", PTR, IN)], &[]);

        let answer = answer(&ask, device, true, &bridge(), &[]).unwrap();
        let (_, _, records) = read(&answer.message);

        assert_eq!(answer.from, Ipv4Addr::new(192, 168, 37, 1));
        assert_eq!(records, [("1.42.168.192.in-addr.arpa".into(), PTR, IN, TTL, b"\x06router\x05local\x00".to_vec())]);
        let elsewhere = query(0, &[("1.2.0.192.in-addr.arpa", PTR, IN)], &[]);
        assert_eq!(super::answer(&elsewhere, device, true, &bridge(), &[]), None);
    }

    /// `name` as it is on the wire.
    fn wire(name: &str) -> Vec<u8> {
        let mut wire = Vec::new();
        write_name(&mut wire, name);
        wire
    }

    /// How many records follow the answers.
    fn additional(answer: &[u8]) -> u16 {
        u16::from_be_bytes([answer[10], answer[11]])
    }

    #[test]
    fn a_browser_asking_for_web_sites_gets_the_box_with_all_it_takes_to_open_it() {
        let device = asker([192, 168, 42, 7], PORT);
        for (kind, name, port) in [
            ("_http._tcp.local", "Wrenway._http._tcp.local", 80u16),
            ("_https._tcp.local", "Wrenway._https._tcp.local", 443),
        ] {
            let answer = answer(&query(0, &[(kind, PTR, IN)], &[]), device, true, &bridge(), &[]).unwrap();
            let (_, _, records) = read(&answer.message);

            assert_eq!((answer.to, answer.for_its_group), (To::Group, true));
            let lower = name.to_ascii_lowercase();
            let at = [&[0, 0, 0, 0], &port.to_be_bytes()[..], b"\x06router\x05local\x00"].concat();
            assert_eq!(
                records,
                [
                    (kind.to_string(), PTR, IN, 4500, wire(name)),
                    (lower.clone(), SRV, IN, TTL, at),
                    (lower, TXT, IN, 4500, vec![0]),
                    ("router.local".into(), A, IN, TTL, vec![192, 168, 42, 1]),
                ]
            );
            assert_eq!(additional(&answer.message), 3, "what it would ask for next");
        }
    }

    #[test]
    fn a_browser_asking_for_the_types_or_for_the_box_by_its_name_gets_them() {
        let device = asker([192, 168, 42, 7], PORT);
        let ask = |name: &str, kind: u16| {
            let answer = answer(&query(0, &[(name, kind, IN)], &[]), device, true, &bridge(), &[]).unwrap();
            read(&answer.message).2.into_iter().map(|(name, kind, ..)| (name, kind)).collect::<Vec<_>>()
        };
        let types = "_services._dns-sd._udp.local".to_string();
        let name = "wrenway._https._tcp.local".to_string();

        assert_eq!(ask(&types, PTR), [(types.clone(), PTR), (types.clone(), PTR)]);
        assert_eq!(ask("Wrenway._https._tcp.local", SRV), [(name.clone(), SRV), ("router.local".into(), A)]);
        assert_eq!(ask(&name, TXT), [(name.clone(), TXT)]);
        assert_eq!(ask(&name, ANY), [(name.clone(), SRV), (name.clone(), TXT), ("router.local".into(), A)]);
    }

    #[test]
    fn a_browser_that_lists_the_box_already_gets_no_answer_until_half_the_records_life_is_gone() {
        let device = asker([192, 168, 42, 7], PORT);
        let types = "_services._dns-sd._udp.local";
        let ask = |ttl: u32| {
            let known = [("_https._tcp.local", PTR, &wire("Wrenway._https._tcp.local")[..], ttl)];
            answer(&query(0, &[("_https._tcp.local", PTR, IN)], &known), device, true, &bridge(), &[])
        };

        assert_eq!(ask(SERVICE_TTL / 2), None);
        assert!(ask(SERVICE_TTL / 2 - 1).is_some());
        let known = [(types, PTR, &wire("_http._tcp.local")[..], SERVICE_TTL)];
        let answer = answer(&query(0, &[(types, PTR, IN)], &known), device, true, &bridge(), &[]).unwrap();
        let (_, _, records) = read(&answer.message);
        assert_eq!(records, [(types.into(), PTR, IN, SERVICE_TTL, wire("_https._tcp.local"))]);
    }

    #[test]
    fn a_device_that_may_not_open_the_web_ui_isnt_told_of_it_but_resolves_the_boxs_names() {
        let visitors = [Held { address: Ipv4Addr::new(192, 168, 42, 1), prefix: 24 }];
        let ask = |name: &str, kind: u16, from: [u8; 4]| {
            answer(&query(0, &[(name, kind, IN)], &[]), asker(from, PORT), true, &bridge(), &visitors)
        };

        for name in
            ["_https._tcp.local", "_http._tcp.local", "_services._dns-sd._udp.local", "Wrenway._http._tcp.local"]
        {
            assert_eq!(ask(name, ANY, [192, 168, 42, 7]), None, "{name}");
            assert!(ask(name, ANY, [192, 168, 37, 20]).is_some(), "{name}");
        }
        let names = ask("router.local", A, [192, 168, 42, 7]).unwrap();
        assert!(!names.for_its_group);
    }

    #[test]
    fn a_unicast_question_or_a_query_to_the_boxs_own_address_is_answered_to_the_asker_alone() {
        let device = asker([192, 168, 42, 7], PORT);
        let qu = query(0, &[("router.local", A, IN | UNICAST_ANSWER)], &[]);
        let qm = query(0, &[("router.local", A, IN)], &[]);

        let unicast = answer(&qu, device, true, &bridge(), &[]).unwrap();
        assert_eq!((unicast.from, unicast.to), (Ipv4Addr::new(192, 168, 42, 1), To::Asker));
        assert_eq!(answer(&qm, device, false, &bridge(), &[]).unwrap().to, To::Asker);
    }

    #[test]
    fn a_one_shot_query_gets_its_id_and_question_back_by_unicast_with_a_short_ttl() {
        let device = asker([192, 168, 42, 7], 40000);
        let ask = query(0x1234, &[("router.local", A, IN)], &[]);

        let answer = answer(&ask, device, true, &bridge(), &[]).unwrap();
        let (id, questions, records) = read(&answer.message);

        assert_eq!((answer.from, answer.to), (Ipv4Addr::new(192, 168, 42, 1), To::Asker));
        assert_eq!(id, 0x1234);
        assert_eq!(questions, [("router.local".into(), A, IN)]);
        assert_eq!(records, [("router.local".into(), A, IN, ONE_SHOT_TTL, vec![192, 168, 42, 1])]);
    }

    #[test]
    fn an_answer_the_asker_knows_with_half_its_ttl_left_is_left_out() {
        let device = asker([192, 168, 42, 7], PORT);
        let ours: &[u8] = &[192, 168, 42, 1];
        let ask = |ttl: u32| query(0, &[("router.local", A, IN)], &[("router.local", A, ours, ttl)]);

        assert_eq!(answer(&ask(TTL / 2), device, true, &bridge(), &[]), None);
        assert!(answer(&ask(TTL / 2 - 1), device, true, &bridge(), &[]).is_some(), "about to expire");
        let another = query(0, &[("router.local", A, IN)], &[("router.local", A, &[192, 168, 37, 1], TTL)]);
        assert!(
            answer(&another, device, true, &bridge(), &[]).is_some(),
            "it knows the box's address in another subnet"
        );
    }

    #[test]
    fn a_compressed_name_reads_and_a_pointer_loop_is_no_query() {
        // Two questions, the second's name a pointer to the first's.
        let mut ask = query(0, &[("router.local", 28, IN)], &[]);
        ask[5] = 2;
        ask.extend([0xc0, 12, 0, 1, 0, 1]);
        let device = asker([192, 168, 42, 7], PORT);

        let (_, _, records) = read(&answer(&ask, device, true, &bridge(), &[]).unwrap().message);
        assert_eq!(records, [("router.local".into(), A, IN, TTL, vec![192, 168, 42, 1])]);

        let looped = [0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0xc0, 12, 0, 1, 0, 1];
        assert_eq!(answer(&looped, device, true, &bridge(), &[]), None);
    }

    #[test]
    fn a_subnet_holds_the_addresses_under_its_prefix() {
        let home = Held { address: Ipv4Addr::new(10, 1, 2, 1), prefix: 23 };

        assert!(home.subnet_holds(Ipv4Addr::new(10, 1, 3, 200)));
        assert!(!home.subnet_holds(Ipv4Addr::new(10, 1, 4, 1)));
        assert!(Held { address: Ipv4Addr::new(10, 1, 2, 1), prefix: 0 }.subnet_holds(Ipv4Addr::new(192, 0, 2, 1)));
    }
}
