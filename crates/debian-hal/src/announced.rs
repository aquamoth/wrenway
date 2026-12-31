//! What devices announce of themselves over mDNS (#506), their names and what they are: what `wrenway-mdns`
//! (`src/bin/`) hears of them, the file it tells them in, and whose each is, which the HAL tells the core (pure).
//!
//! A phone, a TV or a printer often gives the DHCP server a name nobody chose (`BRW0123456789AB`), and
//! announces the one it shows its owner (`Kitchen printer`) as the name of a service (DNS-SD, RFC 6763,
//! 4.1.1). [`Kind`] lists the services whose name is the device's own, and where it is in each. Every other
//! service is left alone: its name may be a random number, a shared folder's or another device's.
//!
//! The same services tell what a device is ([`Kind::device`]): a printer, a TV or a speaker, where they say so.
//!
//! **Only what is said is heard:** a device announces its services when it joins the network (RFC 6762, 8.3),
//! which is when it is new to the household, and answers everyone at once when anyone looks for them. So
//! nothing is asked.
//!
//! **A device speaks for itself alone.** A name counts only when the message says the service is on a host at
//! the very address it came from. A computer that answers for one asleep, or a box that passes messages on
//! from another network, names nobody.
//!
//! **Any device can announce anything**, so this is no more than something to show: a name is a line of text,
//! with nothing in it that isn't printed ([`clean`]), and a kind picks an icon. The messages are read by
//! `wrenway-mdns`, which has no privileges; the HAL reads only its file, a short line for each address. At
//! most [`MOST_A_SECOND`] messages are read a second, [`MOST_DEVICES`] addresses are remembered, and a
//! device's name changes at most once in [`STAYS`].

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_hal::{Announced, AnnouncedKind};

use crate::discovery::{Message, Record, SRV};

/// Where `wrenway-mdns` tells the names it has heard: its own runtime directory.
pub const FILE: &str = "/run/wrenway-mdns/announced";

/// The most of the file the HAL reads: more than [`MOST_DEVICES`] of the longest names take.
pub const MOST_TOLD: u64 = 256 * 1024;

/// The most characters of a name that are kept: as many as a device's name may have.
const LONGEST: usize = 64;

const MOST_A_SECOND: u32 = 200;
const MOST_DEVICES: usize = 512;

/// How long a name told stays, whatever is announced meanwhile.
const STAYS: Duration = Duration::from_secs(60);

/// How long a service is remembered once it was heard: as long as its records live (RFC 6762, 10).
const KEPT: Duration = Duration::from_secs(75 * 60);

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;

/// The bits of a Google Cast service's `ca` that say it shows video, that it plays sound, and that it is a group
/// of speakers, which one of them announces.
const CAST_VIDEO: u64 = 1 << 0;
const CAST_SOUND: u64 = 1 << 2;
const CAST_GROUP: u64 = 1 << 5;

/// A service whose name is its device's own, the one that counts first when a device has several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// Google Cast (TVs, speakers, displays): its text has the name its owner gave it, `fn`.
    Cast,
    /// AirPlay (Apple's devices, many TVs and speakers).
    AirPlay,
    /// A printer. One a computer shares is named `Printer @ computer` (CUPS), and is no name of the computer.
    Printer,
}

impl Kind {
    /// The kind of the service with this name, on the wire, uncompressed.
    fn of(name: &[u8]) -> Option<Kind> {
        let label = usize::from(*name.first()?);
        let kinds: [(&[u8], Kind); 5] = [
            (b"\x0b_googlecast\x04_tcp\x05local\x00", Kind::Cast),
            (b"\x08_airplay\x04_tcp\x05local\x00", Kind::AirPlay),
            (b"\x04_ipp\x04_tcp\x05local\x00", Kind::Printer),
            (b"\x05_ipps\x04_tcp\x05local\x00", Kind::Printer),
            (b"\x08_printer\x04_tcp\x05local\x00", Kind::Printer),
        ];
        let kind = name.get(1 + label..)?;
        kinds.iter().find(|(wire, _)| kind.eq_ignore_ascii_case(wire)).map(|(_, kind)| *kind)
    }

    /// The device's name, by its service's own name `label` and its text.
    fn name(self, label: &str, text: Option<&[u8]>) -> Option<String> {
        let name = match self {
            Kind::Cast => said(text?, "fn").filter(|_| !cast_can(text).is_some_and(|can| can & CAST_GROUP != 0))?,
            Kind::AirPlay => label.to_string(),
            Kind::Printer => Some(label).filter(|label| !label.contains(" @ "))?.to_string(),
        };
        clean(&name)
    }

