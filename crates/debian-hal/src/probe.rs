//! The probe (pure): another router on a served port, such as an old router left on the LAN side.
//!
//! A served port is in the LAN bridge, so no DHCP client runs on it. The HAL asks for an address
//! itself instead: every [`ASK_EVERY`] it sends a DHCPDISCOVER out of each served port, and reads
//! the offers that come back. On its own it never sends a DHCPREQUEST, so it never takes the lease,
//! and nothing of an offer is configured on the box: no address, no route, no DNS server. What it
//! heard is reported upstream as that port's lease ([`crate::upstream`]), so the core names the
//! other router. The HAL takes a lease itself only where the DHCP area has it hold an address in
//! that router's range ([`crate::holding`], #318), with [`request`], and reads the answer with
//! [`answer`].
//!
//! It asks too, every [`crate::listening::ASK_EVERY`], on each port the HAL is listening on, in the
//! bridge or not, so that another router there is heard before the port is served
//! ([`crate::listening`]).
//!
//! **On each VLAN the appliance uses** (#319), before Activate, the DHCP area lists the VLANs to
//! listen on (`listen_vlans`), and the probe asks on each served port on each of them too, tagged
//! ([`tagged`]), as that port, every [`ASK_EVERY`]: out of the port itself, never through the bridge,
//! so that the answer tells the port, and the box's own DHCP server, behind the bridge, never sees
//! the request. Its socket tells each frame's VLAN tag (`PACKET_AUXDATA`), so an offer that comes back
//! tagged is that VLAN's ([`OnVlans`]), never the port's lease. Each server heard there is reported
//! ([`wrenway_hal::VlanServers`]) until it hasn't answered for [`FORGET_AFTER`].
//!
//! Its socket ([`crate::packet`]) sees every frame on the box, and the box's own DHCP server sends
//! offers on the bridge too, to the devices asking it. So an offer counts only when it answers the
//! probe (it is for the hardware address of a port it asks on), it came in on such a port, and
//! neither its sender's hardware address nor its server's address is the box's own
//! ([`Look::port_of`]).
//!
//! Here: [`offer`] reads a frame, [`discover`] makes one, [`Look`] tells which offers count, and
//! [`Heard`] and [`OnVlans`] remember them for a while.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    net::Ipv4Addr,
    str::FromStr,
    time::{Duration, Instant},
};

use dhcproto::{
    Decodable, Decoder, Encodable,
    v4::{DhcpOption, Flags, Message, MessageType, Opcode, OptionCode},
};

use crate::{ports::Port, readback::ip, render::BRIDGE, renewal::Renewal};

/// How often the probe asks on each served port. It asks at once too when the bridge changes.
pub const ASK_EVERY: Duration = Duration::from_secs(10);

/// How long an offer stands without another: three rounds of asking, and a little more. A router
/// unplugged is reported gone after it.
pub const FORGET_AFTER: Duration = Duration::from_secs(35);

/// An Ethernet hardware address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct HardwareAddress(pub [u8; 6]);

impl FromStr for HardwareAddress {
    type Err = String;

    /// As `ip` lists it: `02:00:00:00:00:04`.
    fn from_str(s: &str) -> Result<Self, String> {
        let octets: Vec<u8> =
            s.split(':').map(|o| u8::from_str_radix(o, 16)).collect::<Result<_, _>>().map_err(|_| s.to_string())?;
        Ok(HardwareAddress(octets.try_into().map_err(|_| s.to_string())?))
    }
}

impl fmt::Display for HardwareAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}")
    }
}

/// A DHCPOFFER, as the probe reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// Who sent the frame.
    pub source: HardwareAddress,
    /// Whom it offers an address to.
    pub client: HardwareAddress,
    /// The DHCP server: its server identifier, or the sender's address when it names none.
    pub server: Ipv4Addr,
    /// The address it offers.
    pub address: Ipv4Addr,
    /// The first router it names, if any.
    pub gateway: Option<Ipv4Addr>,
}

const ETHERNET: usize = 14;
const IPV4: [u8; 2] = [0x08, 0x00];
const UDP: u8 = 17;
const SERVER_PORT: u16 = 67;
const CLIENT_PORT: u16 = 68;

