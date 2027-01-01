//! Hearing (pure): every hardware address a frame comes in from on the box's ports, and on its own
//! radio, which the HAL reports as `heard`, the fact the core's recovery rests on
//! (`crates/core/src/recovery.rs`).
//!
//! The HAL hears with a packet socket of its own on `ETH_P_ALL` ([`crate::packet`]), which sees
//! every frame that comes in on any interface of the box before anything else on the box does: the
//! black hole's `netdev` chains, the bridge, nftables. So a black-holed device is heard, and so is a
//! switch that talks only to other switches (LLDP, spanning tree), whose frames the bridge never
//! passes on. Ports in the bridge and out of it (the WAN, a port with another router on it, one the
//! HAL still listens on) are heard alike.
//!
//! **The box's own Wi-Fi** (#275) is heard the same way: a frame in on an interface of the box's own
//! radio that is in the LAN bridge, as an access point's is once it serves a network, comes from a
//! device on the box's own Wi-Fi, which is reported on no port. Every such interface is the one
//! place, so a device that moves between two of the radio's networks moved nowhere.
//!
//! Hearing every frame of the box's traffic would wake the HAL for each one, so a filter in the
//! kernel ([`Hearing::filter`]) lets through only the first bytes of a frame that came in from a
//! source the HAL hasn't heard yet, or from one it heard somewhere else (it moved): once it has
//! heard someone where they are, it never wakes for them again. The box's own hardware addresses,
//! the all-zero one (the loopback's) and group addresses never count.
//!
//! Nothing is ever taken out: whoever left is still heard, where they were last heard, until the HAL
//! starts again. The first report, with nobody in it, says the HAL listens.

use std::collections::{BTreeMap, BTreeSet};

use wrenway_hal::{Heard, HeardAddress};

use crate::{ports::Port, probe::HardwareAddress, readback::ip, render::BRIDGE};

/// How many instructions of the filter in the kernel drop heard addresses at most, within the 4096
/// a classic filter may have: eight for one heard on a port (five for an address it drops wherever
/// it comes in), two more for each further interface of its place, as the box's own Wi-Fi may have.
/// So 480 heard on ports. Past them a frame from someone heard already still wakes the HAL, which
/// ignores it unless they moved.
pub const ROOM_IN_THE_FILTER: usize = 3840;

/// How many interfaces of one place the filter names at most: a port has one, the box's own Wi-Fi
/// one for each network its radios serve.
const MOST_INTERFACES: usize = 16;

/// Where someone was heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    /// On a port, by its number.
    Port(u32),
    /// On the box's own Wi-Fi.
    Wifi,
}

/// An instruction of a classic BPF filter, as `tcpdump -dd` writes it: code, jump if true, jump if
/// false, and the constant.
pub type Instruction = (u16, u8, u8, u32);

/// What the HAL has heard, and what it goes by to tell the frames of a port, or of the box's own
/// Wi-Fi, from the rest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hearing {
    /// The index of each interface that is a place, as the links were last listed: a port's, and each
    /// of the box's own radio's in the LAN bridge.
    places: BTreeMap<u32, Place>,
    /// The box's own hardware addresses, as the links were last listed: never heard.
    own: BTreeSet<HardwareAddress>,
    /// The LAN bridge's hardware address, the box's own on the LAN, once the bridge is there.
    on_the_lan: Option<HardwareAddress>,
    /// Everyone heard, in the order first heard, each with where last heard.
    heard: Vec<(HardwareAddress, Place)>,
    /// Sources heard on no port, such as a frame the bridge passed up after it came in on one:
    /// dropped by the filter too, never reported.
    elsewhere: BTreeSet<HardwareAddress>,
}

/// What a frame meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// Someone new, on a port or on the box's own Wi-Fi: the report and the filter change.
    New,
    /// Someone heard already, somewhere else than before (another port, or between a port and the
    /// box's own Wi-Fi): they moved, and the report and the filter change.
    Moved,
    /// Someone heard already where they are, the box itself, or no one: nothing changes.
    Known,
    /// Someone new, on an interface that is neither a port nor the box's own Wi-Fi as the links were
    /// last listed: list them again, and if it is still none, [`Hearing::elsewhere`].
    NoPort,
}

