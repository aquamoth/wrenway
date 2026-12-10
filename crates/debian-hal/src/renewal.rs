//! A renewal to a DHCP server the box isn't (pure, #188): a device on a served port that holds a
//! lease from another network (an old router, or the box's own LAN subnet before it moved: a live
//! box picks one each boot, and so does a factory reset) renews it by unicast to the server it came
//! from, whose address the box doesn't have. The frame reaches the box, addressed to the old
//! router's hardware address or to the box's own (which stays the same), but never dnsmasq: its
//! destination isn't one of the box's addresses, so the kernel routes it, or the bridge passes it
//! on, and nothing answers. dnsmasq, authoritative, would refuse it at once, but never sees it. A
//! client may then renew until its lease runs out, often a day, and one seen on hardware renewed
//! every 8 seconds long after its lease had, and never asked again.
//!
//! So the HAL refuses it itself, in that server's name: a DHCPNAK from the address the device
//! renewed to, naming it as the server (option 54), sent to the device's address and hardware
//! address. A client checks that a refusal comes from the server its lease came from
//! (systemd-networkd's, busybox's), and while renewing one listens on a socket bound to its own
//! address (systemd-networkd's, dhcpcd's), which no broadcast reaches: dnsmasq's refusal, broadcast
//! and in the box's name, would reach neither. The device then asks again from scratch, by
//! broadcast, and dnsmasq gives it a lease from the box within seconds.
//!
//! The box's LAN is the box's: the core serves a port only when no other DHCP server is heard there
//! (the probe, [`crate::probe`]), and dnsmasq is authoritative on it. So a renewal on a served port to
//! a server that isn't the box can't be answered by anyone else, and refusing it takes nothing
//! from anyone.
//!
//! Here: [`renewal`] reads a renewal from a frame the probe's socket heard ([`crate::packet`]), and
//! [`refusal`] makes the DHCPNAK that answers it. Which renewals the HAL refuses is
//! [`crate::probe::Look::refuses`]'s to say.
//!
//! The same socket hears every DHCP request to everyone, too, and [`asking`] tells a device that
//! asks again for an address from one that renews the one it holds (#182): a device plugged in
//! again, at another port of a switch maybe, asks again, and gets the address it had, which dnsmasq
//! signals as it signals a renewal. Only its request tells the two apart; dnsmasq tells neither its
//! lease signals nor a lease script what the client asked.
//!
//! Each request also says what DHCP client sent it (#224): its vendor class (option 60) and the
//! options it asks for, in its order (option 55), which tell the core what system the device likely
//! runs. dnsmasq hands neither on either, so [`asking`] reads them too.

use std::net::Ipv4Addr;

use dhcproto::{
    Decodable, Decoder, Encodable,
    v4::{DhcpOption, Message, MessageType, Opcode, OptionCode},
};

use wrenway_hal::DhcpClient;

use crate::probe::HardwareAddress;

const ETHERNET: usize = 14;
const IPV4: [u8; 2] = [0x08, 0x00];
const UDP: u8 = 17;
const SERVER_PORT: u16 = 67;
const CLIENT_PORT: u16 = 68;

/// The smallest DHCP message some clients take, as BOOTP had it.
const SMALLEST_MESSAGE: usize = 300;

/// What the refusal says, as dnsmasq says it of an address in none of its subnets.
pub const WHY: &str = "wrong network";

/// A DHCPREQUEST renewing a lease: unicast, from the device's address, to the server the lease came
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renewal {
    /// Who sent the frame: the device.
    pub source: HardwareAddress,
    /// The device, as the request names it (`chaddr`).
    pub client: HardwareAddress,
    /// The address it holds and renews (`ciaddr`).
    pub address: Ipv4Addr,
    /// The server it renews with: the packet's destination.
    pub server: Ipv4Addr,
    xid: u32,
    /// Its client identifier (option 61), which the refusal names again (RFC 6842).
    client_id: Option<Vec<u8>>,
}

