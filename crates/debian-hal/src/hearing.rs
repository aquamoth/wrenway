//! Hearing (pure): every hardware address a frame comes in from on the box's ports, which the HAL
//! reports as `heard`, the fact the core's recovery rests on (`crates/core/src/recovery.rs`).
//!
//! The HAL hears with a packet socket of its own on `ETH_P_ALL` ([`crate::packet`]), which sees
//! every frame that comes in on any interface of the box before anything else on the box does: the
//! black hole's `netdev` chains, the bridge, nftables. So a black-holed device is heard, and so is a
//! switch that talks only to other switches (LLDP, spanning tree), whose frames the bridge never
//! passes on. Ports in the bridge and out of it (the WAN, a port with another router on it, one the
//! HAL still listens on) are heard alike.
//!
//! Hearing every frame of the box's traffic would wake the HAL for each one, so a filter in the
//! kernel ([`Hearing::filter`]) lets through only the first bytes of a frame that came in from a
//! source the HAL hasn't heard yet, or from one it heard on another port (it moved): once it has
//! heard someone where they are, it never wakes for them again. The box's own hardware addresses,
//! the all-zero one (the loopback's) and group addresses never count.
//!
//! Nothing is ever taken out: whoever left is still heard, on the port they were last heard on, until
//! the HAL starts again. The first report, with nobody in it, says the HAL listens.

use std::collections::{BTreeMap, BTreeSet};

use wrenway_hal::{Heard, HeardAddress};

use crate::{ports::Port, probe::HardwareAddress, readback::ip};

/// How many heard addresses the filter in the kernel drops at most: eight instructions each (five
/// for an address it drops wherever it comes in), within the 4096 a classic filter may have. Past
/// them a frame from someone heard already still wakes the HAL, which ignores it unless they moved.
pub const MOST_IN_THE_FILTER: usize = 480;

/// An instruction of a classic BPF filter, as `tcpdump -dd` writes it: code, jump if true, jump if
/// false, and the constant.
pub type Instruction = (u16, u8, u8, u32);

/// What the HAL has heard, and what it goes by to tell a port's frames from the rest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hearing {
    /// Each port's interface index, as the links were last listed, and the port's number.
    ports: BTreeMap<u32, u32>,
    /// The box's own hardware addresses, as the links were last listed: never heard.
    own: BTreeSet<HardwareAddress>,
    /// Everyone heard, in the order first heard, each with the port last heard on.
    heard: Vec<(HardwareAddress, u32)>,
    /// Sources heard on no port, such as a frame the bridge passed up after it came in on one:
    /// dropped by the filter too, never reported.
    elsewhere: BTreeSet<HardwareAddress>,
}

/// What a frame meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// Someone new, on a port: the report and the filter change.
    New,
    /// Someone heard already, on another port than before: they moved, and the report and the filter
    /// change.
    Moved,
    /// Someone heard already where they are, the box itself, or no one: nothing changes.
    Known,
    /// Someone new, on an interface that is no port as the links were last listed: list them again,
    /// and if it is still none, [`Hearing::elsewhere`].
    NoPort,
}

impl Hearing {
    /// Which interface is which port, and the box's own hardware addresses, by the `links` listed now.
    pub fn links(&mut self, ports: &[Port], links: &[ip::Link]) {
        self.ports = links
            .iter()
            .filter_map(|l| Some((l.index, ports.iter().find(|p| p.interface.as_ref() == Some(&l.name))?.number)))
            .collect();
        self.own = links.iter().filter_map(|l| l.hardware_address.as_deref()?.parse().ok()).collect();
    }

    /// A frame from `source` came in on the interface `index`.
    pub fn frame(&mut self, index: u32, source: HardwareAddress) -> Frame {
        if self.never(source) {
            return Frame::Known;
        }
        let heard = self.heard.iter_mut().find(|(a, _)| *a == source);
        match (self.ports.get(&index), heard) {
            // On no port, such as the bridge passing up a frame that came in on one.
            (None, Some(_)) => Frame::Known,
            (None, None) => Frame::NoPort,
            (Some(port), Some((_, was))) if was == port => Frame::Known,
            (Some(port), Some((_, was))) => {
                *was = *port;
                Frame::Moved
            }
            (Some(port), None) => {
                self.heard.push((source, *port));
                Frame::New
            }
        }
    }

    /// A frame from `source` came in on no port: the filter drops its next ones too.
    pub fn elsewhere(&mut self, source: HardwareAddress) {
        if !self.never(source) && !self.heard.iter().any(|(a, _)| *a == source) {
            self.elsewhere.insert(source);
        }
    }