impl Hearing {
    /// Which interface is which port, which are the box's own Wi-Fi, and the box's own hardware
    /// addresses, by the `links` listed now. `radio` names the interfaces of the box's own radio
    /// ([`crate::interfaces::radio`]): one in the LAN bridge serves a Wi-Fi. A frame comes in on the
    /// link a port is on before it comes in on the port, so that link is the port too. Gives whether
    /// any of it changed, and with it the filter: it drops someone heard already who comes in on an
    /// interface that is no place, so a Wi-Fi that started since is heard only once it is listed.
    pub fn links(&mut self, ports: &[Port], radio: &BTreeSet<String>, links: &[ip::Link]) -> bool {
        let before = (self.places.clone(), self.own.clone());
        let on_top =
            |l: &ip::Link| links.iter().find(|upper| upper.on.as_ref() == Some(&l.name)).map(|upper| &upper.name);
        let is = |p: &Port, l: &ip::Link| p.interface.as_ref().is_some_and(|i| *i == l.name || Some(i) == on_top(l));
        let place = |l: &ip::Link| match ports.iter().find(|p| is(p, l)) {
            Some(port) => Some(Place::Port(port.number)),
            None => (radio.contains(&l.name) && l.master.as_deref() == Some(BRIDGE)).then_some(Place::Wifi),
        };
        self.places = links.iter().filter_map(|l| Some((l.index, place(l)?))).collect();
        self.own = links.iter().filter_map(|l| l.hardware_address.as_deref()?.parse().ok()).collect();
        self.box_address(links);
        before != (self.places.clone(), self.own.clone())
    }

    /// The box's own hardware address on the LAN, by the `links` listed now: the LAN bridge's, which
    /// may be there only since the HAL began to hear, as on a first boot.
    pub fn box_address(&mut self, links: &[ip::Link]) -> Option<String> {
        let bridge = links.iter().find(|l| l.name == BRIDGE).and_then(|l| l.hardware_address.as_deref()?.parse().ok());
        self.on_the_lan = bridge.or(self.on_the_lan);
        self.on_the_lan.map(|address| address.to_string())
    }

    /// A frame from `source` came in on the interface `index`.
    pub fn frame(&mut self, index: u32, source: HardwareAddress) -> Frame {
        if self.never(source) {
            return Frame::Known;
        }
        let heard = self.heard.iter_mut().find(|(a, _)| *a == source);
        match (self.places.get(&index), heard) {
            // On no port, such as the bridge passing up a frame that came in on one.
            (None, Some(_)) => Frame::Known,
            (None, None) => Frame::NoPort,
            (Some(place), Some((_, was))) if was == place => Frame::Known,
            (Some(place), Some((_, was))) => {
                *was = *place;
                Frame::Moved
            }
            (Some(place), None) => {
                self.heard.push((source, *place));
                Frame::New
            }
        }
    }

    /// A frame from `source` came in on no port and not on the box's own Wi-Fi: the filter drops its
    /// next ones too.
    pub fn elsewhere(&mut self, source: HardwareAddress) {
        if !self.never(source) && !self.heard.iter().any(|(a, _)| *a == source) {
            self.elsewhere.insert(source);
        }
    }

    /// Where `source` was last heard, in words for the log.
    pub fn whereabouts(&self, source: HardwareAddress) -> String {
        match self.heard.iter().find(|(a, _)| *a == source) {
            Some((_, Place::Port(port))) => format!("on port {port}"),
            Some((_, Place::Wifi)) => "on the box's own Wi-Fi".into(),
            None => "nowhere".into(),
        }
    }

    /// What the HAL has heard, as the core is told it: each on its port, or on no port on the box's
    /// own Wi-Fi; and the box's own address on the LAN.
    pub fn report(&self) -> Heard {
        let told = |(address, place): &(HardwareAddress, Place)| match place {
            Place::Port(port) => HeardAddress::on_port(address.to_string(), *port),
            Place::Wifi => HeardAddress::on_wifi(address.to_string()),
        };
        Heard {
            addresses: self.heard.iter().map(told).collect(),
            box_address: self.on_the_lan.map(|address| address.to_string()),
            ..Heard::default()
        }
    }