/// The renewal in an Ethernet `frame`: a DHCPREQUEST with the device's address in it (`ciaddr`),
/// sent to one hardware address and one IPv4 address, not relayed. `None` for any other frame, or
/// one it can't read: a broadcast request (a device asking from scratch, or rebinding) is dnsmasq's,
/// which hears it.
pub fn renewal(frame: &[u8]) -> Option<Renewal> {
    let (ethernet, packet) = frame.split_at_checked(ETHERNET)?;
    // Unicast: a group address has the lowest bit of its first byte set.
    if ethernet[12..14] != IPV4 || ethernet[0] & 1 == 1 {
        return None;
    }
    let source = HardwareAddress(ethernet[6..12].try_into().ok()?);
    let header = usize::from(packet.first()? & 0x0f) * 4;
    let total = usize::from(u16::from_be_bytes([*packet.get(2)?, *packet.get(3)?]));
    let fragment = u16::from_be_bytes([*packet.get(6)?, *packet.get(7)?]) & 0x3fff != 0;
    if packet[0] >> 4 != 4 || header < 20 || total < header + 8 || packet.get(9) != Some(&UDP) || fragment {
        return None;
    }
    let packet = packet.get(..total)?;
    let server = Ipv4Addr::from(<[u8; 4]>::try_from(&packet[16..20]).ok()?);
    if server.is_broadcast() || server.is_multicast() || server.is_unspecified() {
        return None;
    }
    let udp = &packet[header..];
    if u16::from_be_bytes([udp[2], udp[3]]) != SERVER_PORT {
        return None;
    }
    let message = Message::decode(&mut Decoder::new(&udp[8..])).ok()?;
    let renewing = message.opcode() == Opcode::BootRequest
        && message.opts().msg_type() == Some(MessageType::Request)
        && !message.ciaddr().is_unspecified()
        && message.giaddr().is_unspecified()
        && message.hlen() == 6;
    if !renewing {
        return None;
    }
    let client_id = match message.opts().get(OptionCode::ClientIdentifier) {
        Some(DhcpOption::ClientIdentifier(id)) => Some(id.clone()),
        _ => None,
    };
    Some(Renewal {
        source,
        client: HardwareAddress(message.chaddr().get(..6)?.try_into().ok()?),
        address: message.ciaddr(),
        server,
        xid: message.xid(),
        client_id,
    })
}

/// What a DHCP client's request says of the client (#182): whether it asks again for an address,
/// or renews (or rebinds) the one it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asking {
    /// From scratch (a DHCPDISCOVER, and the DHCPREQUEST that takes the offer), or for the address
    /// it had without holding it (a DHCPREQUEST from INIT-REBOOT, broadcast, as a client sends once
    /// its link comes back up): no `ciaddr`. A device does that when it was plugged in again, maybe
    /// at another port.
    Again,
    /// A DHCPREQUEST renewing the address it holds (`ciaddr`), unicast to the server it came from,
    /// every minute or two.
    Renews,
    /// A DHCPREQUEST rebinding the address it holds (`ciaddr`), broadcast, as a client does when
    /// its server didn't answer its renewals.
    Rebinds,
}

/// A DHCP client's request ([`asking`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The device, as the request names it (`chaddr`).
    pub client: HardwareAddress,
    /// What it asks.
    pub asking: Asking,
    /// Its transaction (`xid`): a client's DHCPDISCOVER and the DHCPREQUEST that takes the offer
    /// share one, and the socket hears one request on each interface it crosses (the port, the
    /// bridge), so the same request heard again has the same.
    pub xid: u32,
    /// What the client sent that tells which client it is (#224): its vendor class and the options
    /// it asks for.
    pub sent: DhcpClient,
}

