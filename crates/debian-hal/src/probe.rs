//! The probe (pure): another router on a served port, such as an old router left on the LAN side.
//!
//! A served port is in the LAN bridge, so no DHCP client runs on it. The HAL asks for an address
//! itself instead: every [`ASK_EVERY`] it sends a DHCPDISCOVER out of each served port, and reads
//! the offers that come back. It never sends a DHCPREQUEST, so it never takes the lease, and
//! nothing of an offer is configured on the box: no address, no route, no DNS server. What it heard
//! is reported upstream as that port's lease ([`crate::upstream`]), so the core names the other
//! router on the check page.
//!
//! It asks too, every [`crate::listening::ASK_EVERY`], on each port the HAL is listening on, in the
//! bridge or not, so that another router there is heard before the port is served
//! ([`crate::listening`]).
//!
//! Its socket ([`crate::packet`]) sees every frame on the box, and the box's own DHCP server sends
//! offers on the bridge too, to the devices asking it. So an offer counts only when it answers the
//! probe (it is for the hardware address of a port it asks on), it came in on such a port, and
//! neither its sender's hardware address nor its server's address is the box's own
//! ([`Look::port_of`]).
//!
//! Here: [`offer`] reads a frame, [`discover`] makes one, [`Look`] tells which offers count, and
//! [`Heard`] remembers them for a while.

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

/// The DHCPOFFER in an Ethernet `frame`, as the probe's socket reads it; `None` for any other
/// frame, or one it can't read.
pub fn offer(frame: &[u8]) -> Option<Offer> {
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
    if message.opcode() != Opcode::BootReply || message.opts().msg_type() != Some(MessageType::Offer) {
        return None;
    }
    if message.hlen() != 6 {
        return None;
    }
    let client = HardwareAddress(message.chaddr().get(..6)?.try_into().ok()?);
    let server = match message.opts().get(OptionCode::ServerIdentifier) {
        Some(DhcpOption::ServerIdentifier(server)) => *server,
        _ => sender,
    };
    let gateway = match message.opts().get(OptionCode::Router) {
        Some(DhcpOption::Router(routers)) => routers.first().copied(),
        _ => None,
    };
    Some(Offer { source, client, server, address: message.yiaddr(), gateway })
}

/// The smallest DHCP message some servers take, as BOOTP had it.
const SMALLEST_MESSAGE: usize = 300;

/// A DHCPDISCOVER from `from`, as a whole Ethernet frame to everyone on the link: transaction
/// `xid`, asking for the reply to be broadcast too, so it comes back whatever the client's
/// address. It asks for the subnet mask, the router and the DNS servers, as a DHCP client does.
pub fn discover(from: HardwareAddress, xid: u32) -> Vec<u8> {
    let none = Ipv4Addr::UNSPECIFIED;
    let mut message = Message::new_with_id(xid, none, none, none, none, &from.0);
    message.set_flags(Flags::default().set_broadcast());
    message.opts_mut().insert(DhcpOption::MessageType(MessageType::Discover));
    message.opts_mut().insert(DhcpOption::ParameterRequestList(vec![
        OptionCode::SubnetMask,
        OptionCode::Router,
        OptionCode::DomainNameServer,
    ]));
    let mut dhcp = message.to_vec().expect("a DHCPDISCOVER encodes");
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
        }
    }

    /// Whether the HAL refuses `renewal`, which came in on the interface `index` ([`crate::renewal`]):
    /// when it came in on a served port, from someone other than the box, to a server that is none of
    /// the box's addresses. Gives the port, and the hardware address to refuse it from: the box's on
    /// the LAN.
    pub fn refuses(&self, index: u32, renewal: &Renewal) -> Option<(u32, HardwareAddress)> {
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
