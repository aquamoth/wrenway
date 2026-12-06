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

use std::net::Ipv4Addr;

use dhcproto::{
    Decodable, Decoder, Encodable,
    v4::{DhcpOption, Message, MessageType, Opcode, OptionCode},
};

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