    /// What the HAL has heard, as the core is told it.
    pub fn report(&self) -> Heard {
        let addresses =
            self.heard.iter().map(|(a, port)| HeardAddress { hardware_address: a.to_string(), port: *port }).collect();
        Heard { addresses }
    }

    /// The filter for the socket: a frame the box sent, or from a group address, is dropped; so is
    /// one from the box's own addresses, the all-zero address and those heard on no port, wherever it
    /// came in, and one from someone heard already that came in on the port they were heard on, or
    /// on no port at all ([`MOST_IN_THE_FILTER`] of them at most). Any other is let through, its
    /// Ethernet header only: someone new, or someone heard already on another port.
    pub fn filter(&self) -> Vec<Instruction> {
        let zero = HardwareAddress([0; 6]);
        let never: BTreeSet<HardwareAddress> =
            [zero].into_iter().chain(self.own.iter().copied()).chain(self.elsewhere.iter().copied()).collect();
        let heard: Vec<&(HardwareAddress, u32)> =
            self.heard.iter().filter(|(a, _)| !never.contains(a)).take(MOST_IN_THE_FILTER).collect();
        let index_of = |port: u32| self.ports.iter().find(|(_, p)| **p == port).map_or(0, |(index, _)| *index);
        let mut program = vec![
            // The packet's type: one the box sends is PACKET_OUTGOING.
            (LD_B_ABS, 0, 0, PKTTYPE),
            (JEQ, 0, 1, PACKET_OUTGOING),
            (RET, 0, 0, 0),
            // The source's first byte: a group address has its lowest bit set.
            (LD_B_ABS, 0, 0, 6),
            (JSET, 0, 1, 1),
            (RET, 0, 0, 0),
        ];
        for HardwareAddress([a, b, c, d, e, f]) in never {
            program.extend([
                (LD_W_ABS, 0, 0, 6),
                (JEQ, 0, 3, u32::from_be_bytes([a, b, c, d])),
                (LD_H_ABS, 0, 0, 10),
                (JEQ, 0, 1, u32::from(u16::from_be_bytes([e, f]))),
                (RET, 0, 0, 0),
            ]);
        }
        // Where each heard address's block jumps to when it came in elsewhere than its port, to be
        // told whether that is another port: filled in once the blocks are all there.
        let mut to_the_ports = Vec::new();
        for &(HardwareAddress([a, b, c, d, e, f]), port) in heard {
            program.extend([
                (LD_W_ABS, 0, 0, 6),
                (JEQ, 0, 6, u32::from_be_bytes([a, b, c, d])),
                (LD_H_ABS, 0, 0, 10),
                (JEQ, 0, 4, u32::from(u16::from_be_bytes([e, f]))),
                (LD_W_ABS, 0, 0, IFINDEX),
                // The interface it was heard on: no interface has the index 0.
                (JEQ, 0, 1, index_of(port)),
                (RET, 0, 0, 0),
            ]);
            to_the_ports.push(program.len());
            program.push((JA, 0, 0, 0));
        }
        // Someone new.
        program.push((RET, 0, 0, ETHERNET_HEADER));
        // Someone heard already, come in elsewhere: through if that is a port, dropped if not.
        let ports_at = program.len();
        for at in to_the_ports {
            program[at].3 = (ports_at - at - 1) as u32;
        }
        let indexes: Vec<u32> = self.ports.keys().copied().collect();
        program.push((LD_W_ABS, 0, 0, IFINDEX));
        for (n, index) in indexes.iter().enumerate() {
            let past_the_rest = u8::try_from(indexes.len() - n).unwrap_or(u8::MAX);
            program.push((JEQ, past_the_rest, 0, *index));
        }
        program.push((RET, 0, 0, 0));
        program.push((RET, 0, 0, ETHERNET_HEADER));
        program
    }

    /// Whether a frame from `source` never counts: the all-zero address, a group address, the box's
    /// own, or one heard on no port.
    fn never(&self, source: HardwareAddress) -> bool {
        source.0 == [0; 6] || source.0[0] & 1 == 1 || self.own.contains(&source) || self.elsewhere.contains(&source)
    }
}

/// The source of an Ethernet `frame`; `None` for one too short to have one.
pub fn source(frame: &[u8]) -> Option<HardwareAddress> {
    Some(HardwareAddress(frame.get(6..12)?.try_into().ok()?))
}