    /// The filter for the socket: a frame the box sent, or from a group address, is dropped; so is
    /// one from the box's own addresses, the all-zero address and those heard on no port, wherever it
    /// came in, and one from someone heard already that came in where they were heard (their port's
    /// interface, or any of the box's own Wi-Fi's), or in no place at all (as many of them as
    /// [`ROOM_IN_THE_FILTER`] holds). Any other is let through, its Ethernet header only: someone
    /// new, or someone heard already somewhere else.
    pub fn filter(&self) -> Vec<Instruction> {
        let zero = HardwareAddress([0; 6]);
        let never: BTreeSet<HardwareAddress> =
            [zero].into_iter().chain(self.own.iter().copied()).chain(self.elsewhere.iter().copied()).collect();
        // The interfaces of a place now: none for a port whose NIC is gone, so a frame from someone
        // heard there is let through wherever it comes in.
        let indexes_of = |place: Place| -> Vec<u32> {
            self.places.iter().filter(|(_, p)| **p == place).map(|(index, _)| *index).take(MOST_INTERFACES).collect()
        };
        let mut room = ROOM_IN_THE_FILTER;
        let heard: Vec<(HardwareAddress, Vec<u32>)> = self
            .heard
            .iter()
            .filter(|(a, _)| !never.contains(a))
            .map(|(a, place)| (*a, indexes_of(*place)))
            .take_while(|(_, indexes)| {
                let block = 6 + 2 * indexes.len();
                let fits = block <= room;
                room = room.saturating_sub(block);
                fits
            })
            .collect();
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
        // Where each heard address's block jumps to when it came in elsewhere than its place, to be
        // told whether that is another place: filled in once the blocks are all there.
        let mut to_the_places = Vec::new();
        for (HardwareAddress([a, b, c, d, e, f]), indexes) in heard {
            // Past the rest of its block: the two instructions per interface, and the jump on.
            let rest = (2 * indexes.len() + 1) as u8;
            program.extend([
                (LD_W_ABS, 0, 0, 6),
                (JEQ, 0, rest + 3, u32::from_be_bytes([a, b, c, d])),
                (LD_H_ABS, 0, 0, 10),
                (JEQ, 0, rest + 1, u32::from(u16::from_be_bytes([e, f]))),
                (LD_W_ABS, 0, 0, IFINDEX),
            ]);
            // Each interface of the place it was heard in.
            for index in indexes {
                program.extend([(JEQ, 0, 1, index), (RET, 0, 0, 0)]);
            }
            to_the_places.push(program.len());
            program.push((JA, 0, 0, 0));
        }
        // Someone new.
        program.push((RET, 0, 0, ETHERNET_HEADER));
        // Someone heard already, come in elsewhere: through if that is a place, dropped if not.
        let places_at = program.len();
        for at in to_the_places {
            program[at].3 = (places_at - at - 1) as u32;
        }
        let indexes: Vec<u32> = self.places.keys().copied().collect();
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
        hearing.links(&ports(), &BTreeSet::new(), &ip::links(LINKS).unwrap());
        hearing
    }

    /// The same box with a radio of its own serving two networks, as the setup Wi-Fi's pair: `wlan0`
    /// and `wwowe5412` in the bridge, after the listed links, and `wlan1`, a radio that serves none.
    fn with_a_radio() -> (Hearing, Vec<ip::Link>) {
        let mut links = ip::links(LINKS).unwrap();
        let last = links.iter().map(|l| l.index).max().unwrap();
        let radio = |index, name: &str, address: &str, master: Option<&str>| ip::Link {
            index,
            name: name.into(),
            hardware_address: Some(address.into()),
            on: None,
            master: master.map(String::from),
            ipv4: Vec::new(),
            ending: Vec::new(),
        };
        links.push(radio(last + 1, "wlan0", "02:00:00:ba:54:12", Some("lan")));
        links.push(radio(last + 2, "wwowe5412", "02:00:00:ba:54:13", Some("lan")));
        links.push(radio(last + 3, "wlan1", "02:00:00:ba:54:14", None));
        let mut hearing = Hearing::default();
        let radios = ["wlan0", "wwowe5412", "wlan1"].map(String::from).into();
        hearing.links(&ports(), &radios, &links);
        (hearing, links)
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
        let heard = HeardAddress::on_port;
        assert_eq!(report.addresses, [heard("02:00:00:00:01:21", 2), heard("02:00:00:00:01:01", 1)]);
    }

    #[test]
    fn someone_heard_on_another_port_moved_and_is_reported_there_in_the_same_place() {
        let mut hearing = listed();
        hearing.frame(index("wp2"), hw("02:00:00:00:01:21"));
        hearing.frame(index("wp2"), hw("02:00:00:00:01:22"));

        assert_eq!(hearing.frame(index("wp3"), hw("02:00:00:00:01:21")), Frame::Moved);
        assert_eq!(hearing.frame(index("lan"), hw("02:00:00:00:01:21")), Frame::Known, "the bridge is no port");

        let heard = HeardAddress::on_port;
        assert_eq!(hearing.report().addresses, [heard("02:00:00:00:01:21", 3), heard("02:00:00:00:01:22", 2)]);
    }