/// The DHCP server's reply in an Ethernet `frame`, as the probe's socket reads it: its type, the
/// message, and who sent the frame, by its hardware and its IPv4 address; `None` for any other frame,
/// or one it can't read.
fn reply(frame: &[u8]) -> Option<(MessageType, Message, HardwareAddress, Ipv4Addr)> {
    let (ethernet, packet) = frame.split_at_checked(ETHERNET)?;
    if ethernet[12..14] != IPV4 {
        return None;
    }
    let source = HardwareAddress(ethernet[6..12].try_into().ok()?);
    let header = usize::from(packet.first()? & 0x0f) * 4;
    let total = usize::from(u16::from_be_bytes([*packet.get(2)?, *packet.get(3)?]));
    // Version 4, UDP, and the whole of it: no fragment. A short frame is padded, so only the total
    // length counts.
    let fragment = u16::from_be_bytes([*packet.get(6)?, *packet.get(7)?]) & 0x3fff != 0;
    if packet[0] >> 4 != 4 || header < 20 || total < header + 8 || packet.get(9) != Some(&UDP) || fragment {
        return None;
    }
    let packet = packet.get(..total)?;
    let sender = Ipv4Addr::from(<[u8; 4]>::try_from(&packet[12..16]).ok()?);
    let udp = &packet[header..];
    if u16::from_be_bytes([udp[2], udp[3]]) != CLIENT_PORT {
        return None;
    }
    let message = Message::decode(&mut Decoder::new(&udp[8..])).ok()?;
    if message.opcode() != Opcode::BootReply || message.hlen() != 6 {
        return None;
    }
    Some((message.opts().msg_type()?, message, source, sender))
}

/// The hardware address a reply is for (`chaddr`).
fn client_of(message: &Message) -> Option<HardwareAddress> {
    Some(HardwareAddress(message.chaddr().get(..6)?.try_into().ok()?))
}

/// The DHCP server a reply names: its server identifier, or the sender's address when it names none.
fn server_of(message: &Message, sender: Ipv4Addr) -> Ipv4Addr {
    match message.opts().get(OptionCode::ServerIdentifier) {
        Some(DhcpOption::ServerIdentifier(server)) => *server,
        _ => sender,
    }
}

/// The DHCPOFFER in an Ethernet `frame`, as the probe's socket reads it; `None` for any other
/// frame, or one it can't read.
pub fn offer(frame: &[u8]) -> Option<Offer> {
    let (kind, message, source, sender) = reply(frame)?;
    if kind != MessageType::Offer {
        return None;
    }
    let gateway = match message.opts().get(OptionCode::Router) {
        Some(DhcpOption::Router(routers)) => routers.first().copied(),
        _ => None,
    };
    let server = server_of(&message, sender);
    Some(Offer { source, client: client_of(&message)?, server, address: message.yiaddr(), gateway })
}

/// A DHCP server's answer to a request for an address ([`request`]): a lease (a DHCPACK) or a
/// refusal (a DHCPNAK).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    /// Whether it leases the address.
    pub leased: bool,
    /// The request's transaction.
    pub xid: u32,
    /// Whom it answers.
    pub client: HardwareAddress,
    /// The DHCP server: its server identifier, or the sender's address when it names none.
    pub server: Ipv4Addr,
    /// The address it leases.
    pub address: Ipv4Addr,
    /// The subnet mask it names, as a prefix length.
    pub prefix: Option<u8>,
    /// How long the lease lasts, in seconds.
    pub seconds: Option<u32>,
}

/// The DHCPACK or DHCPNAK in an Ethernet `frame`; `None` for any other frame, or one it can't read.
pub fn answer(frame: &[u8]) -> Option<Answer> {
    let (kind, message, _, sender) = reply(frame)?;
    let leased = match kind {
        MessageType::Ack => true,
        MessageType::Nak => false,
        _ => return None,
    };
    let prefix = match message.opts().get(OptionCode::SubnetMask) {
        Some(DhcpOption::SubnetMask(mask)) => Some(u32::from(*mask).leading_ones() as u8),
        _ => None,
    };
    let seconds = match message.opts().get(OptionCode::AddressLeaseTime) {
        Some(DhcpOption::AddressLeaseTime(seconds)) => Some(*seconds),
        _ => None,
    };
    Some(Answer {
        leased,
        xid: message.xid(),
        client: client_of(&message)?,
        server: server_of(&message, sender),
        address: message.yiaddr(),
        prefix,
        seconds,
    })
}

/// The smallest DHCP message some servers take, as BOOTP had it.
const SMALLEST_MESSAGE: usize = 300;

/// A DHCPDISCOVER from `from`, as a whole Ethernet frame to everyone on the link: transaction
/// `xid`, asking for the reply to be broadcast too, so it comes back whatever the client's
/// address. It asks for the subnet mask, the router and the DNS servers, as a DHCP client does.
pub fn discover(from: HardwareAddress, xid: u32) -> Vec<u8> {
    broadcast(from, xid, MessageType::Discover, |_| {})
}

/// A DHCPREQUEST from `from` for `address` from `server`, as a client sends it once it has the
/// server's offer (RFC 2131, SELECTING): transaction `xid`, the address and the server named in its
/// options, to everyone on the link, asking for the answer to be broadcast. The HAL asks so to renew
/// the lease too ([`crate::holding`]): a server leases the address it holds for the client again.
pub fn request(from: HardwareAddress, xid: u32, address: Ipv4Addr, server: Ipv4Addr) -> Vec<u8> {
    broadcast(from, xid, MessageType::Request, |message| {
        message.opts_mut().insert(DhcpOption::RequestedIpAddress(address));
        message.opts_mut().insert(DhcpOption::ServerIdentifier(server));
    })
}

