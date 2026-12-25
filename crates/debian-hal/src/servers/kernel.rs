//! What the kernel tells of the connections, over `NETLINK_NETFILTER` (pure): the packets the firewall
//! copied (`nfnetlink_log`), and the connections with their bytes (`nf_conntrack_netlink`), read; and what
//! it is asked, written. Numbers are netfilter's own, from `linux/netfilter/nfnetlink_*.h`.

use std::net::Ipv4Addr;

use super::Flow;
use crate::{
    netlink::{NETFILTER_HEADER, attribute, attributes, message, messages},
    probe::HardwareAddress,
    render::servers::LOOKUP,
};

pub const TCP: u8 = 6;
pub const UDP: u8 = 17;

/// The multicast group of the connections that close (`NFNLGRP_CONNTRACK_DESTROY`).
pub const CLOSED: i32 = 3;

/// The messages of `NFNL_SUBSYS_CTNETLINK`: a connection as listed, the asking for the list, and one that
/// closed.
const CONNECTION: u16 = 1 << 8;
const LIST: u16 = 1 << 8 | 1;
const CONNECTION_CLOSED: u16 = 1 << 8 | 2;
/// Those of `NFNL_SUBSYS_ULOG`: a packet, and the asking for a group's.
const PACKET: u16 = 4 << 8;
const CONFIGURE: u16 = 4 << 8 | 1;
/// Netlink's own: an answer to what was asked, an error of 0 for a yes, and the end of a list.
const ANSWER: u16 = 2;
const DONE: u16 = 3;

const REQUEST: u16 = 1;
const ACKNOWLEDGE: u16 = 4;
const DUMP: u16 = 0x300;

const AF_INET: u8 = 2;

/// A connection and the bytes it has carried, both ways, from its device's side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    pub flow: Flow,
    /// Whether it goes to the internet: it leaves with the box's own address, not the device's. One to the
    /// box itself or to another device keeps it.
    pub internet: bool,
    /// Its access group's mark ([`crate::render::nftables::mark`]).
    pub mark: u32,
    pub sent: u64,
    pub received: u64,
}

/// What the kernel says of the connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    Open(Counted),
    Closed(Counted),
    /// The end of the list.
    End,
    /// It won't, with its error number.
    Refused(i32),
}