    /// What the device is, by its service's text: a printer is one, Google Cast says whether it shows video or
    /// only plays sound, and Apple's models have their names. None where that doesn't tell: a smart display
    /// shows video too and is no TV, and AirPlay is on computers as well.
    fn device(self, text: Option<&[u8]>) -> Option<AnnouncedKind> {
        let model = |key: &str| text.and_then(|text| said(text, key)).unwrap_or_default().to_ascii_lowercase();
        match self {
            Kind::Printer => Some(AnnouncedKind::Printer),
            Kind::Cast => match cast_can(text)? {
                can if can & CAST_VIDEO != 0 => (!model("md").contains("nest hub")).then_some(AnnouncedKind::Tv),
                can if can & CAST_SOUND != 0 => Some(AnnouncedKind::Speaker),
                _ => None,
            },
            Kind::AirPlay => match model("model") {
                model if model.starts_with("appletv") => Some(AnnouncedKind::Tv),
                // HomePods.
                model if model.starts_with("audioaccessory") => Some(AnnouncedKind::Speaker),
                _ => None,
            },
        }
    }
}

/// What a Google Cast service's text says it can do.
fn cast_can(text: Option<&[u8]>) -> Option<u64> {
    said(text?, "ca")?.parse().ok()
}

/// What a service's text says for `key` (RFC 6763, 6.3 and 6.4).
fn said(mut text: &[u8], key: &str) -> Option<String> {
    while let Some((length, rest)) = text.split_first() {
        let pair = rest.get(..usize::from(*length))?;
        if let Some(at) = pair.iter().position(|b| *b == b'=')
            && pair[..at].eq_ignore_ascii_case(key.as_bytes())
        {
            return String::from_utf8(pair[at + 1..].to_vec()).ok();
        }
        text = &rest[pair.len()..];
    }
    None
}

/// `name` as it may be shown: on one line, without what isn't printed or turns the text around, and no longer
/// than a device's name may be. None when nothing is left.
fn clean(name: &str) -> Option<String> {
    let hidden = |c: char| matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let plain: String = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !hidden(*c))
        .collect();
    let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.chars().take(LONGEST).collect();
    Some(short.trim_end().to_string()).filter(|name| !name.is_empty())
}

/// A service heard from a device: its name on the wire, whatever its letters' case, the device's name and what it
/// is by it, and until when it is remembered.
#[derive(Debug, Clone)]
struct Service {
    wire: Vec<u8>,
    name: String,
    device: Option<AnnouncedKind>,
    until: Instant,
}

/// What the file tells of an address: the name of the device there, and what it is.
pub type Line = (String, Option<AnnouncedKind>);

/// What the devices announced, by their addresses.
#[derive(Debug, Default)]
pub struct Announcements {
    heard: HashMap<Ipv4Addr, BTreeMap<Kind, Service>>,
    /// What is told of each address, and since when.
    told: BTreeMap<Ipv4Addr, (Line, Instant)>,
    /// Since when messages are counted, and how many there were.
    counted: Option<(Instant, u32)>,
}

impl Announcements {
    /// Takes in `message`, which the device at `from` sent to everyone from mDNS's own port.
    pub fn hear(&mut self, message: &[u8], from: Ipv4Addr, now: Instant) {
        let (since, count) = self.counted.get_or_insert((now, 0));
        if now.duration_since(*since) >= Duration::from_secs(1) {
            (*since, *count) = (now, 0);
        }
        *count += 1;
        if *count > MOST_A_SECOND {
            return;
        }
        let Some(message) = Message::read(message).filter(|message| message.response) else { return };
        let records = || message.answers.iter().chain(&message.additional);
        // A service that ends: its record, or its type's, says it lives no longer (RFC 6762, 10.1).
        for ended in records().filter(|record| record.ttl == 0) {
            let service = match ended.kind {
                SRV => &ended.name,
                PTR => &ended.data,
                _ => continue,
            };
            if let Some(heard) = self.heard.get_mut(&from) {
                heard.retain(|_, s| !s.wire.eq_ignore_ascii_case(service));
            }
        }
        let its_own = |host: &[u8]| {
            records().any(|r| r.kind == A && r.data == from.octets() && r.name.eq_ignore_ascii_case(host))
        };
        for at in records().filter(|record| record.kind == SRV && record.ttl > 0) {
            let Some(kind) = Kind::of(&at.name) else { continue };
            if !at.data.get(6..).is_some_and(its_own) {
                continue;
            }
            let text = |record: &&Record| record.kind == TXT && record.name.eq_ignore_ascii_case(&at.name);
            let label = std::str::from_utf8(&at.name[1..1 + usize::from(at.name[0])]).ok();
            let text = records().find(text).map(|t| &t.data[..]);
            let Some(name) = label.and_then(|label| kind.name(label, text)) else { continue };
            let device = kind.device(text);
            if self.heard.len() >= MOST_DEVICES && !self.heard.contains_key(&from) {
                self.forget(now);
                if self.heard.len() >= MOST_DEVICES {
                    return;
                }
            }
            let heard = self.heard.entry(from).or_default();
            // Of several of a kind, as a printer with two queues has, the first stays the one.
            let another = |s: &Service| s.until > now && !s.wire.eq_ignore_ascii_case(&at.name);
            if !heard.get(&kind).is_some_and(another) {
                heard.insert(kind, Service { wire: at.name.clone(), name, device, until: now + KEPT });
            }
        }
    }