/// The DHCP client's request in an Ethernet `frame`: a DHCPDISCOVER or a DHCPREQUEST to the server
/// port, not relayed. `None` for any other frame (a reply, a DHCPRELEASE, DHCPINFORM or
/// DHCPDECLINE), or one it can't read. Whether the request was unicast or broadcast tells a renewal
/// from a rebinding; the IPv4 destination says, as the Ethernet one may be the box's.
pub fn asking(frame: &[u8]) -> Option<Request> {
    let (ethernet, packet) = frame.split_at_checked(ETHERNET)?;
    if ethernet[12..14] != IPV4 {
        return None;
    }
    let header = usize::from(packet.first()? & 0x0f) * 4;
    let total = usize::from(u16::from_be_bytes([*packet.get(2)?, *packet.get(3)?]));
    let fragment = u16::from_be_bytes([*packet.get(6)?, *packet.get(7)?]) & 0x3fff != 0;
    if packet[0] >> 4 != 4 || header < 20 || total < header + 8 || packet.get(9) != Some(&UDP) || fragment {
        return None;
    }
    let packet = packet.get(..total)?;
    let broadcast = Ipv4Addr::from(<[u8; 4]>::try_from(&packet[16..20]).ok()?).is_broadcast();
    let udp = &packet[header..];
    if u16::from_be_bytes([udp[2], udp[3]]) != SERVER_PORT {
        return None;
    }
    let message = Message::decode(&mut Decoder::new(&udp[8..])).ok()?;
    if message.opcode() != Opcode::BootRequest || !message.giaddr().is_unspecified() || message.hlen() != 6 {
        return None;
    }
    let holds = !message.ciaddr().is_unspecified();
    let asking = match (message.opts().msg_type()?, holds, broadcast) {
        (MessageType::Discover, _, _) | (MessageType::Request, false, _) => Asking::Again,
        (MessageType::Request, true, false) => Asking::Renews,
        (MessageType::Request, true, true) => Asking::Rebinds,
        _ => return None,
    };
    let client = HardwareAddress(message.chaddr().get(..6)?.try_into().ok()?);
    Some(Request { client, asking, xid: message.xid(), sent: sent(&message) })
}

/// What a client's request says of the client (#224): its vendor class, as text without control
/// characters (none when it is empty), and the options it asks for, by code, in its order.
fn sent(message: &Message) -> DhcpClient {
    let vendor_class = match message.opts().get(OptionCode::ClassIdentifier) {
        Some(DhcpOption::ClassIdentifier(class)) => {
            let text: String = String::from_utf8_lossy(class).chars().filter(|c| !c.is_control()).collect();
            Some(text.trim().to_string()).filter(|text| !text.is_empty())
        }
        _ => None,
    };
    let parameter_request_list = match message.opts().get(OptionCode::ParameterRequestList) {
        Some(DhcpOption::ParameterRequestList(codes)) => codes.iter().map(|code| u8::from(*code)).collect(),
        _ => Vec::new(),
    };
    DhcpClient { vendor_class, parameter_request_list }
}

/// The DHCPNAK that refuses `renewal`, as a whole Ethernet frame from `from` (the box's hardware
/// address on the LAN) to the device: from the server the device renewed with, naming it as the
/// server, to the device's address, as a reply to a unicast request goes. Its client identifier, if
/// it gave one, is named again.
pub fn refusal(renewal: &Renewal, from: HardwareAddress) -> Vec<u8> {
    let none = Ipv4Addr::UNSPECIFIED;
    let mut message = Message::new_with_id(renewal.xid, none, none, none, none, &renewal.client.0);
    message.set_opcode(Opcode::BootReply);
    let options = message.opts_mut();
    options.insert(DhcpOption::MessageType(MessageType::Nak));
    options.insert(DhcpOption::ServerIdentifier(renewal.server));
    options.insert(DhcpOption::Message(WHY.into()));
    if let Some(id) = &renewal.client_id {
        options.insert(DhcpOption::ClientIdentifier(id.clone()));
    }
    let mut dhcp = message.to_vec().expect("a DHCPNAK encodes");
    if dhcp.len() < SMALLEST_MESSAGE {
        dhcp.resize(SMALLEST_MESSAGE, 0);
    }

    let udp_length = 8 + dhcp.len();
    let total = 20 + udp_length;
    let mut frame = Vec::with_capacity(ETHERNET + total);
    frame.extend_from_slice(&renewal.source.0);
    frame.extend_from_slice(&from.0);
    frame.extend_from_slice(&IPV4);
    let mut ip = [0u8; 20];
    ip[0] = 0x45;
    ip[2..4].copy_from_slice(&(total as u16).to_be_bytes());
    ip[8] = 64;
    ip[9] = UDP;
    ip[12..16].copy_from_slice(&renewal.server.octets());
    ip[16..20].copy_from_slice(&renewal.address.octets());
    let header = checksum(&ip, 0);
    ip[10..12].copy_from_slice(&header.to_be_bytes());
    frame.extend_from_slice(&ip);
    let mut udp = Vec::with_capacity(udp_length);
    udp.extend_from_slice(&SERVER_PORT.to_be_bytes());
    udp.extend_from_slice(&CLIENT_PORT.to_be_bytes());
    udp.extend_from_slice(&(udp_length as u16).to_be_bytes());
    udp.extend_from_slice(&[0, 0]);
    udp.extend_from_slice(&dhcp);
    // The UDP checksum, over the pseudo-header too; one that comes out 0 is sent as all ones.
    let pseudo: u32 = [renewal.server.octets(), renewal.address.octets()]
        .iter()
        .flat_map(|a| [u16::from_be_bytes([a[0], a[1]]), u16::from_be_bytes([a[2], a[3]])])
        .map(u32::from)
        .sum::<u32>()
        + u32::from(UDP)
        + udp_length as u32;
    let sum = match checksum(&udp, pseudo) {
        0 => 0xffff,
        sum => sum,
    };
    udp[6..8].copy_from_slice(&sum.to_be_bytes());
    frame.extend_from_slice(&udp);
    frame
}