    #[test]
    fn someone_new_on_an_interface_that_is_no_port_is_never_reported() {
        let mut hearing = listed();

        assert_eq!(hearing.frame(index("lan"), hw("02:00:00:00:01:21")), Frame::NoPort);
        hearing.elsewhere(hw("02:00:00:00:01:21"));

        assert_eq!(hearing.frame(index("lan"), hw("02:00:00:00:01:21")), Frame::Known);
        assert_eq!(hearing.report().addresses, [], "the first report says only that the HAL listens");
    }

    #[test]
    fn the_report_tells_the_boxs_own_address_on_the_lan_once_the_bridge_is_there() {
        let links = ip::links(LINKS).unwrap();
        let without: Vec<ip::Link> = links.iter().filter(|l| l.name != BRIDGE).cloned().collect();
        let mut hearing = Hearing::default();
        hearing.links(&ports(), &BTreeSet::new(), &without);
        assert_eq!(hearing.report(), Heard::default(), "a first boot: no bridge yet");

        assert_eq!(hearing.box_address(&links).as_deref(), Some("02:00:00:00:00:06"));
        assert_eq!(hearing.report().box_address.as_deref(), Some("02:00:00:00:00:06"));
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

    // The box's own Wi-Fi (#275).

    #[test]
    fn someone_on_the_boxs_own_wifi_is_heard_on_no_port_whichever_of_its_networks_they_are_on() {
        let (mut hearing, links) = with_a_radio();
        let index = |name: &str| links.iter().find(|l| l.name == name).unwrap().index;

        assert_eq!(hearing.frame(index("wlan0"), hw("02:00:00:00:01:31")), Frame::New);
        assert_eq!(hearing.frame(index("wlan0"), hw("02:00:00:00:01:31")), Frame::Known, "heard already");
        assert_eq!(hearing.frame(index("wwowe5412"), hw("02:00:00:00:01:31")), Frame::Known, "the same Wi-Fi");
        assert_eq!(hearing.frame(index("wwowe5412"), hw("02:00:00:00:01:32")), Frame::New);
        assert_eq!(hearing.frame(index("wlan0"), hw("02:00:00:ba:54:13")), Frame::Known, "the radio's own");
        assert_eq!(hearing.frame(index("lan"), hw("02:00:00:00:01:31")), Frame::Known, "the bridge passing it up");

        assert_eq!(
            hearing.report().addresses,
            [HeardAddress::on_wifi("02:00:00:00:01:31"), HeardAddress::on_wifi("02:00:00:00:01:32")]
        );
    }

    #[test]
    fn a_radio_interface_outside_the_bridge_serves_no_wifi_so_nobody_is_heard_there() {
        let (mut hearing, links) = with_a_radio();
        let wlan1 = links.iter().find(|l| l.name == "wlan1").unwrap().index;

        assert_eq!(hearing.frame(wlan1, hw("02:00:00:00:01:31")), Frame::NoPort);
        hearing.elsewhere(hw("02:00:00:00:01:31"));

        assert_eq!(hearing.report().addresses, []);
    }

    #[test]
    fn an_interface_in_the_bridge_that_is_no_radios_is_not_the_boxs_wifi() {
        // The probe namespace's link is in the bridge too.
        let mut links = ip::links(LINKS).unwrap();
        let index = links.iter().map(|l| l.index).max().unwrap() + 1;
        links.push(ip::Link {
            index,
            name: "probe0".into(),
            hardware_address: Some("02:00:00:00:09:01".into()),
            on: None,
            master: Some("lan".into()),
            ipv4: Vec::new(),
            ending: Vec::new(),
        });
        let mut hearing = Hearing::default();
        hearing.links(&ports(), &BTreeSet::new(), &links);

        assert_eq!(hearing.frame(index, hw("02:00:00:00:01:31")), Frame::NoPort);
    }

    #[test]
    fn a_frame_is_heard_on_the_port_when_it_comes_in_on_the_switchs_port_under_it() {
        let mut links = ip::links(LINKS).unwrap();
        let under = links.iter().map(|l| l.index).max().unwrap() + 1;
        links.iter_mut().find(|l| l.name == "wp2").unwrap().on = Some("lan2".into());
        links.push(ip::Link { index: under, name: "lan2".into(), on: None, master: None, ..links[0].clone() });
        let mut hearing = Hearing::default();
        hearing.links(&ports(), &BTreeSet::new(), &links);

        assert_eq!(hearing.frame(under, hw("02:00:00:00:01:21")), Frame::New);
        assert_eq!(hearing.frame(index("wp2"), hw("02:00:00:00:01:21")), Frame::Known, "the same frame, on the port");
        assert_eq!(hearing.report().addresses, [HeardAddress::on_port("02:00:00:00:01:21", 2)]);
    }

    #[test]
    fn someone_who_moves_between_a_port_and_the_boxs_own_wifi_moved_and_is_reported_where_last_heard() {
        let (mut hearing, links) = with_a_radio();
        let index = |name: &str| links.iter().find(|l| l.name == name).unwrap().index;
        hearing.frame(index("wp2"), hw("02:00:00:00:01:21"));

        assert_eq!(hearing.frame(index("wlan0"), hw("02:00:00:00:01:21")), Frame::Moved, "onto the Wi-Fi");
        assert_eq!(hearing.report().addresses, [HeardAddress::on_wifi("02:00:00:00:01:21")]);

        assert_eq!(hearing.frame(index("wp3"), hw("02:00:00:00:01:21")), Frame::Moved, "and onto a cable");
        assert_eq!(hearing.report().addresses, [HeardAddress::on_port("02:00:00:00:01:21", 3)]);
    }

    #[test]
    fn someone_heard_on_a_port_is_heard_on_the_boxs_wifi_that_started_since_once_the_links_are_listed_again() {
        // The box starts, and hears a phone through an access point on port 2; then its own Wi-Fi starts,
        // and the phone joins that one.
        let (_, links) = with_a_radio();
        let wlan0 = links.iter().find(|l| l.name == "wlan0").unwrap().index;
        let mut hearing = listed();
        hearing.frame(index("wp2"), hw("02:00:00:00:01:21"));
        let on_the_wifi = || {
            let (pkttype, _, bytes) = frame("02:00:00:00:01:21", false);
            (pkttype, wlan0, bytes)
        };
        assert_eq!(run(&hearing.filter(), on_the_wifi()), 0, "no place the HAL knows of");

        let radios: BTreeSet<String> = ["wlan0".to_string()].into();
        assert!(hearing.links(&ports(), &radios, &links), "the filter changes");
        assert!(!hearing.links(&ports(), &radios, &links), "and only then");

        assert_eq!(run(&hearing.filter(), on_the_wifi()), 14);
        assert_eq!(hearing.frame(wlan0, hw("02:00:00:00:01:21")), Frame::Moved);
        assert_eq!(hearing.report().addresses, [HeardAddress::on_wifi("02:00:00:00:01:21")]);
    }

    #[test]
    fn the_filter_drops_someone_heard_on_the_boxs_wifi_on_each_of_its_interfaces_and_lets_them_through_on_a_port() {
        let (mut hearing, links) = with_a_radio();
        let index = |name: &str| links.iter().find(|l| l.name == name).unwrap().index;
        let on = |name: &str, source: &str| {
            let (pkttype, _, bytes) = frame(source, false);
            (pkttype, index(name), bytes)
        };
        hearing.frame(index("wlan0"), hw("02:00:00:00:01:31"));
        hearing.frame(index("wp2"), hw("02:00:00:00:01:21"));
        let program = hearing.filter();

        assert_eq!(run(&program, on("wlan0", "02:00:00:00:01:31")), 0, "where it was heard");
        assert_eq!(run(&program, on("wwowe5412", "02:00:00:00:01:31")), 0, "the radio's other network");
        assert_eq!(run(&program, on("wp3", "02:00:00:00:01:31")), 14, "on a port: moved");
        assert_eq!(run(&program, on("lan", "02:00:00:00:01:31")), 0, "the bridge passing it up");
        assert_eq!(run(&program, on("wlan1", "02:00:00:00:01:31")), 0, "a radio that serves no Wi-Fi");
        assert_eq!(run(&program, on("wlan0", "02:00:00:00:01:21")), 14, "from a port onto the Wi-Fi: moved");
        assert_eq!(run(&program, on("wp2", "02:00:00:00:01:21")), 0, "on its port still");
        assert_eq!(run(&program, on("wlan0", "02:00:00:00:01:33")), 14, "someone new on the Wi-Fi");
        assert_eq!(run(&program, on("wlan0", "02:00:00:ba:54:12")), 0, "the radio's own address");
    }

    #[test]
    fn the_filter_stays_within_what_the_kernel_takes_however_many_are_heard_on_the_wifi() {
        let (mut hearing, links) = with_a_radio();
        let wlan0 = links.iter().find(|l| l.name == "wlan0").unwrap().index;
        for n in 0..2000u32 {
            let [_, _, c, d] = n.to_be_bytes();
            hearing.frame(wlan0, HardwareAddress([0x02, 0, 0, 0x10, c, d]));
        }

        assert!(hearing.filter().len() <= 4096);
        assert_eq!(hearing.report().addresses.len(), 2000, "everyone is reported all the same");
    }
}
