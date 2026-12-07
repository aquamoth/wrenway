//! LLDP (pure, #207): what each neighbour on the box's ports says of itself, which the HAL reports as
//! `lldp`. A switch still set up for someone else's network, its management on a VLAN the box's port
//! doesn't carry, sends the box nothing the bridge passes, and has no address there; but it tells
//! what it is by LLDP every half minute or so, untagged, whatever its VLANs. So the HAL listens for
//! it, and the core can tell the owner the switch is there.
//!
//! It hears it on a packet socket of its own on `ETH_P_ALL` ([`crate::packet`]), which sees a frame
//! before the bridge, which never passes LLDP on. A filter in the kernel ([`FILTER`]) lets only LLDP
//! through, and none the box sent, so the HAL wakes once per neighbour per LLDP interval at most.
//!
//! Each neighbour is kept by its port and the hardware address its LLDP came from, for as long as
//! its last word says it stands (its time to live), and forgotten at once when it says it leaves
//! (a time to live of naught). Never the box's own hardware addresses. The report changes only when a
//! neighbour comes, tells something else, or goes, so the core hears nothing every half minute.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, Ipv6Addr},
    time::{Duration, Instant},
};

use wrenway_hal::{LldpCapability, LldpNeighbour, LldpNeighbours};

use crate::{
    bpf::{Instruction, JEQ, LD_H_ABS, LD_W_ABS, PACKET_OUTGOING, PKTTYPE, RET},
    ports::Port,
    probe::HardwareAddress,
    readback::ip,
};

/// LLDP's EtherType.
pub const ETHERTYPE: u16 = 0x88cc;

/// The nearest-bridge group address LLDP goes to, which the HAL has each port take in.
pub const NEAREST_BRIDGE: HardwareAddress = HardwareAddress([0x01, 0x80, 0xc2, 0x00, 0x00, 0x0e]);

/// The longest LLDP frame the HAL reads: an LLDPDU fits in one untagged Ethernet frame.
const LONGEST: u32 = 1514;

/// The socket's filter: an LLDP frame that came in (not one the box sent), whole; anything else is
/// dropped.
pub const FILTER: [Instruction; 6] = [
    (LD_W_ABS, 0, 0, PKTTYPE),
    (JEQ, 3, 0, PACKET_OUTGOING),
    (LD_H_ABS, 0, 0, 12),
    (JEQ, 0, 1, ETHERTYPE as u32),
    (RET, 0, 0, LONGEST),
    (RET, 0, 0, 0),
];

/// The LLDP-MED organisation (TIA).
const MED: [u8; 3] = [0x00, 0x12, 0xbb];

/// What one LLDP frame says: its LLDPDU, as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lldpdu {
    pub chassis_id: String,
    pub port_id: String,
    /// How long what it says stands.
    pub ttl: Duration,
    pub system_name: Option<String>,
    pub system_description: Option<String>,
    pub management_address: Option<String>,
    /// The enabled capabilities, when it tells any.
    pub capabilities: Option<Vec<LldpCapability>>,
    pub med_endpoint: bool,
}

/// Reads an LLDP frame, its Ethernet header first: who sent it, and its LLDPDU. `None` for anything
/// else, and for an LLDPDU without the chassis ID, the port ID and the time to live it must start
/// with.
pub fn read(frame: &[u8]) -> Option<(HardwareAddress, Lldpdu)> {
    let source = HardwareAddress(frame.get(6..12)?.try_into().ok()?);
    if frame.get(12..14)? != ETHERTYPE.to_be_bytes() {
        return None;
    }
    let mut rest = &frame[14..];
    let (mut chassis_id, mut port_id, mut ttl) = (None, None, None);
    let mut read = Lldpdu {
        chassis_id: String::new(),
        port_id: String::new(),
        ttl: Duration::ZERO,
        system_name: None,
        system_description: None,
        management_address: None,
        capabilities: None,
        med_endpoint: false,
    };
    while rest.len() >= 2 {
        let header = u16::from_be_bytes([rest[0], rest[1]]);
        let (kind, length) = (header >> 9, usize::from(header & 0x01ff));
        let value = rest.get(2..2 + length)?;
        rest = &rest[2 + length..];
        match kind {
            0 => break,
            1 => chassis_id = id(value, Subtypes::CHASSIS),
            2 => port_id = id(value, Subtypes::PORT),
            3 => ttl = Some(Duration::from_secs(u64::from(u16::from_be_bytes(value.get(..2)?.try_into().ok()?)))),
            5 => read.system_name = text(value),
            6 => read.system_description = text(value),
            7 if value.len() >= 4 => {
                let enabled = u16::from_be_bytes([value[2], value[3]]);
                let capabilities = LldpCapability::BY_BIT
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| enabled & (1 << bit) != 0)
                    .map(|(_, c)| *c)
                    .collect();
                read.capabilities = Some(capabilities);
            }
            8 if read.management_address.is_none() => read.management_address = management_address(value),
            127 if value.len() >= 7 && value[..3] == MED && value[3] == 1 => {
                // Its device type, after the capabilities: classes I to III are endpoints.
                read.med_endpoint = (1..=3).contains(&value[6]);
            }
            _ => {}
        }
    }
    read.chassis_id = chassis_id?;
    read.port_id = port_id?;
    read.ttl = ttl?;
    Some((source, read))
}