/// A DHCP message of `kind` from `from`, as a whole Ethernet frame to everyone on the link, with
/// whatever `more` adds to it.
fn broadcast(from: HardwareAddress, xid: u32, kind: MessageType, more: impl FnOnce(&mut Message)) -> Vec<u8> {
    let none = Ipv4Addr::UNSPECIFIED;
    let mut message = Message::new_with_id(xid, none, none, none, none, &from.0);
    message.set_flags(Flags::default().set_broadcast());
    message.opts_mut().insert(DhcpOption::MessageType(kind));
    message.opts_mut().insert(DhcpOption::ParameterRequestList(vec![
        OptionCode::SubnetMask,
        OptionCode::Router,
        OptionCode::DomainNameServer,
    ]));
    more(&mut message);
    let mut dhcp = message.to_vec().expect("a DHCP message encodes");
    if dhcp.len() < SMALLEST_MESSAGE {
        dhcp.resize(SMALLEST_MESSAGE, 0);
    }

    let udp_length = 8 + dhcp.len();
    let total = 20 + udp_length;
    let mut frame = Vec::with_capacity(ETHERNET + total);
    frame.extend_from_slice(&[0xff; 6]);
    frame.extend_from_slice(&from.0);
    frame.extend_from_slice(&IPV4);
    let mut ip = [0u8; 20];
    ip[0] = 0x45;
    ip[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    ip[8] = 64;
    ip[9] = UDP;
    ip[16..20].copy_from_slice(&Ipv4Addr::BROADCAST.octets());
    let checksum = checksum(&ip);
    ip[10..12].copy_from_slice(&checksum.to_be_bytes());
    frame.extend_from_slice(&ip);
    frame.extend_from_slice(&CLIENT_PORT.to_be_bytes());
    frame.extend_from_slice(&SERVER_PORT.to_be_bytes());
    frame.extend_from_slice(&(udp_length as u16).to_be_bytes());
    // No UDP checksum, which IPv4 allows.
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&dhcp);
    frame
}

/// `frame`, a whole Ethernet frame, tagged with `vlan` (an 802.1Q tag, priority 0), as a trunk
/// carries it.
pub fn tagged(frame: &[u8], vlan: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(frame.len() + 4);
    out.extend_from_slice(&frame[..12]);
    out.extend_from_slice(&[0x81, 0x00]);
    out.extend_from_slice(&(vlan & 0x0fff).to_be_bytes());
    out.extend_from_slice(&frame[12..]);
    out
}

/// The VLAN a frame's tag (its TCI, as the socket tells it) names; `None` for an untagged frame, or
/// one with a priority tag only (VLAN 0).
pub fn vlan_of(tag: Option<u16>) -> Option<u16> {
    tag.map(|tci| tci & 0x0fff).filter(|vlan| *vlan != 0)
}

/// The Internet checksum of an IPv4 header.
fn checksum(header: &[u8]) -> u16 {
    let mut sum: u32 = header.chunks(2).map(|w| u32::from(u16::from_be_bytes([w[0], w[1]]))).sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// What the probe goes by between two rounds of asking: the ports it asks on, the served ones and
/// those the HAL listens on, and the box's own addresses, from `ip -j address show`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    /// Each port the probe asks on, by its interface's index: its number and its hardware address.
    asked: BTreeMap<u32, (u32, HardwareAddress)>,
    /// The ports among them the HAL listens on, by number.
    listening: BTreeSet<u32>,
    /// Every hardware address of the box.
    own_hardware: BTreeSet<HardwareAddress>,
    /// Every IPv4 address of the box.
    own_addresses: BTreeSet<Ipv4Addr>,
    /// Each served port, in the LAN bridge, by its interface's index: its number.
    served: BTreeMap<u32, u32>,
    /// The LAN bridge's hardware address: the box's on the LAN.
    lan_hardware: Option<HardwareAddress>,
    /// Whether the DHCP area has the box answer nobody on the LAN untagged: another DHCP server is
    /// there before Activate (#318), so a renewal with it is that server's to answer.
    quiet: bool,
}