/// A packet the firewall copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Copied<'a> {
    /// One of the first a device sent of a connection, and the hardware address it came from.
    Opening { from: HardwareAddress, flow: Flow, transport: Transport<'a> },
    /// A DNS answer to a device.
    Lookup { device: Ipv4Addr, answer: &'a [u8] },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport<'a> {
    /// A TCP segment. It `opens` the connection when it is the first one (SYN).
    Segment { sequence: u32, opens: bool, payload: &'a [u8] },
    /// A UDP datagram's payload.
    Datagram(&'a [u8]),
}

/// Asks for every connection that is open. Answered by one [`Told::Open`] each, then [`Told::End`].
pub fn list_connections() -> Vec<u8> {
    message(LIST, REQUEST | DUMP, &netfilter_header(AF_INET, 0))
}

/// Asks for the packets the firewall copies to `group`, whole as far as the rule copies them. Answered by
/// [`refusal`].
pub fn listen_to(group: u16) -> Vec<u8> {
    const COMMAND: u16 = 1;
    const MODE: u16 = 2;
    const BIND: u8 = 1;
    const COPY_PACKET: u8 = 2;
    let mode = [&0xffff_u32.to_be_bytes()[..], &[COPY_PACKET, 0]].concat();
    let payload = [netfilter_header(0, group).to_vec(), attribute(COMMAND, &[BIND]), attribute(MODE, &mode)].concat();
    message(CONFIGURE, REQUEST | ACKNOWLEDGE, &payload)
}

fn netfilter_header(family: u8, resource: u16) -> [u8; NETFILTER_HEADER] {
    let [high, low] = resource.to_be_bytes();
    [family, 0, high, low]
}

/// The error number the kernel answered with, 0 for a yes. `None` while `datagram` holds no answer.
pub fn refusal(datagram: &[u8]) -> Option<i32> {
    messages(datagram).into_iter().find(|(kind, _)| *kind == ANSWER).and_then(|(_, answer)| error(answer))
}

/// The error number in an answer.
fn error(answer: &[u8]) -> Option<i32> {
    let number = answer.get(..4)?.try_into().ok()?;
    Some(-i32::from_ne_bytes(number))
}

/// What `datagram` says of connections, those of TCP and UDP over IPv4.
pub fn told(datagram: &[u8]) -> Vec<Told> {
    messages(datagram)
        .into_iter()
        .filter_map(|(kind, message)| match kind {
            CONNECTION => counted(message).map(Told::Open),
            CONNECTION_CLOSED => counted(message).map(Told::Closed),
            DONE => Some(Told::End),
            ANSWER => error(message).filter(|number| *number != 0).map(Told::Refused),
            _ => None,
        })
        .collect()
}

fn counted(message: &[u8]) -> Option<Counted> {
    const ORIGINAL: u16 = 1;
    const REPLY: u16 = 2;
    const MARK: u16 = 8;
    const ORIGINAL_COUNTERS: u16 = 9;
    const REPLY_COUNTERS: u16 = 10;
    let parts = attributes(message.get(NETFILTER_HEADER..)?);
    let part = |kind| find(&parts, kind);
    let flow = flow(part(ORIGINAL)?)?;
    let answered = self::flow(part(REPLY)?)?;
    Some(Counted {
        flow,
        internet: answered.server.0 != flow.device.0,
        mark: part(MARK).and_then(|v| v.try_into().ok()).map_or(0, u32::from_be_bytes),
        sent: part(ORIGINAL_COUNTERS).map_or(0, bytes),
        received: part(REPLY_COUNTERS).map_or(0, bytes),
    })
}

/// The bytes in a direction's counters.
fn bytes(counters: &[u8]) -> u64 {
    const BYTES: u16 = 2;
    find(&attributes(counters), BYTES).and_then(|v| v.try_into().ok()).map_or(0, u64::from_be_bytes)
}

/// A direction of a connection: from its first address to its second.
fn flow(tuple: &[u8]) -> Option<Flow> {
    const ADDRESSES: u16 = 1;
    const PROTOCOL: u16 = 2;
    let parts = attributes(tuple);
    let (addresses, protocol) = (attributes(find(&parts, ADDRESSES)?), attributes(find(&parts, PROTOCOL)?));
    let address = |kind| find(&addresses, kind).and_then(|v| <[u8; 4]>::try_from(v).ok()).map(Ipv4Addr::from);
    let port = |kind| find(&protocol, kind).and_then(|v| v.try_into().ok()).map(u16::from_be_bytes);
    let number = *find(&protocol, 1)?.first()?;
    if !matches!(number, TCP | UDP) {
        return None;
    }
    Some(Flow { protocol: number, device: (address(1)?, port(2)?), server: (address(2)?, port(3)?) })
}

fn find<'a>(attributes: &[(u16, &'a [u8])], kind: u16) -> Option<&'a [u8]> {
    attributes.iter().find(|(k, _)| *k == kind).map(|(_, value)| *value)
}

/// The packets in `datagram`, those of TCP and UDP over IPv4.
pub fn copied(datagram: &[u8]) -> Vec<Copied<'_>> {
    messages(datagram)
        .into_iter()
        .filter(|(kind, _)| *kind == PACKET)
        .filter_map(|(_, message)| packet(message.get(NETFILTER_HEADER..)?))
        .collect()
}