/// Which subtype of an ID is a hardware address, and which a network address.
struct Subtypes {
    hardware: u8,
    network: u8,
}

impl Subtypes {
    const CHASSIS: Subtypes = Subtypes { hardware: 4, network: 5 };
    const PORT: Subtypes = Subtypes { hardware: 3, network: 4 };
}

/// A chassis or port ID as the HAL reports it: a hardware address colon-separated, a network
/// address as text, else its text, or its hex digits where it isn't text.
fn id(value: &[u8], subtypes: Subtypes) -> Option<String> {
    let (&subtype, id) = value.split_first()?;
    if subtype == subtypes.hardware && id.len() == 6 {
        return Some(HardwareAddress(id.try_into().ok()?).to_string());
    }
    if subtype == subtypes.network {
        return address(id);
    }
    text(id).or_else(|| (!id.is_empty()).then(|| hex(id)))
}

/// An address as a family number (1 IPv4, 2 IPv6) and its bytes, as text.
fn address(value: &[u8]) -> Option<String> {
    let (&family, bytes) = value.split_first()?;
    match (family, bytes.len()) {
        (1, 4) => Some(Ipv4Addr::from(<[u8; 4]>::try_from(bytes).ok()?).to_string()),
        (2, 16) => Some(Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?).to_string()),
        _ => None,
    }
}

/// A Management Address TLV's address: its length (the family's byte and the address), then both.
fn management_address(value: &[u8]) -> Option<String> {
    let length = usize::from(*value.first()?);
    address(value.get(1..1 + length)?)
}

/// `value` as text, trimmed of blanks and NULs, when it is printable UTF-8 and not empty.
fn text(value: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(value).ok()?.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!text.is_empty() && !text.chars().any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t'))
        .then(|| text.to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The neighbours heard, and what the HAL goes by to tell a port's frames from the rest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Neighbours {
    /// Each port's interface index, as the links were last listed, and the port's number.
    ports: BTreeMap<u32, u32>,
    /// The box's own hardware addresses, as the links were last listed: never heard.
    own: BTreeSet<HardwareAddress>,
    /// Each neighbour heard, by port and the hardware address its LLDP came from: what it last said,
    /// and until when that stands.
    heard: BTreeMap<(u32, HardwareAddress), (LldpNeighbour, Instant)>,
}

/// What a frame, or the time passing, meant for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// A neighbour heard for the first time on its port.
    Heard { port: u32, source: HardwareAddress, name: Option<String> },
    /// A neighbour heard already that tells something else now.
    Changed { port: u32, source: HardwareAddress },
    /// A neighbour that said it leaves, or said nothing for as long as its last word stood.
    Gone { port: u32, source: HardwareAddress },
}

impl std::fmt::Display for Said {
    /// As the HAL logs it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Said::Heard { port, source, name: Some(name) } => {
                write!(f, "port {port}: heard LLDP from {source}, \"{name}\"")
            }
            Said::Heard { port, source, name: None } => write!(f, "port {port}: heard LLDP from {source}"),
            Said::Changed { port, source } => write!(f, "port {port}: {source} tells something else by LLDP now"),
            Said::Gone { port, source } => write!(f, "port {port}: no LLDP from {source} any more"),
        }
    }
}