impl Look {
    /// The ports among `ports` the probe asks on, those in the LAN bridge and those in `listening`
    /// ([`crate::listening`]) in the bridge or not, and the box's own addresses, by the `links`
    /// listed now.
    pub fn new(ports: &[Port], links: &[ip::Link], listening: &[u32]) -> Self {
        let hardware = |l: &ip::Link| l.hardware_address.as_deref().and_then(|a| a.parse().ok());
        let asked: BTreeMap<_, _> = links
            .iter()
            .filter_map(|l| {
                let port = ports.iter().find(|p| p.interface.as_ref() == Some(&l.name))?;
                let served = l.master.as_deref() == Some(BRIDGE);
                if !served && !listening.contains(&port.number) {
                    return None;
                }
                Some((l.index, (port.number, hardware(l)?)))
            })
            .collect();
        Look {
            listening: asked.values().map(|(port, _)| *port).filter(|p| listening.contains(p)).collect(),
            asked,
            own_hardware: links.iter().filter_map(hardware).collect(),
            own_addresses: links.iter().flat_map(|l| l.ipv4.iter().map(|(a, _)| *a)).collect(),
            served: links
                .iter()
                .filter(|l| l.master.as_deref() == Some(BRIDGE))
                .filter_map(|l| Some((l.index, ports.iter().find(|p| p.interface.as_ref() == Some(&l.name))?.number)))
                .collect(),
            lan_hardware: links.iter().find(|l| l.name == BRIDGE).and_then(hardware),
            quiet: false,
        }
    }

    /// The same, refusing no renewal while the DHCP area has the box answer nobody on the LAN
    /// untagged (`quiet`, #318): another DHCP server is there, whose renewals are its own.
    pub fn quiet(self, quiet: bool) -> Self {
        Look { quiet, ..self }
    }

    /// Port `port`'s interface index and hardware address, when the probe asks there.
    pub fn port(&self, port: u32) -> Option<(u32, HardwareAddress)> {
        self.asked.iter().find(|(_, (number, _))| *number == port).map(|(index, (_, hardware))| (*index, *hardware))
    }

    /// The port an `answer` to the HAL's own request came in on, the interface `index`: one it asks
    /// on, the answer being for that port's hardware address ([`crate::holding`]).
    pub fn asked_on(&self, index: u32, answer: &Answer) -> Option<u32> {
        let (port, hardware) = self.asked.get(&index)?;
        (*hardware == answer.client).then_some(*port)
    }

    /// Whether `port` is served now: in the LAN bridge.
    pub fn served(&self, port: u32) -> bool {
        self.served.values().any(|p| *p == port)
    }

    /// Whether the HAL refuses `renewal`, which came in on the interface `index` ([`crate::renewal`]):
    /// when it came in on a served port, from someone other than the box, to a server that is none of
    /// the box's addresses, unless the box answers nobody on the LAN untagged ([`Look::quiet`]). Gives
    /// the port, and the hardware address to refuse it from: the box's on the LAN.
    pub fn refuses(&self, index: u32, renewal: &Renewal) -> Option<(u32, HardwareAddress)> {
        if self.quiet {
            return None;
        }
        let port = self.served.get(&index)?;
        let from = self.lan_hardware?;
        let foreign = !self.own_addresses.contains(&renewal.server) && !self.own_hardware.contains(&renewal.source);
        foreign.then_some((*port, from))
    }

    /// Where the probe asks, and as whom: each port's interface index and hardware address. Every
    /// port it asks on when `all`, and otherwise only those the HAL listens on, which it asks on
    /// every [`crate::listening::ASK_EVERY`].
    pub fn asking(&self, all: bool) -> impl Iterator<Item = (u32, HardwareAddress)> + '_ {
        self.asked
            .iter()
            .filter(move |(_, (port, _))| all || self.listening.contains(port))
            .map(|(index, (_, hardware))| (*index, *hardware))
    }

    /// Where the probe asks tagged, on each VLAN it listens on (#319), and as whom: each served port's
    /// interface index and hardware address. Never a port outside the bridge, so never the WAN.
    pub fn asking_tagged(&self) -> impl Iterator<Item = (u32, HardwareAddress)> + '_ {
        self.served.keys().filter_map(|index| Some((*index, self.asked.get(index)?.1)))
    }

    /// The ports the probe asks on, by number.
    pub fn ports(&self) -> Vec<u32> {
        self.asked.values().map(|(port, _)| *port).collect()
    }

    /// The port that `offer`, which came in on the interface `index`, finds another router on:
    /// when it came in on a port the probe asks on, answers the probe, and isn't the box's own.
    pub fn port_of(&self, index: u32, offer: &Offer) -> Option<u32> {
        let (port, _) = self.asked.get(&index)?;
        let answers_the_probe = self.asked.values().any(|(_, hardware)| *hardware == offer.client);
        let the_boxs_own = self.own_hardware.contains(&offer.source) || self.own_addresses.contains(&offer.server);
        (answers_the_probe && !the_boxs_own).then_some(*port)
    }
}

/// The offer each port heard last, and when.
#[derive(Debug, Clone, Default)]
pub struct Heard(BTreeMap<u32, (Offer, Instant)>);