/// `BPF_LD | BPF_B | BPF_ABS`: a byte of the packet, or of what the kernel knows of it.
const LD_B_ABS: u16 = 0x30;
/// `BPF_LD | BPF_H | BPF_ABS`: two bytes, big-endian.
const LD_H_ABS: u16 = 0x28;
/// `BPF_LD | BPF_W | BPF_ABS`: four bytes, big-endian.
const LD_W_ABS: u16 = 0x20;
/// `BPF_JMP | BPF_JEQ | BPF_K`.
const JEQ: u16 = 0x15;
/// `BPF_JMP | BPF_JSET | BPF_K`.
const JSET: u16 = 0x45;
/// `BPF_JMP | BPF_JA`: jump this many instructions on.
const JA: u16 = 0x05;
/// `SKF_AD_OFF + SKF_AD_IFINDEX`: where the kernel puts the index of the interface the packet came
/// in on, for a filter.
const IFINDEX: u32 = 0xffff_f008;
/// `BPF_RET | BPF_K`: keep this many bytes of the packet, none dropping it.
const RET: u16 = 0x06;
/// `SKF_AD_OFF + SKF_AD_PKTTYPE`: where the kernel puts the packet's type for a filter.
const PKTTYPE: u32 = 0xffff_f004;
/// `PACKET_OUTGOING`.
const PACKET_OUTGOING: u32 = 4;
/// Destination, source and type.
const ETHERNET_HEADER: u32 = 14;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::ports;

    /// What `ip -j address show` listed with ports 2 and 3 in the bridge (`wp1` to `wp3` at indexes 2
    /// to 4, the bridge `lan` after them).
    const LINKS: &str = include_str!("../testdata/ip-addr-probing.json");

    fn hw(text: &str) -> HardwareAddress {
        text.parse().unwrap()
    }

    fn listed() -> Hearing {
        let mut hearing = Hearing::default();
        hearing.links(&ports(), &ip::links(LINKS).unwrap());
        hearing
    }

    fn index(name: &str) -> u32 {
        ip::links(LINKS).unwrap().iter().find(|l| l.name == name).unwrap().index
    }

    /// A frame of the given packet type from `source` that came in on wp2, as the filter sees it:
    /// the kernel's `pkttype` and the interface's index, and the Ethernet header.
    fn frame(source: &str, outgoing: bool) -> (u32, u32, [u8; 14]) {
        frame_on("wp2", source, outgoing)
    }

    /// The same, come in on `interface`.
    fn frame_on(interface: &str, source: &str, outgoing: bool) -> (u32, u32, [u8; 14]) {
        let mut bytes = [0xff; 14];
        bytes[6..12].copy_from_slice(&hw(source).0);
        bytes[12..14].copy_from_slice(&[0x08, 0x00]);
        (if outgoing { PACKET_OUTGOING } else { 0 }, index(interface), bytes)
    }

    /// Runs `program` on a frame as the kernel does, for the instructions it uses: how many bytes
    /// it keeps.
    fn run(program: &[Instruction], (pkttype, ifindex, bytes): (u32, u32, [u8; 14])) -> u32 {
        let (mut pc, mut a) = (0usize, 0u32);
        loop {
            let (code, jt, jf, k) = program[pc];
            pc += 1;
            match code {
                LD_B_ABS if k == PKTTYPE => a = pkttype,
                LD_W_ABS if k == IFINDEX => a = ifindex,
                LD_B_ABS => a = u32::from(bytes[k as usize]),
                LD_H_ABS => a = u32::from(u16::from_be_bytes([bytes[k as usize], bytes[k as usize + 1]])),
                LD_W_ABS => a = u32::from_be_bytes(bytes[k as usize..k as usize + 4].try_into().unwrap()),
                JEQ => pc += usize::from(if a == k { jt } else { jf }),
                JSET => pc += usize::from(if a & k != 0 { jt } else { jf }),
                JA => pc += k as usize,
                RET => return k,
                other => panic!("an instruction the tests don't know: {other:#x}"),
            }
        }
    }

    #[test]
    fn someone_new_on_a_port_is_heard_once_with_the_port_and_the_box_itself_never() {
        let mut hearing = listed();

        assert_eq!(hearing.frame(index("wp2"), hw("02:00:00:00:01:21")), Frame::New);
        assert_eq!(hearing.frame(index("wp2"), hw("02:00:00:00:01:21")), Frame::Known, "heard already");
        assert_eq!(hearing.frame(index("wp2"), hw("02:00:00:00:00:03")), Frame::Known, "wp2's own address");
        assert_eq!(hearing.frame(index("wp1"), hw("02:00:00:00:01:01")), Frame::New, "the WAN is a port too");
        assert_eq!(hearing.frame(index("wp1"), hw("01:80:c2:00:00:0e")), Frame::Known, "a group address");

        let report = hearing.report();
        let heard = |a: &str, port| HeardAddress { hardware_address: a.into(), port };
        assert_eq!(report.addresses, [heard("02:00:00:00:01:21", 2), heard("02:00:00:00:01:01", 1)]);
    }

    #[test]
    fn someone_heard_on_another_port_moved_and_is_reported_there_in_the_same_place() {
        let mut hearing = listed();
        hearing.frame(index("wp2"), hw("02:00:00:00:01:21"));
        hearing.frame(index("wp2"), hw("02:00:00:00:01:22"));

        assert_eq!(hearing.frame(index("wp3"), hw("02:00:00:00:01:21")), Frame::Moved);
        assert_eq!(hearing.frame(index("lan"), hw("02:00:00:00:01:21")), Frame::Known, "the bridge is no port");

        let heard = |a: &str, port| HeardAddress { hardware_address: a.into(), port };
        assert_eq!(hearing.report().addresses, [heard("02:00:00:00:01:21", 3), heard("02:00:00:00:01:22", 2)]);
    }

    #[test]
    fn someone_new_on_an_interface_that_is_no_port_is_never_reported() {
        let mut hearing = listed();

        assert_eq!(hearing.frame(index("lan"), hw("02:00:00:00:01:21")), Frame::NoPort);
        hearing.elsewhere(hw("02:00:00:00:01:21"));

        assert_eq!(hearing.frame(index("lan"), hw("02:00:00:00:01:21")), Frame::Known);
        assert_eq!(hearing.report(), Heard::default(), "the first report says only that the HAL listens");
    }

    #[test]
    fn the_filter_lets_through_only_the_header_of_a_frame_from_someone_not_heard_yet() {
        let mut hearing = listed();
        hearing.frame(index("wp2"), hw("02:00:00:00:01:21"));
        let program = hearing.filter();

        assert_eq!(run(&program, frame("02:00:00:00:01:22", false)), 14, "someone new: the header");
        assert_eq!(run(&program, frame("02:00:00:00:01:21", false)), 0, "heard already");
        assert_eq!(run(&program, frame("02:00:00:00:00:03", false)), 0, "the box's own");
        assert_eq!(run(&program, frame("00:00:00:00:00:00", false)), 0, "the loopback's");
        assert_eq!(run(&program, frame("01:80:c2:00:00:00", false)), 0, "a group address");
        assert_eq!(run(&program, frame("02:00:00:00:01:22", true)), 0, "one the box sent");
        assert_eq!(run(&program, frame("02:00:00:00:01:23", false)), 14, "same first bytes, another device");
    }

    #[test]
    fn the_filter_lets_through_someone_heard_already_who_came_in_on_another_port() {
        let mut hearing = listed();
        hearing.frame(index("wp2"), hw("02:00:00:00:01:21"));
        let program = hearing.filter();

        assert_eq!(run(&program, frame_on("wp3", "02:00:00:00:01:21", false)), 14, "on another port: moved");
        assert_eq!(run(&program, frame_on("wp1", "02:00:00:00:01:21", false)), 14, "the WAN is a port too");
        assert_eq!(run(&program, frame_on("lan", "02:00:00:00:01:21", false)), 0, "the bridge passing it up");
        assert_eq!(run(&program, frame_on("wp2", "02:00:00:00:01:21", false)), 0, "where it was heard");
        assert_eq!(run(&program, frame_on("wp3", "02:00:00:00:00:03", false)), 0, "the box's own, anywhere");

        hearing.frame(index("wp3"), hw("02:00:00:00:01:21"));
        let program = hearing.filter();
        assert_eq!(run(&program, frame_on("wp3", "02:00:00:00:01:21", false)), 0, "heard there now");
        assert_eq!(run(&program, frame_on("wp2", "02:00:00:00:01:21", false)), 14, "and back");
    }

    #[test]
    fn the_filter_stays_within_what_the_kernel_takes_however_many_are_heard() {
        let mut hearing = listed();
        for n in 0..2000u32 {
            let [_, _, c, d] = n.to_be_bytes();
            hearing.frame(index("wp2"), HardwareAddress([0x02, 0, 0, 0x10, c, d]));
        }

        assert!(hearing.filter().len() <= 4096);
        assert_eq!(hearing.report().addresses.len(), 2000, "everyone is reported all the same");
    }
}