impl Neighbours {
    /// Which interface is which port, and the box's own hardware addresses, by the `links` listed now.
    pub fn links(&mut self, ports: &[Port], links: &[ip::Link]) {
        self.ports = links
            .iter()
            .filter_map(|l| Some((l.index, ports.iter().find(|p| p.interface.as_ref() == Some(&l.name))?.number)))
            .collect();
        self.own = links.iter().filter_map(|l| l.hardware_address.as_deref()?.parse().ok()).collect();
    }

    /// Each port's interface index, as the links were last listed.
    pub fn indexes(&self) -> impl Iterator<Item = u32> + '_ {
        self.ports.keys().copied()
    }

    /// An LLDP `frame` came in on the interface `index`, `now`: what it says, when the report changes
    /// for it. One on no port, from the box itself, or not LLDP, changes nothing.
    pub fn frame(&mut self, index: u32, frame: &[u8], now: Instant) -> Option<Said> {
        let port = *self.ports.get(&index)?;
        let (source, said) = read(frame)?;
        if self.own.contains(&source) {
            return None;
        }
        let key = (port, source);
        if said.ttl.is_zero() {
            return self.heard.remove(&key).map(|_| Said::Gone { port, source });
        }
        let neighbour = LldpNeighbour {
            port,
            hardware_address: source.to_string(),
            chassis_id: said.chassis_id,
            port_id: said.port_id,
            system_name: said.system_name,
            system_description: said.system_description,
            management_address: said.management_address,
            capabilities: said.capabilities,
            med_endpoint: said.med_endpoint,
        };
        let name = neighbour.system_name.clone();
        match self.heard.insert(key, (neighbour.clone(), now + said.ttl)) {
            None => Some(Said::Heard { port, source, name }),
            Some((before, _)) if before != neighbour => Some(Said::Changed { port, source }),
            Some(_) => None,
        }
    }

    /// Forgets each neighbour whose last word no longer stands `now`, which it says.
    pub fn forget(&mut self, now: Instant) -> Vec<Said> {
        let gone: Vec<(u32, HardwareAddress)> =
            self.heard.iter().filter(|(_, (_, until))| now >= *until).map(|(key, _)| *key).collect();
        gone.into_iter()
            .map(|(port, source)| {
                self.heard.remove(&(port, source));
                Said::Gone { port, source }
            })
            .collect()
    }

    /// What the HAL reports: each neighbour heard, by port, then hardware address.
    pub fn report(&self) -> LldpNeighbours {
        LldpNeighbours { neighbours: self.heard.values().map(|(neighbour, _)| neighbour.clone()).collect() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bpf::{Packet, run},
        render::tests::ports,
    };

    /// What `ip -j address show` listed with ports 2 and 3 in the bridge (`wp1` to `wp3` at indexes 2
    /// to 4).
    const LINKS: &str = include_str!("../testdata/ip-addr-probing.json");

    const SWITCH: &str = "02:00:00:00:00:31";

    fn hw(text: &str) -> HardwareAddress {
        text.parse().unwrap()
    }

    fn index(name: &str) -> u32 {
        ip::links(LINKS).unwrap().iter().find(|l| l.name == name).unwrap().index
    }

    fn listed() -> Neighbours {
        let mut neighbours = Neighbours::default();
        neighbours.links(&ports(), &ip::links(LINKS).unwrap());
        neighbours
    }

    /// A TLV of `kind` holding `value`.
    fn tlv(kind: u16, value: &[u8]) -> Vec<u8> {
        let header = (kind << 9) | value.len() as u16;
        [&header.to_be_bytes()[..], value].concat()
    }

    /// An LLDP frame from `source` to the nearest bridges, of `tlvs` and the End TLV.
    fn frame(source: &str, tlvs: &[Vec<u8>]) -> Vec<u8> {
        let mut frame = [&NEAREST_BRIDGE.0[..], &hw(source).0, &ETHERTYPE.to_be_bytes()].concat();
        tlvs.iter().for_each(|t| frame.extend(t));
        frame.extend(tlv(0, &[]));
        frame
    }

    /// The mandatory three: the chassis ID by hardware address, the port ID locally assigned, and
    /// `ttl` seconds.
    fn mandatory(chassis: &str, port: &str, ttl: u16) -> Vec<Vec<u8>> {
        vec![
            tlv(1, &[&[4][..], &hw(chassis).0].concat()),
            tlv(2, &[&[7][..], port.as_bytes()].concat()),
            tlv(3, &ttl.to_be_bytes()),
        ]
    }

    /// As a GS1900 not at its factory settings was heard sending it: the mandatory three, and 802.3's
    /// MAC/PHY (an organisation's TLV of IEEE 802.3), nothing else.
    fn as_heard_from_a_switch() -> Vec<u8> {
        let mut tlvs = mandatory(SWITCH, "10", 120);
        tlvs.push(tlv(127, &[0x00, 0x12, 0x0f, 0x01, 0x03, 0x6c, 0x00, 0x00, 0x1e]));
        frame(SWITCH, &tlvs)
    }

    #[test]
    fn a_switchs_lldp_as_heard_reads_as_its_chassis_its_port_and_how_long_it_stands() {
        let (source, said) = read(&as_heard_from_a_switch()).unwrap();

        assert_eq!(source, hw(SWITCH));
        assert_eq!(
            said,
            Lldpdu {
                chassis_id: SWITCH.into(),
                port_id: "10".into(),
                ttl: Duration::from_secs(120),
                system_name: None,
                system_description: None,
                management_address: None,
                capabilities: None,
                med_endpoint: false,
            },
            "no capabilities told is none, not empty"
        );
    }

    #[test]
    fn the_name_description_management_address_and_enabled_capabilities_are_read_where_given() {
        let mut tlvs = mandatory(SWITCH, "gi10", 120);
        tlvs.push(tlv(5, b"hall-switch"));
        tlvs.push(tlv(6, b"GS1900-10HP\0"));
        // System: bridge and router; enabled: bridge alone.
        tlvs.push(tlv(7, &[0x00, 0x14, 0x00, 0x04]));
        // IPv4 192.0.2.41, interface by ifIndex 1, no OID; and a second one, which isn't read.
        tlvs.push(tlv(8, &[5, 1, 192, 0, 2, 41, 2, 0, 0, 0, 1, 0]));
        tlvs.push(tlv(8, &[5, 1, 192, 0, 2, 42, 2, 0, 0, 0, 1, 0]));

        let (_, said) = read(&frame(SWITCH, &tlvs)).unwrap();

        assert_eq!(said.system_name.as_deref(), Some("hall-switch"));
        assert_eq!(said.system_description.as_deref(), Some("GS1900-10HP"));
        assert_eq!(said.management_address.as_deref(), Some("192.0.2.41"));
        assert_eq!(said.capabilities, Some(vec![LldpCapability::Bridge]), "what it does now");
        assert!(!said.med_endpoint);
    }

    #[test]
    fn an_lldp_med_phone_says_it_is_an_endpoint_and_ids_that_arent_text_read_as_hex() {
        let mut tlvs = vec![
            // A chassis component, not text; a port by network address.
            tlv(1, &[1, 0x00, 0xff, 0x10]),
            tlv(2, &[4, 1, 192, 0, 2, 50]),
            tlv(3, &120u16.to_be_bytes()),
        ];
        // Enabled: telephone and station.
        tlvs.push(tlv(7, &[0x00, 0xa0, 0x00, 0xa0]));
        // LLDP-MED capabilities: its own, then class III, an endpoint.
        tlvs.push(tlv(127, &[0x00, 0x12, 0xbb, 0x01, 0x00, 0x33, 0x03]));

        let (_, said) = read(&frame("02:00:00:00:00:50", &tlvs)).unwrap();

        assert_eq!((said.chassis_id.as_str(), said.port_id.as_str()), ("00ff10", "192.0.2.50"));
        assert_eq!(said.capabilities, Some(vec![LldpCapability::Telephone, LldpCapability::Station]));
        assert!(said.med_endpoint);
    }

    #[test]
    fn a_frame_that_isnt_lldp_or_lacks_what_an_lldpdu_starts_with_or_runs_short_reads_as_nothing() {
        let mut arp = as_heard_from_a_switch();
        arp[12..14].copy_from_slice(&[0x08, 0x06]);
        let no_ttl = frame(SWITCH, &mandatory(SWITCH, "10", 120)[..2]);
        let mut short = as_heard_from_a_switch();
        short.truncate(30);

        assert_eq!(read(&arp), None);
        assert_eq!(read(&no_ttl), None);
        assert_eq!(read(&short), None);
    }

    #[test]
    fn a_neighbour_is_reported_once_on_its_port_and_again_only_when_it_tells_something_else() {
        let mut neighbours = listed();
        let now = Instant::now();

        let first = neighbours.frame(index("wp2"), &as_heard_from_a_switch(), now);
        let again = neighbours.frame(index("wp2"), &as_heard_from_a_switch(), now + Duration::from_secs(30));
        let mut renamed = mandatory(SWITCH, "10", 120);
        renamed.push(tlv(5, b"hall-switch"));
        let changed = neighbours.frame(index("wp2"), &frame(SWITCH, &renamed), now + Duration::from_secs(60));

        assert_eq!(first, Some(Said::Heard { port: 2, source: hw(SWITCH), name: None }));
        assert_eq!(first.unwrap().to_string(), "port 2: heard LLDP from 02:00:00:00:00:31");
        assert_eq!(again, None, "the same again changes nothing");
        assert_eq!(changed, Some(Said::Changed { port: 2, source: hw(SWITCH) }));
        assert_eq!(
            neighbours.report().neighbours,
            [LldpNeighbour {
                port: 2,
                hardware_address: SWITCH.into(),
                chassis_id: SWITCH.into(),
                port_id: "10".into(),
                system_name: Some("hall-switch".into()),
                system_description: None,
                management_address: None,
                capabilities: None,
                med_endpoint: false,
            }]
        );
    }

    #[test]
    fn a_neighbour_is_forgotten_once_its_last_word_no_longer_stands_or_at_once_when_it_says_it_leaves() {
        let mut neighbours = listed();
        let now = Instant::now();
        neighbours.frame(index("wp2"), &as_heard_from_a_switch(), now);
        neighbours.frame(index("wp3"), &frame("02:00:00:00:00:32", &mandatory("02:00:00:00:00:32", "1", 120)), now);

        assert_eq!(neighbours.forget(now + Duration::from_secs(119)), [], "it stands for 120 seconds");
        let leaving = frame("02:00:00:00:00:32", &mandatory("02:00:00:00:00:32", "1", 0));
        assert_eq!(
            neighbours.frame(index("wp3"), &leaving, now + Duration::from_secs(5)),
            Some(Said::Gone { port: 3, source: hw("02:00:00:00:00:32") })
        );
        assert_eq!(neighbours.forget(now + Duration::from_secs(120)), [Said::Gone { port: 2, source: hw(SWITCH) }]);
        assert_eq!(neighbours.report(), LldpNeighbours::default());
    }

    #[test]
    fn the_box_itself_and_an_interface_that_is_no_port_are_never_heard() {
        let mut neighbours = listed();
        let now = Instant::now();
        // wp3's own hardware address, as ip lists it.
        let own = "02:00:00:00:00:04";

        assert_eq!(neighbours.frame(index("wp2"), &frame(own, &mandatory(own, "1", 120)), now), None);
        assert_eq!(neighbours.frame(index("lan"), &as_heard_from_a_switch(), now), None, "the bridge is no port");
        assert_eq!(neighbours.report(), LldpNeighbours::default());
    }

    #[test]
    fn the_filter_lets_through_lldp_that_came_in_and_nothing_else() {
        let packet = |bytes: Vec<u8>, outgoing: bool| Packet {
            bytes,
            pkttype: if outgoing { PACKET_OUTGOING } else { 0 },
            ifindex: index("wp2"),
            tag: None,
        };
        let mut arp = as_heard_from_a_switch();
        arp[12..14].copy_from_slice(&[0x08, 0x06]);

        assert_eq!(run(&FILTER, &packet(as_heard_from_a_switch(), false)), LONGEST, "whole");
        assert_eq!(run(&FILTER, &packet(as_heard_from_a_switch(), true)), 0, "the box's own");
        assert_eq!(run(&FILTER, &packet(arp, false)), 0);
    }
}