impl Heard {
    /// `port` heard `offer` `at`.
    pub fn heard(&mut self, port: u32, offer: Offer, at: Instant) {
        self.0.insert(port, (offer, at));
    }

    /// Forgets what every port but those in `up` heard: what a port heard before its link went
    /// down no longer stands. A port that left the bridge keeps what it heard until networkd's
    /// client holds a lease there, which then counts first ([`crate::upstream`]), so the core never
    /// sees its router go away in between.
    pub fn keep_only(&mut self, up: &[u32]) {
        self.0.retain(|port, _| up.contains(port));
    }

    /// The offer each port heard within [`FORGET_AFTER`] of `now`.
    pub fn offers(&self, now: Instant) -> BTreeMap<u32, Offer> {
        self.0
            .iter()
            .filter(|(_, (_, at))| now.saturating_duration_since(*at) < FORGET_AFTER)
            .map(|(port, (offer, _))| (*port, *offer))
            .collect()
    }
}

/// What the probe hears tagged (#319): the VLANs the DHCP area has it listen on, and the offer each
/// port heard last on each, and when.
#[derive(Debug, Clone, Default)]
pub struct OnVlans {
    vlans: Vec<u16>,
    heard: BTreeMap<(u32, u16), (Offer, Instant)>,
}

impl OnVlans {
    /// The DHCP area as handed: the VLANs to listen on. Whether they changed. What was heard on any
    /// other is forgotten.
    pub fn handed(&mut self, vlans: &[u16]) -> bool {
        self.heard.retain(|(_, vlan), _| vlans.contains(vlan));
        let changed = self.vlans != vlans;
        self.vlans = vlans.to_vec();
        changed
    }

    /// The VLANs to listen on.
    pub fn vlans(&self) -> &[u16] {
        &self.vlans
    }

    /// `port` heard `offer` on `vlan` `at`; nothing on a VLAN it doesn't listen on.
    pub fn heard(&mut self, port: u32, vlan: u16, offer: Offer, at: Instant) {
        if self.vlans.contains(&vlan) {
            self.heard.insert((port, vlan), (offer, at));
        }
    }

    /// Forgets what every port but those in `up` heard, as [`Heard::keep_only`] does.
    pub fn keep_only(&mut self, up: &[u32]) {
        self.heard.retain(|(port, _), _| up.contains(port));
    }

    /// Each server heard within [`FORGET_AFTER`] of `now`, by port and VLAN.
    pub fn report(&self, now: Instant) -> wrenway_hal::VlanServers {
        let servers = self
            .heard
            .iter()
            .filter(|(_, (_, at))| now.saturating_duration_since(*at) < FORGET_AFTER)
            .map(|((port, vlan), (offer, _))| wrenway_hal::VlanServer {
                port: *port,
                vlan: *vlan,
                hardware_address: offer.source.to_string(),
            })
            .collect();
        wrenway_hal::VlanServers { servers }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::ports;

    /// Recorded in the behaviour suite with `tcpdump -xx` on the served ports (hardware addresses
    /// replaced): another router's offer answering the probe on port 3 (dnsmasq, which serves
    /// `192.0.2.0/24` from `192.0.2.1`), and the box's own DHCP server's offer to a device on the
    /// LAN, going out of port 2.
    const FOREIGN: &str = include_str!("../testdata/dhcp-offer-foreign.hex");
    const OWN: &str = include_str!("../testdata/dhcp-offer-own.hex");
    /// What `ip -j address show` listed meanwhile, with ports 2 and 3 in the bridge.
    const LINKS: &str = include_str!("../testdata/ip-addr-probing.json");

    /// The frame in `tcpdump -xx`'s output, without its offsets and the comment lines.
    fn frame(hex: &str) -> Vec<u8> {
        let digits: String = hex
            .lines()
            .filter(|line| !line.starts_with('#'))
            .flat_map(|line| line.split_whitespace().filter(|word| !word.ends_with(':')))
            .collect();
        (0..digits.len()).step_by(2).map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap()).collect()
    }

    fn hw(text: &str) -> HardwareAddress {
        text.parse().unwrap()
    }

    fn ip(text: &str) -> Ipv4Addr {
        text.parse().unwrap()
    }

    fn look() -> Look {
        listening_on(&[])
    }

    /// The same, while the HAL listens on `listening`.
    fn listening_on(listening: &[u32]) -> Look {
        Look::new(&ports(), &ip::links(LINKS).unwrap(), listening)
    }

    /// The interface index of `name` in [`LINKS`].
    fn index(name: &str) -> u32 {
        ip::links(LINKS).unwrap().iter().find(|l| l.name == name).unwrap().index
    }

