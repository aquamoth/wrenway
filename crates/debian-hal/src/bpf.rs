//! Classic BPF, as the packet sockets' filters ([`crate::packet`]) are written (pure): the
//! instructions and the kernel's ancillary data they use, and, for the tests, a small interpreter of
//! them. [`crate::hearing`] keeps its own.
//!
//! The kernel takes a frame's VLAN tag off before any packet socket sees it (`skb_vlan_untag`, ahead
//! of the `ETH_P_ALL` taps), so a filter reads a tagged frame as an untagged one, and tells the tag
//! by the ancillary data ([`VLAN_TAG_PRESENT`], [`VLAN_TAG`]).

/// An instruction, as `tcpdump -dd` writes one: code, jump if true, jump if false, and the constant.
pub type Instruction = (u16, u8, u8, u32);

/// `BPF_LD | BPF_B | BPF_ABS`: a byte of the packet, or of what the kernel knows of it.
pub const LD_B_ABS: u16 = 0x30;
/// `BPF_LD | BPF_H | BPF_ABS`: two bytes, big-endian.
pub const LD_H_ABS: u16 = 0x28;
/// `BPF_LD | BPF_W | BPF_ABS`: four bytes, big-endian.
pub const LD_W_ABS: u16 = 0x20;
/// `BPF_LD | BPF_H | BPF_IND`: two bytes at X and the constant.
pub const LD_H_IND: u16 = 0x48;
/// `BPF_LDX | BPF_B | BPF_MSH`: X is four times the low four bits of a byte (an IPv4 header's length).
pub const LDX_B_MSH: u16 = 0xb1;
/// `BPF_ALU | BPF_AND | BPF_K`.
pub const AND: u16 = 0x54;
/// `BPF_MISC | BPF_TAX`: X takes A.
pub const TAX: u16 = 0x07;
/// `BPF_MISC | BPF_TXA`: A takes X.
pub const TXA: u16 = 0x87;
/// `BPF_JMP | BPF_JEQ | BPF_K`.
pub const JEQ: u16 = 0x15;
/// `BPF_JMP | BPF_JSET | BPF_K`.
pub const JSET: u16 = 0x45;
/// `BPF_RET | BPF_K`: keep this many bytes of the packet, none dropping it.
pub const RET: u16 = 0x06;

/// `SKF_AD_OFF + SKF_AD_PKTTYPE`: the packet's type.
pub const PKTTYPE: u32 = 0xffff_f004;
/// `SKF_AD_OFF + SKF_AD_IFINDEX`: the index of the interface the packet came in on.
pub const IFINDEX: u32 = 0xffff_f008;
/// `SKF_AD_OFF + SKF_AD_VLAN_TAG`: the frame's VLAN tag (its TCI: priority, DEI and VLAN ID).
pub const VLAN_TAG: u32 = 0xffff_f02c;
/// `SKF_AD_OFF + SKF_AD_VLAN_TAG_PRESENT`: whether the frame came tagged.
pub const VLAN_TAG_PRESENT: u32 = 0xffff_f030;
/// `PACKET_OUTGOING`: a packet the box sent.
pub const PACKET_OUTGOING: u32 = 4;
/// The VLAN ID's bits of a tag.
pub const VLAN_ID: u32 = 0x0fff;

/// A packet as a filter sees it, for the tests: its bytes (the tag taken off), and what the kernel
/// knows of it.
#[cfg(test)]
#[derive(Debug, Clone)]
pub struct Packet {
    pub bytes: Vec<u8>,
    pub pkttype: u32,
    pub ifindex: u32,
    /// The VLAN tag it came with, if any.
    pub tag: Option<u16>,
}

/// Runs `program` on `packet` as the kernel does, for the instructions above: how many bytes it
/// keeps. A load past the packet's end drops it, as the kernel's does.
#[cfg(test)]
pub fn run(program: &[Instruction], packet: &Packet) -> u32 {
    let (mut pc, mut a, mut x) = (0usize, 0u32, 0u32);
    let at = |offset: usize, size: usize| -> Option<u32> {
        let bytes = packet.bytes.get(offset..offset + size)?;
        Some(bytes.iter().fold(0, |sum, b| (sum << 8) | u32::from(*b)))
    };
    loop {
        let (code, jt, jf, k) = program[pc];
        pc += 1;
        let loaded = match (code, k) {
            (LD_B_ABS | LD_H_ABS | LD_W_ABS, PKTTYPE) => Some(packet.pkttype),
            (LD_B_ABS | LD_H_ABS | LD_W_ABS, IFINDEX) => Some(packet.ifindex),
            (LD_B_ABS | LD_H_ABS | LD_W_ABS, VLAN_TAG) => Some(u32::from(packet.tag.unwrap_or(0))),
            (LD_B_ABS | LD_H_ABS | LD_W_ABS, VLAN_TAG_PRESENT) => Some(u32::from(packet.tag.is_some())),
            (LD_B_ABS, k) => at(k as usize, 1),
            (LD_H_ABS, k) => at(k as usize, 2),
            (LD_W_ABS, k) => at(k as usize, 4),
            (LD_H_IND, k) => at((x + k) as usize, 2),
            _ => None,
        };
        match code {
            LD_B_ABS | LD_H_ABS | LD_W_ABS | LD_H_IND => match loaded {
                Some(value) => a = value,
                None => return 0,
            },
            LDX_B_MSH => match at(k as usize, 1) {
                Some(byte) => x = (byte & 0x0f) * 4,
                None => return 0,
            },
            AND => a &= k,
            TAX => x = a,
            TXA => a = x,
            JEQ => pc += usize::from(if a == k { jt } else { jf }),
            JSET => pc += usize::from(if a & k != 0 { jt } else { jf }),
            RET => return k,
            other => panic!("an instruction the tests don't know: {other:#x}"),
        }
    }
}