/// The Internet checksum of `bytes`, starting from `sum`.
fn checksum(bytes: &[u8], sum: u32) -> u16 {
    let mut sum: u32 = bytes
        .chunks(2)
        .map(|w| u32::from(u16::from_be_bytes([w[0], w.get(1).copied().unwrap_or(0)])))
        .fold(sum, u32::wrapping_add);
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
pub(crate) mod tests {
    use dhcproto::v4::Flags;

    use super::*;

    /// Who asked, and what, in `frame`.
    fn kind(frame: &[u8]) -> Option<(HardwareAddress, Asking)> {
        asking(frame).map(|r| (r.client, r.asking))
    }

    fn hw(text: &str) -> HardwareAddress {
        text.parse().unwrap()
    }

    fn ip(text: &str) -> Ipv4Addr {
        text.parse().unwrap()
    }

    /// A DHCPREQUEST from `client` at `address` to `server`, as a frame from `client` to `to`, as
    /// busybox's udhcpc renews: with its client identifier.
    pub fn request(client: &str, address: &str, server: &str, to: &str) -> Vec<u8> {
        let (client, to) = (hw(client), hw(to));
        let none = Ipv4Addr::UNSPECIFIED;
        let mut message = Message::new_with_id(0xabcd_0123, ip(address), none, none, none, &client.0);
        message.opts_mut().insert(DhcpOption::MessageType(MessageType::Request));
        let mut id = vec![1];
        id.extend_from_slice(&client.0);
        message.opts_mut().insert(DhcpOption::ClientIdentifier(id));
        let dhcp = message.to_vec().unwrap();
        let udp_length = 8 + dhcp.len();
        let mut frame = Vec::new();
        frame.extend_from_slice(&to.0);
        frame.extend_from_slice(&client.0);
        frame.extend_from_slice(&IPV4);
        let mut header = [0u8; 20];
        header[0] = 0x45;
        header[2..4].copy_from_slice(&((20 + udp_length) as u16).to_be_bytes());
        header[8] = 64;
        header[9] = UDP;
        header[12..16].copy_from_slice(&ip(address).octets());
        header[16..20].copy_from_slice(&ip(server).octets());
        frame.extend_from_slice(&header);
        frame.extend_from_slice(&CLIENT_PORT.to_be_bytes());
        frame.extend_from_slice(&SERVER_PORT.to_be_bytes());
        frame.extend_from_slice(&(udp_length as u16).to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(&dhcp);
        frame
    }

    const LAPTOP: &str = "02:00:00:00:00:21";
    const OLD_ROUTER: &str = "02:00:00:00:01:01";
    const BOX: &str = "02:00:00:00:00:06";
    const EVERYONE: &str = "ff:ff:ff:ff:ff:ff";

    /// A DHCP message of `kind` from the laptop, holding `ciaddr`, with `options`, as a frame from
    /// `source` to `destination` and to the hardware address `to`, as a client sends it.
    fn from_laptop(
        kind: MessageType,
        ciaddr: &str,
        options: Vec<DhcpOption>,
        (source, destination, to): (&str, &str, &str),
    ) -> Vec<u8> {
        let none = Ipv4Addr::UNSPECIFIED;
        let mut message = Message::new_with_id(0x0bad_cafe, ip(ciaddr), none, none, none, &hw(LAPTOP).0);
        message.opts_mut().insert(DhcpOption::MessageType(kind));
        let mut id = vec![1];
        id.extend_from_slice(&hw(LAPTOP).0);
        message.opts_mut().insert(DhcpOption::ClientIdentifier(id));
        for option in options {
            message.opts_mut().insert(option);
        }
        let dhcp = message.to_vec().unwrap();
        let udp_length = 8 + dhcp.len();
        let mut frame = Vec::new();
        frame.extend_from_slice(&hw(to).0);
        frame.extend_from_slice(&hw(LAPTOP).0);
        frame.extend_from_slice(&IPV4);
        let mut header = [0u8; 20];
        header[0] = 0x45;
        header[2..4].copy_from_slice(&((20 + udp_length) as u16).to_be_bytes());
        header[8] = 64;
        header[9] = UDP;
        header[12..16].copy_from_slice(&ip(source).octets());
        header[16..20].copy_from_slice(&ip(destination).octets());
        frame.extend_from_slice(&header);
        frame.extend_from_slice(&CLIENT_PORT.to_be_bytes());
        frame.extend_from_slice(&SERVER_PORT.to_be_bytes());
        frame.extend_from_slice(&(udp_length as u16).to_be_bytes());
        frame.extend_from_slice(&[0, 0]);
        frame.extend_from_slice(&dhcp);
        frame
    }

    #[test]
    fn a_client_asks_again_from_scratch_or_from_init_reboot_and_otherwise_renews_or_rebinds() {
        let requested = || DhcpOption::RequestedIpAddress(ip("192.168.37.120"));
        let server = || DhcpOption::ServerIdentifier(ip("192.168.37.1"));
        let broadcast = ("0.0.0.0", "255.255.255.255", EVERYONE);
        let laptop = hw(LAPTOP);

        let discover = from_laptop(MessageType::Discover, "0.0.0.0", vec![requested()], broadcast);
        let selecting = from_laptop(MessageType::Request, "0.0.0.0", vec![requested(), server()], broadcast);
        let init_reboot = from_laptop(MessageType::Request, "0.0.0.0", vec![requested()], broadcast);
        let renewing =
            from_laptop(MessageType::Request, "192.168.37.120", vec![], ("192.168.37.120", "192.168.37.1", BOX));
        let rebinding = from_laptop(
            MessageType::Request,
            "192.168.37.120",
            vec![],
            ("192.168.37.120", "255.255.255.255", EVERYONE),
        );

        assert_eq!(kind(&discover), Some((laptop, Asking::Again)), "a DHCPDISCOVER");
        assert_eq!(kind(&selecting), Some((laptop, Asking::Again)), "taking an offer");
        assert_eq!(kind(&init_reboot), Some((laptop, Asking::Again)), "from INIT-REBOOT");
        assert_eq!(kind(&renewing), Some((laptop, Asking::Renews)), "renewing, unicast");
        assert_eq!(kind(&rebinding), Some((laptop, Asking::Rebinds)), "rebinding, broadcast");
        assert_eq!(kind(&crate::probe::discover(laptop, 7)), Some((laptop, Asking::Again)), "the probe's own");
        assert_eq!(kind(&request(LAPTOP, "192.0.2.150", "192.0.2.1", OLD_ROUTER)), Some((laptop, Asking::Renews)));
    }

    /// A frame as `tcpdump -xx` printed it, in `testdata/`.
    fn recorded(name: &str) -> Vec<u8> {
        let hex = std::fs::read_to_string(format!("{}/testdata/{name}.hex", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let digits: String = hex
            .lines()
            .filter(|line| !line.starts_with('#'))
            .flat_map(|line| line.split_whitespace().filter(|word| !word.ends_with(':')))
            .collect();
        (0..digits.len()).step_by(2).map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn busybox_udhcpc_asks_again_as_it_starts_and_renews_by_unicast() {
        let tablet = hw("02:00:00:00:00:01");

        assert_eq!(kind(&recorded("dhcp-discover")), Some((tablet, Asking::Again)));
        assert_eq!(kind(&recorded("dhcp-request-selecting")), Some((tablet, Asking::Again)));
        assert_eq!(kind(&recorded("dhcp-request-renewing")), Some((tablet, Asking::Renews)));
        let xid = |name| asking(&recorded(name)).unwrap().xid;
        assert_eq!(xid("dhcp-discover"), xid("dhcp-request-selecting"), "one transaction");
    }

    #[test]
    fn busybox_udhcpc_sends_its_vendor_class_and_asks_for_its_options_in_its_order() {
        let sent = |name| asking(&recorded(name)).unwrap().sent;
        let busybox = DhcpClient {
            vendor_class: Some("udhcp 1.37.0".into()),
            parameter_request_list: vec![1, 3, 6, 12, 15, 28, 42],
        };

        assert_eq!(sent("dhcp-discover"), busybox);
        assert_eq!(sent("dhcp-request-selecting"), busybox);
    }

    #[test]
    fn a_request_tells_the_vendor_class_and_the_options_asked_for_in_the_order_asked() {
        let broadcast = ("0.0.0.0", "255.255.255.255", EVERYONE);
        let windows = from_laptop(
            MessageType::Discover,
            "0.0.0.0",
            vec![
                DhcpOption::ClassIdentifier(b"MSFT 5.0".to_vec()),
                DhcpOption::ParameterRequestList(
                    [1u8, 3, 6, 15, 31, 33, 43, 44, 46, 47, 119, 121, 249, 252].map(OptionCode::from).to_vec(),
                ),
            ],
            broadcast,
        );
        let garbled = from_laptop(
            MessageType::Discover,
            "0.0.0.0",
            vec![DhcpOption::ClassIdentifier(b" \x07Example\n ".to_vec())],
            broadcast,
        );
        let silent = from_laptop(MessageType::Discover, "0.0.0.0", vec![], broadcast);

        assert_eq!(
            asking(&windows).unwrap().sent,
            DhcpClient {
                vendor_class: Some("MSFT 5.0".into()),
                parameter_request_list: vec![1, 3, 6, 15, 31, 33, 43, 44, 46, 47, 119, 121, 249, 252],
            }
        );
        assert_eq!(
            asking(&garbled).unwrap().sent.vendor_class.as_deref(),
            Some("Example"),
            "without control characters"
        );
        assert_eq!(asking(&silent).unwrap().sent, DhcpClient::default(), "none sent");
    }

    #[test]
    fn a_release_an_inform_a_reply_or_a_relayed_request_asks_nothing() {
        let unicast = ("192.168.37.120", "192.168.37.1", BOX);
        let release = from_laptop(MessageType::Release, "192.168.37.120", vec![], unicast);
        let inform = from_laptop(MessageType::Inform, "192.168.37.120", vec![], unicast);
        let mut reply = from_laptop(MessageType::Discover, "0.0.0.0", vec![], ("0.0.0.0", "255.255.255.255", EVERYONE));
        reply[14 + 20 + 3] = 68;
        let mut relayed = from_laptop(MessageType::Discover, "0.0.0.0", vec![], ("192.0.2.9", "192.168.37.1", BOX));
        // giaddr, at 24 into the DHCP message.
        relayed[14 + 20 + 8 + 24..14 + 20 + 8 + 28].copy_from_slice(&[192, 0, 2, 9]);

        assert_eq!(kind(&release), None, "a DHCPRELEASE");
        assert_eq!(kind(&inform), None, "a DHCPINFORM");
        assert_eq!(kind(&reply), None, "to the client port");
        assert_eq!(kind(&relayed), None, "through a relay");
        assert_eq!(kind(&release[..60]), None, "cut short");
    }

    #[test]
    fn a_renewal_reads_with_the_device_its_address_and_the_server_it_renews_with() {
        let renewal = renewal(&request(LAPTOP, "192.0.2.150", "192.0.2.1", OLD_ROUTER)).expect("a renewal");

        assert_eq!(renewal.source, hw(LAPTOP));
        assert_eq!(renewal.client, hw(LAPTOP));
        assert_eq!(renewal.address, ip("192.0.2.150"));
        assert_eq!(renewal.server, ip("192.0.2.1"));
    }

    #[test]
    fn a_request_asking_from_scratch_or_rebinding_by_broadcast_or_relayed_is_no_renewal() {
        let renewing = request(LAPTOP, "192.0.2.150", "192.0.2.1", OLD_ROUTER);
        let mut to_everyone = renewing.clone();
        to_everyone[..6].copy_from_slice(&[0xff; 6]);
        let broadcast = request(LAPTOP, "192.0.2.150", "255.255.255.255", OLD_ROUTER);
        let mut from_scratch = request(LAPTOP, "0.0.0.0", "192.0.2.1", OLD_ROUTER);
        from_scratch[14 + 12..14 + 16].copy_from_slice(&[0; 4]);
        let mut relayed = renewing.clone();
        // giaddr, at 24 into the DHCP message.
        relayed[14 + 20 + 8 + 24..14 + 20 + 8 + 28].copy_from_slice(&[192, 0, 2, 9]);
        let mut to_the_client_port = renewing.clone();
        to_the_client_port[14 + 20 + 3] = 68;

        assert!(super::renewal(&renewing).is_some());
        assert_eq!(super::renewal(&to_everyone), None, "to every hardware address");
        assert_eq!(super::renewal(&broadcast), None, "rebinding");
        assert_eq!(super::renewal(&from_scratch), None, "no address of its own");
        assert_eq!(super::renewal(&relayed), None, "through a relay");
        assert_eq!(super::renewal(&to_the_client_port), None);
        assert_eq!(super::renewal(&renewing[..60]), None, "cut short");
        assert_eq!(super::renewal(&crate::probe::discover(hw(LAPTOP), 7)), None, "a discover");
    }

    #[test]
    fn the_refusal_comes_from_the_server_the_device_renewed_with_to_its_address_naming_that_server() {
        let renewal = renewal(&request(LAPTOP, "192.0.2.150", "192.0.2.1", OLD_ROUTER)).unwrap();

        let frame = refusal(&renewal, hw("02:00:00:00:00:06"));

        assert_eq!(frame[..6], hw(LAPTOP).0, "to the device");
        assert_eq!(frame[6..12], hw("02:00:00:00:00:06").0, "from the box");
        assert_eq!(checksum(&frame[14..34], 0), 0, "a valid IPv4 header");
        assert_eq!(frame[14 + 12..14 + 16], ip("192.0.2.1").octets(), "from the server");
        assert_eq!(frame[14 + 16..14 + 20], ip("192.0.2.150").octets(), "to the device's address");
        assert_eq!(u16::from_be_bytes([frame[16], frame[17]]) as usize, frame.len() - 14);
        assert_eq!(frame[34..38], [0, 67, 0, 68]);
        let message = Message::decode(&mut Decoder::new(&frame[42..])).unwrap();
        assert_eq!(message.opcode(), Opcode::BootReply);
        assert_eq!(message.xid(), 0xabcd_0123);
        assert_eq!(message.opts().msg_type(), Some(MessageType::Nak));
        assert_eq!(
            message.opts().get(OptionCode::ServerIdentifier),
            Some(&DhcpOption::ServerIdentifier(ip("192.0.2.1")))
        );
        assert!(matches!(message.opts().get(OptionCode::ClientIdentifier), Some(DhcpOption::ClientIdentifier(_))));
        assert_eq!(message.chaddr()[..6], hw(LAPTOP).0);
        assert_eq!((message.ciaddr(), message.yiaddr()), (Ipv4Addr::UNSPECIFIED, Ipv4Addr::UNSPECIFIED));
        assert_eq!(message.flags(), Flags::default());
    }

    #[test]
    fn the_refusals_udp_checksum_holds() {
        let renewal = renewal(&request(LAPTOP, "192.0.2.150", "192.0.2.1", OLD_ROUTER)).unwrap();
        let frame = refusal(&renewal, hw("02:00:00:00:00:06"));
        let udp = &frame[34..];
        // 192.0.2.1 and 192.0.2.150, sixteen bits at a time.
        let pseudo: u32 = [0xc000, 0x0201, 0xc000, 0x0296].iter().sum::<u32>() + u32::from(UDP) + udp.len() as u32;

        assert_eq!(checksum(udp, pseudo), 0, "the checksum adds up");
    }
}