    #[test]
    fn another_routers_offer_reads_with_its_server_the_address_and_the_gateway() {
        let offer = offer(&frame(FOREIGN)).expect("an offer");

        assert_eq!(offer.client, hw("02:00:00:00:00:04"), "the probe on port 3 asked");
        assert_eq!(offer.server, ip("192.0.2.1"));
        assert_eq!(offer.gateway, Some(ip("192.0.2.1")));
        assert_eq!(offer.address, ip("192.0.2.152"));
        assert_eq!(offer.source, hw("02:00:00:00:01:01"));
    }

    #[test]
    fn another_routers_offer_on_a_served_port_finds_it_on_that_port() {
        let foreign = offer(&frame(FOREIGN)).unwrap();

        assert_eq!(look().port_of(index("wp3"), &foreign), Some(3));
        assert_eq!(look().port_of(index("wp2"), &foreign), Some(2), "the same router seen from port 2");
    }

    #[test]
    fn the_boxs_own_offer_reads_too_but_finds_no_other_router() {
        let own = offer(&frame(OWN)).expect("an offer");
        let answering_the_probe = Offer { client: hw("02:00:00:00:00:03"), ..own };

        assert_eq!(own.server, ip("192.168.37.1"));
        assert_eq!(own.source, hw("02:00:00:00:00:06"));
        assert_eq!(look().port_of(index("wp2"), &own), None);
        assert_eq!(look().port_of(index("wp2"), &answering_the_probe), None, "two ports on one switch");
    }

    #[test]
    fn an_offer_counts_only_on_a_served_port_answering_the_probe_and_from_someone_else() {
        let foreign = offer(&frame(FOREIGN)).unwrap();
        let to_a_device = Offer { client: hw("02:00:00:00:00:31"), ..foreign };
        let sent_by_the_box = Offer { source: hw("02:00:00:00:00:06"), ..foreign };
        let from_the_boxs_address = Offer { server: ip("192.168.37.1"), ..foreign };

        assert_eq!(look().port_of(index("wp1"), &foreign), None, "port 1 isn't served, nor listened on");
        assert_eq!(look().port_of(index("lan"), &foreign), None, "the bridge is no port");
        assert_eq!(look().port_of(index("wp3"), &to_a_device), None);
        assert_eq!(look().port_of(index("wp3"), &sent_by_the_box), None);
        assert_eq!(look().port_of(index("wp3"), &from_the_boxs_address), None);
    }

    /// A device's renewal of an address in `192.0.2.0/24`, to `server`, as the probe's socket reads it.
    fn renewal_to(server: &str, from: &str) -> Renewal {
        let frame = crate::renewal::tests::request(from, "192.0.2.150", server, "02:00:00:00:01:01");
        crate::renewal::renewal(&frame).unwrap()
    }

    #[test]
    fn a_renewal_on_a_served_port_to_a_server_the_box_isnt_is_refused_from_the_boxs_lan_address() {
        let to_an_old_router = renewal_to("192.0.2.1", "02:00:00:00:00:21");
        // The box's LAN bridge, `lan`, has 02:00:00:00:00:06 in the recorded listing.
        let lan = hw("02:00:00:00:00:06");

        assert_eq!(look().refuses(index("wp2"), &to_an_old_router), Some((2, lan)));
        assert_eq!(look().refuses(index("wp3"), &to_an_old_router), Some((3, lan)));
        assert_eq!(look().refuses(index("wp1"), &to_an_old_router), None, "port 1 isn't served");
        assert_eq!(listening_on(&[1]).refuses(index("wp1"), &to_an_old_router), None, "listened on, not served");
        assert_eq!(look().refuses(index("lan"), &to_an_old_router), None, "the bridge is no port");
    }

    #[test]
    fn while_another_dhcp_server_is_on_the_lan_before_activate_no_renewal_is_refused() {
        let to_that_server = renewal_to("192.0.2.1", "02:00:00:00:00:21");

        assert_eq!(look().quiet(true).refuses(index("wp2"), &to_that_server), None);
    }

    #[test]
    fn a_dhcp_servers_lease_and_refusal_read_with_the_transaction_the_address_and_how_long() {
        let laptop = hw("02:00:00:00:00:04");
        let ack = with_type(&request(laptop, 7, ip("192.168.1.152"), ip("192.168.1.1")), MessageType::Ack, |m| {
            m.set_yiaddr(ip("192.168.1.152"));
            m.opts_mut().insert(DhcpOption::SubnetMask(ip("255.255.255.0")));
            m.opts_mut().insert(DhcpOption::AddressLeaseTime(120));
        });
        let nak = with_type(&request(laptop, 8, ip("192.168.1.152"), ip("192.168.1.1")), MessageType::Nak, |_| {});

        let ack = answer(&ack).expect("a lease");
        assert_eq!(
            ack,
            Answer {
                leased: true,
                xid: 7,
                client: laptop,
                server: ip("192.168.1.1"),
                address: ip("192.168.1.152"),
                prefix: Some(24),
                seconds: Some(120)
            }
        );
        assert_eq!(answer(&nak).map(|a| (a.leased, a.xid)), Some((false, 8)));
        assert_eq!(answer(&frame(FOREIGN)), None, "an offer is neither");
        assert_eq!(offer(&frame(FOREIGN)).map(|o| o.client), Some(hw("02:00:00:00:00:04")));
    }