fn packet(message: &[u8]) -> Option<Copied<'_>> {
    const HARDWARE_ADDRESS: u16 = 8;
    const PAYLOAD: u16 = 9;
    const PREFIX: u16 = 10;
    let parts = attributes(message);
    let packet = find(&parts, PAYLOAD)?;

    let header = usize::from(packet.first()? & 0x0f) * 4;
    if packet[0] >> 4 != 4 || header < 20 {
        return None;
    }
    let (ip, segment) = packet.split_at_checked(header)?;
    let protocol = ip[9];
    let address = |at: usize| Ipv4Addr::new(ip[at], ip[at + 1], ip[at + 2], ip[at + 3]);
    let port = |at: usize| Some(u16::from_be_bytes(segment.get(at..at + 2)?.try_into().ok()?));
    let transport = match protocol {
        TCP => {
            let sequence = u32::from_be_bytes(segment.get(4..8)?.try_into().ok()?);
            let payload_at = usize::from(segment.get(12)? >> 4) * 4;
            Transport::Segment { sequence, opens: segment.get(13)? & 2 != 0, payload: segment.get(payload_at..)? }
        }
        UDP => Transport::Datagram(segment.get(8..)?),
        _ => return None,
    };
    // Ends with a 0.
    if find(&parts, PREFIX).is_some_and(|prefix| prefix.strip_suffix(&[0]) == Some(LOOKUP.as_bytes())) {
        let Transport::Datagram(answer) = transport else { return None };
        return Some(Copied::Lookup { device: address(16), answer });
    }
    // Its length (u16, big endian), 2 bytes of padding, and the address in 8.
    let from = find(&parts, HARDWARE_ADDRESS).filter(|address| address.starts_with(&[0, 6]))?;
    let from = HardwareAddress(from.get(4..10)?.try_into().ok()?);
    let flow = Flow { protocol, device: (address(12), port(0)?), server: (address(16), port(2)?) };
    Some(Copied::Opening { from, flow, transport })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLET: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 10);
    const SERVER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 7);
    const WAN: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 4);

    fn nest(kind: u16, attributes: &[Vec<u8>]) -> Vec<u8> {
        attribute(0x8000 | kind, &attributes.concat())
    }

    fn tuple(kind: u16, protocol: u8, from: (Ipv4Addr, u16), to: (Ipv4Addr, u16)) -> Vec<u8> {
        let addresses = nest(1, &[attribute(1, &from.0.octets()), attribute(2, &to.0.octets())]);
        let ports = [attribute(1, &[protocol]), attribute(2, &from.1.to_be_bytes()), attribute(3, &to.1.to_be_bytes())];
        nest(kind, &[addresses, nest(2, &ports)])
    }

    /// A message of the type `kind` on the tablet's connection to the server, which the server's answers
    /// come back from to `back_to`.
    fn connection(kind: u16, protocol: u8, back_to: Ipv4Addr) -> Vec<u8> {
        let counters = |kind, bytes: u64| nest(kind, &[attribute(1, &[0; 8]), attribute(2, &bytes.to_be_bytes())]);
        let parts = [
            netfilter_header(AF_INET, 0).to_vec(),
            tuple(1, protocol, (TABLET, 40000), (SERVER, 443)),
            tuple(2, protocol, (SERVER, 443), (back_to, 40000)),
            attribute(8, &0x1234_u32.to_be_bytes()),
            counters(9, 1500),
            counters(10, 90_000),
        ];
        message(kind, 0, &parts.concat())
    }

    fn the_connection(internet: bool) -> Counted {
        let flow = Flow { protocol: TCP, device: (TABLET, 40000), server: (SERVER, 443) };
        Counted { flow, internet, mark: 0x1234, sent: 1500, received: 90_000 }
    }

    #[test]
    fn a_list_reads_as_its_connections_and_its_end() {
        let datagram = [
            connection(CONNECTION, TCP, WAN),
            connection(CONNECTION, TCP, TABLET),
            connection(CONNECTION, 1, WAN),
            message(DONE, 0, &[0; 4]),
        ];

        assert_eq!(
            told(&datagram.concat()),
            [Told::Open(the_connection(true)), Told::Open(the_connection(false)), Told::End],
            "one that keeps the device's address isn't to the internet, and one of ICMP isn't told"
        );
    }

    #[test]
    fn a_connection_that_closed_comes_with_what_it_carried() {
        assert_eq!(told(&connection(CONNECTION_CLOSED, TCP, WAN)), [Told::Closed(the_connection(true))]);
    }

    #[test]
    fn a_connection_the_kernel_didnt_count_carried_nothing() {
        let parts = [
            netfilter_header(AF_INET, 0).to_vec(),
            tuple(1, TCP, (TABLET, 40000), (SERVER, 443)),
            tuple(2, TCP, (SERVER, 443), (WAN, 40000)),
        ];

        let expected = Counted { mark: 0, sent: 0, received: 0, ..the_connection(true) };
        assert_eq!(told(&message(CONNECTION, 0, &parts.concat())), [Told::Open(expected)]);
    }

    #[test]
    fn a_refusal_carries_its_error_number_and_a_yes_none() {
        let answer = |number: i32| message(ANSWER, 0, &(-number).to_ne_bytes());

        assert_eq!(refusal(&answer(0)), Some(0));
        assert_eq!(refusal(&answer(16)), Some(16));
        assert_eq!(refusal(&connection(CONNECTION, TCP, WAN)), None);
        assert_eq!(told(&[answer(1), answer(0)].concat()), [Told::Refused(1)]);
    }

    const FROM: [u8; 12] = [0, 6, 0, 0, 2, 0, 0, 0, 0, 1, 0, 0];

    /// A packet from the tablet to the server, as the firewall copies it with the `prefix`, and with
    /// `transport` after the ports.
    fn a_packet(prefix: &str, protocol: u8, transport: &[u8]) -> Vec<u8> {
        let mut ip = vec![0x45, 0, 0, 0, 0, 0, 0, 0, 64, protocol, 0, 0];
        ip.extend(TABLET.octets());
        ip.extend(SERVER.octets());
        ip.extend(40000_u16.to_be_bytes());
        ip.extend(443_u16.to_be_bytes());
        ip.extend(transport);
        let prefix = [prefix.as_bytes(), &[0]].concat();
        let parts =
            [netfilter_header(AF_INET, 390).to_vec(), attribute(10, &prefix), attribute(8, &FROM), attribute(9, &ip)];
        message(PACKET, 0, &parts.concat())
    }

    #[test]
    fn a_copied_packet_reads_with_its_sender_its_connection_and_its_payload() {
        // The sequence number, the acknowledged one, a header of 6 words, the flags (SYN), and an option.
        let segment = [&[0, 0, 1, 0], &[0; 4][..], &[0x60, 2], &[0; 6], &[1; 4], b"hello"].concat();
        let datagram = [a_packet("", TCP, &segment), a_packet("", UDP, &[&[0; 4], &b"hi"[..]].concat())].concat();

        let (from, flow) = (HardwareAddress([2, 0, 0, 0, 0, 1]), the_connection(true).flow);
        let segment = Transport::Segment { sequence: 256, opens: true, payload: b"hello" };
        assert_eq!(
            copied(&datagram),
            [
                Copied::Opening { from, flow, transport: segment },
                Copied::Opening { from, flow: Flow { protocol: UDP, ..flow }, transport: Transport::Datagram(b"hi") },
            ]
        );
    }

    #[test]
    fn a_copied_dns_answer_reads_with_the_device_it_goes_to_whatever_port_it_is_from() {
        let answer = a_packet(LOOKUP, UDP, &[&[0; 4], &b"answer"[..]].concat());

        assert_eq!(copied(&answer), [Copied::Lookup { device: SERVER, answer: b"answer" }]);
    }

    #[test]
    fn a_packet_cut_short_is_none() {
        for transport in [&[0; 3][..], &[0; 9]] {
            assert_eq!(copied(&a_packet("", TCP, transport)), []);
        }
    }
}
