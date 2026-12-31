//! Whether a phone whose mobile internet the box uses, or tries during an outage, is on the home's own
//! network too (#507).
//!
//! A phone on Wi-Fi shares that, not its mobile data. When the Wi-Fi is the home's own, the box would get
//! its internet from itself. The box can't ask the phone, so it sends a small packet out through it, to an
//! address nobody has ([`TO`]): one that comes back in from the home's side was sent on by the phone over
//! the home's network, from the hardware address the phone has there.

use std::net::Ipv4Addr;

use crate::{
    bpf::{Instruction, JEQ, JSET, LD_B_ABS, LD_H_ABS, LD_H_IND, LD_W_ABS, LDX_B_MSH, RET},
    probe::HardwareAddress,
};

/// Where the packet goes: an address kept for documentation (RFC 5737), and the discard port.
pub const TO: (Ipv4Addr, u16) = (Ipv4Addr::new(192, 0, 2, 1), 9);

/// How many routers pass the packet on, so that it doesn't go round for long: the phone, the box and the
/// phone once more.
pub const HOPS: u32 = 4;

/// What the packet starts with; a number of this run and the phone's line follow.
const MAGIC: &[u8] = b"wrenway:at-home:";

/// Lets in the packets to [`TO`]: IPv4 UDP, no fragment but the first.
pub const FILTER: [Instruction; 13] = [
    (LD_H_ABS, 0, 0, 12),
    (JEQ, 0, 10, 0x0800),
    (LD_B_ABS, 0, 0, 23),
    (JEQ, 0, 8, 17),
    (LD_W_ABS, 0, 0, 30),
    (JEQ, 0, 6, 0xc000_0201),
    (LD_H_ABS, 0, 0, 20),
    (JSET, 4, 0, 0x1fff),
    (LDX_B_MSH, 0, 0, 14),
    (LD_H_IND, 0, 0, 16),
    (JEQ, 0, 1, 9),
    (RET, 0, 0, 0x0004_0000),
    (RET, 0, 0, 0),
];

/// The packet's payload, for the run's number `run`, sent through the phone of `line`.
pub fn payload(run: u64, line: u32) -> Vec<u8> {
    [MAGIC, &run.to_be_bytes(), &line.to_be_bytes()].concat()
}

/// Who sent `frame`, and the line it went out through, when it is a packet of the run `run`.
pub fn sender(frame: &[u8], run: u64) -> Option<(HardwareAddress, u32)> {
    let header = usize::from(frame.get(14)? & 0x0f) * 4;
    let sent = frame.get(14 + header + 8..)?;
    let from = HardwareAddress(frame.get(6..12)?.try_into().ok()?);
    let line = sent.get(MAGIC.len() + 8..)?.first_chunk().copied().map(u32::from_be_bytes)?;
    sent.starts_with(&payload(run, line)).then_some((from, line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bpf::{Packet, run as filtered};

    fn frame(to: Ipv4Addr, port: u16, sent: &[u8]) -> Vec<u8> {
        let mut frame = vec![2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 9, 8, 0];
        frame.extend([0x45, 0, 0, 0, 0, 0, 0, 0, 3, 17, 0, 0, 192, 168, 1, 20]);
        frame.extend(to.octets());
        frame.extend(40000_u16.to_be_bytes());
        frame.extend(port.to_be_bytes());
        frame.extend([0, 0, 0, 0]);
        frame.extend(sent);
        frame
    }

    fn passes(bytes: Vec<u8>) -> bool {
        filtered(&FILTER, &Packet { bytes, pkttype: 0, ifindex: 3, tag: None }) > 0
    }

    #[test]
    fn the_packet_that_comes_back_names_the_phone() {
        let back = frame(TO.0, TO.1, &payload(7, 102));

        assert_eq!(sender(&back, 7), Some(("02:00:00:00:00:09".parse().unwrap(), 102)));
        assert_eq!(sender(&back, 8), None, "another run's");
        assert_eq!(sender(&frame(TO.0, TO.1, b"hello"), 7), None);
        assert_eq!(sender(&back[..20], 7), None);
    }

    #[test]
    fn only_packets_to_where_it_goes_wake_the_hal() {
        assert!(passes(frame(TO.0, TO.1, &payload(7, 101))));
        assert!(!passes(frame(TO.0, 53, &payload(7, 101))));
        assert!(!passes(frame(Ipv4Addr::new(192, 0, 2, 2), TO.1, &payload(7, 101))));
    }
}