    /// The request in `frame` turned into a server's reply of `kind` (BOOTREPLY, from the server's
    /// port to the client's), with whatever `more` sets.
    fn with_type(frame: &[u8], kind: MessageType, more: impl FnOnce(&mut Message)) -> Vec<u8> {
        let mut message = Message::decode(&mut Decoder::new(&frame[42..])).unwrap();
        message.set_opcode(Opcode::BootReply);
        message.opts_mut().insert(DhcpOption::MessageType(kind));
        more(&mut message);
        let dhcp = message.to_vec().unwrap();
        let mut out = frame[..42].to_vec();
        let total = (20 + 8 + dhcp.len()) as u16;
        out[16..18].copy_from_slice(&total.to_be_bytes());
        out[34..36].copy_from_slice(&SERVER_PORT.to_be_bytes());
        out[36..38].copy_from_slice(&CLIENT_PORT.to_be_bytes());
        out[38..40].copy_from_slice(&((8 + dhcp.len()) as u16).to_be_bytes());
        out[26..30].copy_from_slice(&ip("192.168.1.1").octets());
        out.extend_from_slice(&dhcp);
        out
    }

    #[test]
    fn a_request_names_the_address_and_the_server_and_asks_for_a_broadcast_answer() {
        let frame = request(hw("02:00:00:00:00:04"), 9, ip("192.168.1.152"), ip("192.168.1.1"));

        let message = Message::decode(&mut Decoder::new(&frame[42..])).unwrap();
        assert_eq!(message.opts().msg_type(), Some(MessageType::Request));
        assert_eq!(message.xid(), 9);
        assert!(message.flags().broadcast());
        assert_eq!(
            message.opts().get(OptionCode::RequestedIpAddress),
            Some(&DhcpOption::RequestedIpAddress(ip("192.168.1.152")))
        );
        assert_eq!(
            message.opts().get(OptionCode::ServerIdentifier),
            Some(&DhcpOption::ServerIdentifier(ip("192.168.1.1")))
        );
        assert_eq!(checksum(&frame[14..34]), 0, "a valid IPv4 header");
    }

    #[test]
    fn a_renewal_to_one_of_the_boxs_addresses_is_dnsmasqs_and_the_boxs_own_is_never_refused() {
        assert_eq!(look().refuses(index("wp2"), &renewal_to("192.168.37.1", "02:00:00:00:00:21")), None, "the LAN's");
        assert_eq!(look().refuses(index("wp2"), &renewal_to("198.51.100.108", "02:00:00:00:00:21")), None, "the WAN's");
        assert_eq!(look().refuses(index("wp2"), &renewal_to("192.0.2.1", "02:00:00:00:00:03")), None, "the box's own");
    }

    #[test]
    fn the_probe_asks_on_each_served_port_as_that_port() {
        let look = look();

        assert_eq!(look.ports(), [2, 3]);
        assert_eq!(
            look.asking(true).collect::<Vec<_>>(),
            [(index("wp2"), hw("02:00:00:00:00:03")), (index("wp3"), hw("02:00:00:00:00:04"))]
        );
        assert_eq!(look.asking(false).count(), 0, "it listens on none of them");
    }

    #[test]
    fn the_probe_asks_on_each_port_the_hal_listens_on_every_round_in_the_bridge_or_not() {
        let look = listening_on(&[1, 3]);
        let foreign = offer(&frame(FOREIGN)).unwrap();
        let to_port_1 = Offer { client: hw("02:00:00:00:00:02"), ..foreign };

        assert_eq!(look.ports(), [1, 2, 3]);
        assert_eq!(
            look.asking(false).collect::<Vec<_>>(),
            [(index("wp1"), hw("02:00:00:00:00:02")), (index("wp3"), hw("02:00:00:00:00:04"))]
        );
        assert_eq!(look.asking(true).count(), 3);
        assert_eq!(look.port_of(index("wp1"), &to_port_1), Some(1), "port 1 is outside the bridge");
    }

    #[test]
    fn the_probe_asks_tagged_only_on_the_served_ports() {
        let look = listening_on(&[1]);

        assert_eq!(
            look.asking_tagged().collect::<Vec<_>>(),
            [(index("wp2"), hw("02:00:00:00:00:03")), (index("wp3"), hw("02:00:00:00:00:04"))],
            "not port 1, outside the bridge"
        );
    }