    /// Forgets the services heard too long ago.
    fn forget(&mut self, now: Instant) {
        self.heard.retain(|_, heard| {
            heard.retain(|_, service| service.until > now);
            !heard.is_empty()
        });
    }

    /// The file that tells what was heard, a line for each address: `192.0.2.20 tv Living Room`, or `-` for one
    /// that doesn't tell what it is. The first kind of service names a device, and the first that tells says
    /// what it is.
    pub fn file(&mut self, now: Instant) -> String {
        self.forget(now);
        self.told.retain(|address, _| self.heard.contains_key(address));
        for (address, heard) in &self.heard {
            let Some(service) = heard.values().next() else { continue };
            let line = (service.name.clone(), heard.values().find_map(|service| service.device));
            // One that tells what it is only now, as its services come one by one, is told at once.
            let stays = |((name, device), since): &(Line, Instant)| {
                let more = *name == line.0 && device.is_none() && line.1.is_some();
                !more && now.duration_since(*since) < STAYS
            };
            match self.told.get(address) {
                Some(told) if told.0 == line || stays(told) => {}
                _ => _ = self.told.insert(*address, (line, now)),
            }
        }
        let line = |(address, ((name, device), _)): (&Ipv4Addr, &(Line, Instant))| {
            format!(
                "{address} {} {name}\n",
                KINDS.iter().find(|(_, kind)| *kind == *device).map_or("-", |(word, _)| word)
            )
        };
        self.told.iter().map(line).collect()
    }
}

/// The file's word for what a device is.
const KINDS: [(&str, Option<AnnouncedKind>); 4] = [
    ("tv", Some(AnnouncedKind::Tv)),
    ("speaker", Some(AnnouncedKind::Speaker)),
    ("printer", Some(AnnouncedKind::Printer)),
    ("-", None),
];

/// What a file tells, by address: what the HAL reads of it. A line it can't read is left out.
pub fn read(file: &str) -> Vec<(Ipv4Addr, Line)> {
    let line = |line: &str| {
        let (address, rest) = line.split_once(' ')?;
        let (word, name) = rest.split_once(' ')?;
        let (_, device) = KINDS.iter().find(|(kind, _)| *kind == word)?;
        Some((address.parse().ok()?, (clean(name)?, *device)))
    };
    file.lines().filter_map(line).take(MOST_DEVICES).collect()
}

/// Whose each line of the file is, by the address it was announced from. Each is looked up once, when it
/// appears: an address may be another device's later, while its line is still there.
#[derive(Debug, Default)]
pub struct Named {
    /// The lines looked up, and whether the file was read before at all.
    known: Option<BTreeSet<(Ipv4Addr, Line)>>,
}

impl Named {
    /// The lines new in `told`, each with the hardware address `has` gives for its address. One whose
    /// address is nobody's yet is looked up again the next time. What the first file tells is of unknown age,
    /// from before the HAL started, so it is passed over.
    pub fn new_in(&mut self, told: Vec<(Ipv4Addr, Line)>, has: impl Fn(Ipv4Addr) -> Option<String>) -> Vec<Announced> {
        let told: BTreeSet<(Ipv4Addr, Line)> = told.into_iter().collect();
        let Some(known) = &mut self.known else {
            self.known = Some(told);
            return Vec::new();
        };
        known.retain(|line| told.contains(line));
        let mut new = Vec::new();
        for line in told {
            if known.contains(&line) {
                continue;
            }
            if let Some(hardware_address) = has(line.0) {
                new.push(Announced { hardware_address, name: line.1.0.clone(), kind: line.1.1 });
                known.insert(line);
            }
        }
        new
    }
}

#[cfg(test)]
mod tests;