    #[test]
    fn a_tagged_discover_carries_its_vlan_and_reads_as_the_same_request_once_the_tag_is_off() {
        let untagged = discover(hw("02:00:00:00:00:04"), 7);
        let frame = tagged(&untagged, 20);

        assert_eq!(frame[12..16], [0x81, 0x00, 0x00, 20]);
        assert_eq!(frame.len(), untagged.len() + 4);
        assert_eq!([&frame[..12], &frame[16..]].concat(), untagged, "as the kernel hands it on");
        assert_eq!(
            (vlan_of(Some(20)), vlan_of(Some(0x2014)), vlan_of(Some(0x2000)), vlan_of(None)),
            (Some(20), Some(20), None, None)
        );
    }

    #[test]
    fn a_server_heard_on_a_vlan_is_reported_for_a_while_and_only_on_a_vlan_listened_on() {
        let offer = offer(&frame(FOREIGN)).unwrap();
        let start = Instant::now();
        let mut on_vlans = OnVlans::default();
        assert!(on_vlans.handed(&[10, 20]));
        assert!(!on_vlans.handed(&[10, 20]), "the same");
        on_vlans.heard(3, 20, offer, start);
        on_vlans.heard(3, 50, offer, start);
        on_vlans.heard(2, 10, offer, start);

        let report = on_vlans.report(start + ASK_EVERY);
        let server = |port, vlan| wrenway_hal::VlanServer { port, vlan, hardware_address: "02:00:00:00:01:01".into() };
        assert_eq!(report.servers, [server(2, 10), server(3, 20)], "nothing on VLAN 50");
        assert!(on_vlans.report(start + FORGET_AFTER).servers.is_empty(), "silent for a while");
        on_vlans.keep_only(&[3]);
        assert_eq!(on_vlans.report(start).servers, [server(3, 20)], "port 2's link went down");
        on_vlans.handed(&[]);
        assert!(on_vlans.report(start).servers.is_empty(), "from Activate on it listens on none");
    }

    #[test]
    fn any_other_frame_is_no_offer() {
        let foreign = frame(FOREIGN);
        let mut not_ipv4 = foreign.clone();
        not_ipv4[12] = 0x86;
        let mut to_the_server_port = foreign.clone();
        to_the_server_port[14 + 20 + 3] = 67;
        let mut a_fragment = foreign.clone();
        a_fragment[14 + 6] = 0x20;

        assert_eq!(offer(&not_ipv4), None);
        assert_eq!(offer(&to_the_server_port), None);
        assert_eq!(offer(&a_fragment), None);
        assert_eq!(offer(&foreign[..60]), None, "cut short");
        assert_eq!(offer(&discover(hw("02:00:00:00:00:04"), 7)), None, "a request");
    }

    #[test]
    fn a_discover_is_a_broadcast_from_the_port_that_a_server_reads() {
        let frame = discover(hw("02:00:00:00:00:04"), 0x1234_5678);

        assert_eq!(frame[..6], [0xff; 6]);
        assert_eq!(frame[6..12], hw("02:00:00:00:00:04").0);
        assert_eq!(checksum(&frame[14..34]), 0, "a valid IPv4 header");
        assert_eq!(u16::from_be_bytes([frame[16], frame[17]]) as usize, frame.len() - 14);
        let message = Message::decode(&mut Decoder::new(&frame[42..])).unwrap();
        assert_eq!(message.opcode(), Opcode::BootRequest);
        assert_eq!(message.opts().msg_type(), Some(MessageType::Discover));
        assert_eq!(message.xid(), 0x1234_5678);
        assert!(message.flags().broadcast());
        assert_eq!(message.chaddr()[..6], hw("02:00:00:00:00:04").0);
    }

    #[test]
    fn hardware_addresses_read_and_print_as_ip_lists_them() {
        assert_eq!(hw("02:00:00:00:0a:ff").to_string(), "02:00:00:00:0a:ff");
        assert!("02:00:00:00:00".parse::<HardwareAddress>().is_err());
        assert!("02:00:00:00:00:zz".parse::<HardwareAddress>().is_err());
    }

    #[test]
    fn an_offer_stands_for_a_while_and_only_while_its_ports_link_is_up() {
        let offer = offer(&frame(FOREIGN)).unwrap();
        let start = Instant::now();
        let mut heard = Heard::default();
        heard.heard(3, offer, start);
        heard.heard(2, offer, start);

        let soon = heard.offers(start + ASK_EVERY);
        let later = heard.offers(start + FORGET_AFTER);
        heard.keep_only(&[3]);

        assert_eq!(soon.keys().collect::<Vec<_>>(), [&2, &3]);
        assert!(later.is_empty());
        assert_eq!(heard.offers(start).keys().collect::<Vec<_>>(), [&3]);
    }
}
