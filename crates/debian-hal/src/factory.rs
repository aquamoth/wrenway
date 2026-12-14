//! Finding devices at a factory address, and relaying the core's TCP to one of them (pure, #213).
//!
//! A fresh switch sits at its first-boot address (OpenWrt's `192.168.1.1/24`) on the LAN untagged,
//! and asks for no address; several may sit at the same one. The HAL reaches them from the probe
//! namespace ([`crate::probe_namespace`]), a stack of its own on the LAN bridge, never from the LAN's,
//! which never holds an address in that subnet:
//!
//! - **its address** in the probed address's `/24`, the first from `.254` down that nobody answers
//!   ARP for ([`candidates`]), asked with an ARP probe from `0.0.0.0` (RFC 5227), never the probed
//!   address;
//! - **what it may probe** ([`probable`]): a factory address of the contract's list alone
//!   ([`wrenway_hal::FACTORY_ADDRESSES`]), and none inside a subnet the box serves on its LAN side;
//! - **the probe**: an ARP request for the address ([`request`]), every reply's sender hardware
//!   address ([`reply`]) heard within a second ([`LISTEN_FOR`]): one each, [`MOST_ANSWERS`] at
//!   most ([`Answers`]), never a group address, one of the box's own, or one that isn't the frame's
//!   own source;
//! - **the relays** ([`Relays`]): each to one address and port at one hardware address, only one that
//!   answered the latest probe of that address, kept while used and closed after
//!   [`IDLE`] carrying nothing. Each relay's connections carry its mark ([`Relays::open`]), which
//!   routes them through a gateway of its own ([`gateway`]), pinned to the device's hardware address
//!   by a permanent neighbour entry: so frames go to that device alone, even while another device at
//!   the same address is relayed to.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_hal::Networks;

use crate::probe::HardwareAddress;

/// How long the probe hears replies for.
pub const LISTEN_FOR: Duration = Duration::from_secs(1);

/// How long the HAL hears for a reply to an ARP probe of an address it would take.
pub const TAKEN_WITHIN: Duration = Duration::from_millis(500);

/// The most devices a probe takes as answering one address: a fresh switch or two, never more
/// than a household plugs in at once. Past them the probe stops hearing.
pub const MOST_ANSWERS: usize = 8;

/// How long a relay that carries nothing stays open.
pub const IDLE: Duration = Duration::from_secs(10 * 60);

/// How many relays may be open at once.
pub const MOST_RELAYS: u32 = 256;

/// The macvlan the probe namespace's stack is on, on the LAN bridge, and the namespace's only link.
pub const INTERFACE: &str = "wrenway-probe";

/// The routing table of a relay's mark: its own, past the kernel's.
pub fn table(mark: u32) -> u32 {
    1000 + mark
}

/// The gateway a relay's connections go through, pinned to its device's hardware address: an
/// address of `169.254.0.0/16` that no device holds, reached on the link.
pub fn gateway(mark: u32) -> Ipv4Addr {
    Ipv4Addr::from(0xa9fe_0000 | (mark & 0xffff))
}

/// The probe namespace's hardware address on the LAN bridge `bridge`: the bridge's own, locally
/// administered, and with its fourth octet turned over, so it is the box's and no other's.
pub fn hardware_address(bridge: HardwareAddress) -> HardwareAddress {
    let mut address = bridge.0;
    address[0] = (address[0] | 0x02) & !0x01;
    address[3] ^= 0xff;
    HardwareAddress(address)
}

/// The addresses the probe namespace may take to probe `probed`: its `/24` from `.254` down, but
/// `probed`.
pub fn candidates(probed: Ipv4Addr) -> impl Iterator<Item = Ipv4Addr> {
    let [a, b, c, _] = probed.octets();
    (1..=254u8).rev().map(move |d| Ipv4Addr::new(a, b, c, d)).filter(move |a| *a != probed)
}

/// Whether the HAL may probe `address`, with `networks` the networks area the core handed it: only a
/// factory address of the contract's list ([`wrenway_hal::FACTORY_ADDRESSES`]), and none inside a
/// subnet the box serves on its LAN side, the LAN's or a group's, where the probe namespace would
/// take an address of a served subnet. Why not, if not.
pub fn probable(address: Ipv4Addr, networks: Option<&Networks>) -> Result<(), String> {
    if !wrenway_hal::FACTORY_ADDRESSES.contains(&address) {
        return Err(format!("{address} isn't a factory address the HAL probes"));
    }
    let served = networks.into_iter().flat_map(|n| {
        let groups = n.groups.iter().map(|g| (g.address.as_str(), g.prefix));
        std::iter::once((n.lan_address.as_str(), n.lan_prefix)).chain(groups)
    });
    for (own, prefix) in served {
        let Ok(own) = own.parse::<Ipv4Addr>() else { continue };
        let mask = u32::MAX.checked_shl(32 - u32::from(prefix.min(32))).unwrap_or(0);
        if u32::from(own) & mask == u32::from(address) & mask {
            return Err(format!("{address} is in {own}/{prefix}, a subnet the box serves"));
        }
    }
    Ok(())
}

/// Whether `address`, the namespace's, still fits probing `probed`: in its `/24`, and not it.
pub fn fits(address: Ipv4Addr, probed: Ipv4Addr) -> bool {
    address != probed && address.octets()[..3] == probed.octets()[..3]
}

/// An ARP request from `source` for `target`, broadcast, as a whole Ethernet frame: from `sender`,
/// or from `0.0.0.0` as an ARP probe (RFC 5227) of an address to take.
pub fn request(source: HardwareAddress, sender: Ipv4Addr, target: Ipv4Addr) -> Vec<u8> {
    let mut frame = Vec::with_capacity(42);
    frame.extend_from_slice(&[0xff; 6]);
    frame.extend_from_slice(&source.0);
    frame.extend_from_slice(&[0x08, 0x06]);
    // Ethernet, IPv4, their lengths, a request.
    frame.extend_from_slice(&[0x00, 0x01, 0x08, 0x00, 6, 4, 0x00, 0x01]);
    frame.extend_from_slice(&source.0);
    frame.extend_from_slice(&sender.octets());
    frame.extend_from_slice(&[0; 6]);
    frame.extend_from_slice(&target.octets());
    frame
}

/// Who answered for `target` in `frame`, an ARP reply: its sender hardware address, which must be
/// the frame's own Ethernet source, a single device's (not a group's, nor broadcast), and none of
/// `own`, the box's. `None` for any other frame.
pub fn reply(frame: &[u8], target: Ipv4Addr, own: &BTreeSet<HardwareAddress>) -> Option<HardwareAddress> {
    let arp = frame.get(14..42).filter(|_| frame[12..14] == [0x08, 0x06])?;
    let ethernet_ipv4 = arp[..6] == [0x00, 0x01, 0x08, 0x00, 6, 4];
    let is_reply = arp[6..8] == [0x00, 0x02];
    let sender = HardwareAddress(arp[8..14].try_into().ok()?);
    let from_itself = frame[6..12] == sender.0;
    let a_device = sender.0[0] & 0x01 == 0 && sender.0 != [0; 6] && !own.contains(&sender);
    (ethernet_ipv4 && is_reply && arp[14..18] == target.octets() && from_itself && a_device).then_some(sender)
}

/// Who answered a probe so far: each hardware address once, [`MOST_ANSWERS`] at most.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Answers(BTreeSet<HardwareAddress>);

impl Answers {
    /// Takes `who`'s answer, unless the probe has as many as it takes.
    pub fn hear(&mut self, who: HardwareAddress) {
        if !self.full() {
            self.0.insert(who);
        }
    }

    /// Whether it has [`MOST_ANSWERS`]: the probe hears no more.
    pub fn full(&self) -> bool {
        self.0.len() >= MOST_ANSWERS
    }

    pub fn into_vec(self) -> Vec<HardwareAddress> {
        self.0.into_iter().collect()
    }
}

/// The relays open now, and the latest probe of each address, which they go by.
#[derive(Debug, Default)]
pub struct Relays {
    /// Who answered the latest probe of each address.
    probed: BTreeMap<Ipv4Addr, Vec<HardwareAddress>>,
    /// Each relay open, by what it reaches.
    open: BTreeMap<To, Open>,
}

/// What a relay reaches: a device by its hardware address, and an address and port there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct To {
    pub hardware_address: HardwareAddress,
    pub address: Ipv4Addr,
    pub port: u16,
}

/// A relay open: its mark, how many connections it carries now, and since when it carried none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Open {
    mark: u32,
    carrying: u32,
    since: Instant,
}

/// What [`Relays::open`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// A relay open already: the same one again.
    Again(u32),
    /// A new one, with this mark: the HAL listens for it.
    New(u32),
}

impl Opened {
    pub fn mark(self) -> u32 {
        match self {
            Opened::Again(mark) | Opened::New(mark) => mark,
        }
    }
}

impl Relays {
    /// The latest probe of `address`: these answered.
    pub fn probed(&mut self, address: Ipv4Addr, answered: Vec<HardwareAddress>) {
        self.probed.insert(address, answered);
    }

    /// A relay to `to`, open from `now`: the one open already, or a new one with the lowest mark
    /// no relay has. Refused unless its device answered the latest probe of its address, and when
    /// [`MOST_RELAYS`] are open.
    pub fn open(&mut self, to: To, now: Instant) -> Result<Opened, String> {
        let answered = self.probed.get(&to.address).is_some_and(|a| a.contains(&to.hardware_address));
        if !answered {
            return Err(format!("{} didn't answer for {} in the latest probe of it", to.hardware_address, to.address));
        }
        if let Some(open) = self.open.get(&to) {
            return Ok(Opened::Again(open.mark));
        }
        let mark = (1..=MOST_RELAYS)
            .find(|m| !self.open.values().any(|o| o.mark == *m))
            .ok_or_else(|| format!("{MOST_RELAYS} relays are open already"))?;
        self.open.insert(to, Open { mark, carrying: 0, since: now });
        Ok(Opened::New(mark))
    }

    /// The relay with `mark` took a connection.
    pub fn connected(&mut self, mark: u32) {
        if let Some(open) = self.open.values_mut().find(|o| o.mark == mark) {
            open.carrying += 1;
        }
    }

    /// One of its connections ended, at `now`.
    pub fn ended(&mut self, mark: u32, now: Instant) {
        if let Some(open) = self.open.values_mut().find(|o| o.mark == mark) {
            open.carrying = open.carrying.saturating_sub(1);
            open.since = now;
        }
    }

    /// When the relay with `mark` is idle long enough to close: `None` while it carries a
    /// connection, or once it is closed.
    pub fn closes_at(&self, mark: u32) -> Option<Instant> {
        let open = self.open.values().find(|o| o.mark == mark)?;
        (open.carrying == 0).then(|| open.since + IDLE)
    }

    /// Whether the relay with `mark` is idle long enough at `now` to close: its socket and its pin go
    /// first, and only then is it closed ([`Relays::close`]), so its mark goes to no other meanwhile.
    pub fn idle(&self, mark: u32, now: Instant) -> bool {
        self.closes_at(mark).is_some_and(|at| at <= now)
    }

    /// Closes the relay with `mark`, its mark free for another: one idle once its socket and its pin
    /// are gone, or one the HAL can't listen for.
    pub fn close(&mut self, mark: u32) {
        self.open.retain(|_, o| o.mark != mark);
    }

    /// What the relay with `mark` reaches, while it is open.
    pub fn to(&self, mark: u32) -> Option<To> {
        self.open.iter().find(|(_, o)| o.mark == mark).map(|(to, _)| *to)
    }
}

/// The file name of the relay with `mark`'s socket, in the HAL's socket directory.
pub fn socket(mark: u32) -> String {
    format!("relay-{mark}.sock")
}

/// Whether `name` is a relay's socket's file name, one a HAL before this one left.
pub fn is_socket(name: &str) -> bool {
    name.strip_prefix("relay-").and_then(|n| n.strip_suffix(".sock")).is_some_and(|n| n.parse::<u32>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SWITCH: HardwareAddress = HardwareAddress([0x02, 0, 0, 0, 0, 0x31]);
    const OTHER: HardwareAddress = HardwareAddress([0x02, 0, 0, 0, 0, 0x41]);
    const FACTORY: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);

    fn to(hardware_address: HardwareAddress, port: u16) -> To {
        To { hardware_address, address: FACTORY, port }
    }

    /// The reply `sender` sends to `request`, as a Linux stack makes one.
    fn answer(request: &[u8], sender: HardwareAddress) -> Vec<u8> {
        let mut frame = request[6..12].to_vec();
        frame.extend_from_slice(&sender.0);
        frame.extend_from_slice(&[0x08, 0x06, 0x00, 0x01, 0x08, 0x00, 6, 4, 0x00, 0x02]);
        frame.extend_from_slice(&sender.0);
        frame.extend_from_slice(&request[38..42]);
        frame.extend_from_slice(&request[22..32]);
        frame
    }

    #[test]
    fn the_probe_asks_for_the_address_by_broadcast_and_hears_who_answered_for_it() {
        let ours = HardwareAddress([0x02, 0, 0, 0xff, 0, 0x01]);
        let asked = request(ours, Ipv4Addr::new(192, 168, 1, 254), FACTORY);

        assert_eq!(asked.len(), 42);
        assert_eq!(&asked[..6], &[0xff; 6]);
        assert_eq!(&asked[38..42], &[192, 168, 1, 1]);
        let none = BTreeSet::new();
        assert_eq!(reply(&answer(&asked, SWITCH), FACTORY, &none), Some(SWITCH));
        assert_eq!(reply(&answer(&asked, SWITCH), Ipv4Addr::new(192, 168, 1, 2), &none), None, "for another address");
        assert_eq!(reply(&asked, FACTORY, &none), None, "a request, not a reply");
        assert_eq!(reply(&asked[..30], FACTORY, &none), None, "cut short");
    }

    #[test]
    fn an_answer_from_a_group_address_the_boxs_own_or_another_than_the_frames_source_is_no_answer() {
        let asked = request(HardwareAddress([0x02, 0, 0, 0xff, 0, 0x01]), Ipv4Addr::new(192, 168, 1, 254), FACTORY);
        let none = BTreeSet::new();
        let multicast = HardwareAddress([0x01, 0x00, 0x5e, 0, 0, 0x01]);
        assert_eq!(reply(&answer(&asked, multicast), FACTORY, &none), None, "multicast");
        assert_eq!(reply(&answer(&asked, HardwareAddress([0xff; 6])), FACTORY, &none), None, "broadcast");
        assert_eq!(reply(&answer(&asked, SWITCH), FACTORY, &BTreeSet::from([SWITCH])), None, "the box's own");
        let mut spoofed = answer(&asked, SWITCH);
        spoofed[6..12].copy_from_slice(&OTHER.0);
        assert_eq!(reply(&spoofed, FACTORY, &none), None, "sent by another than it names");
    }

    #[test]
    fn a_probe_takes_each_answer_once_and_eight_at_most() {
        let mut answers = Answers::default();
        answers.hear(SWITCH);
        answers.hear(SWITCH);
        assert_eq!(answers.clone().into_vec(), [SWITCH], "once");
        for last in 0..20 {
            answers.hear(HardwareAddress([0x02, 0, 0, 0, 1, last]));
        }
        assert!(answers.full());
        assert_eq!(answers.into_vec().len(), MOST_ANSWERS);
    }

    #[test]
    fn only_a_factory_address_of_the_list_is_probed_and_none_in_a_subnet_the_box_serves() {
        use wrenway_hal::GroupNetwork;
        let lan = |address: &str, prefix| Networks {
            wan: None,
            lan_address: address.into(),
            lan_prefix: prefix,
            groups: vec![],
            trunks: vec![],
        };
        let netgear = Ipv4Addr::new(192, 168, 0, 239);
        assert_eq!(probable(netgear, None), Ok(()));
        assert!(probable(netgear, Some(&lan("192.168.0.1", 24))).is_err());
        assert_eq!(probable(FACTORY, None), Ok(()));
        assert_eq!(probable(FACTORY, Some(&lan("192.168.37.1", 24))), Ok(()));
        assert!(probable(Ipv4Addr::new(192, 168, 37, 20), Some(&lan("192.168.37.1", 24))).is_err(), "off the list");
        assert!(probable(Ipv4Addr::new(198, 51, 100, 1), None).is_err(), "off the list");
        assert!(probable(FACTORY, Some(&lan("192.168.1.1", 24))).is_err(), "the LAN's subnet");
        assert!(probable(FACTORY, Some(&lan("192.168.0.1", 16))).is_err(), "inside a wider LAN");
        let group = GroupNetwork { id: "home".into(), address: "192.168.1.129".into(), prefix: 25, vlan: Some(10) };
        let with_group = Networks { groups: vec![group], ..lan("192.168.37.1", 24) };
        assert!(probable(Ipv4Addr::new(192, 168, 1, 1), Some(&with_group)).is_ok(), "beside a group's /25");
        let group = GroupNetwork { id: "home".into(), address: "192.168.1.1".into(), prefix: 24, vlan: Some(10) };
        let with_group = Networks { groups: vec![group], ..lan("192.168.37.1", 24) };
        assert!(probable(FACTORY, Some(&with_group)).is_err(), "a group's subnet");
    }

    #[test]
    fn the_namespace_takes_an_address_in_the_probed_ones_subnet_from_254_down_but_never_the_probed_one() {
        let at_254 = Ipv4Addr::new(192, 168, 1, 254);

        assert_eq!(candidates(FACTORY).take(2).collect::<Vec<_>>(), [at_254, Ipv4Addr::new(192, 168, 1, 253)]);
        assert!(!candidates(at_254).any(|a| a == at_254));
        assert_eq!(candidates(FACTORY).count(), 253);
        assert!(fits(at_254, FACTORY));
        assert!(!fits(at_254, Ipv4Addr::new(192, 168, 0, 1)), "another subnet");
        assert!(!fits(FACTORY, FACTORY));
    }

    #[test]
    fn the_namespaces_hardware_address_is_the_bridges_locally_administered_and_never_the_bridges() {
        let bridge = HardwareAddress([0x02, 0x5e, 0x10, 0x00, 0x00, 0x01]);
        let burned_in = HardwareAddress([0x01, 0x5e, 0x10, 0x00, 0x00, 0x01]);

        assert_eq!(hardware_address(bridge), HardwareAddress([0x02, 0x5e, 0x10, 0xff, 0x00, 0x01]));
        assert_eq!(hardware_address(burned_in).0[0], 0x02, "unicast, locally administered");
    }

    #[test]
    fn a_relay_is_only_to_a_device_that_answered_the_latest_probe_of_its_address() {
        let mut relays = Relays::default();
        let now = Instant::now();

        assert!(relays.open(to(SWITCH, 443), now).is_err(), "before any probe");
        relays.probed(FACTORY, vec![SWITCH, OTHER]);
        assert_eq!(relays.open(to(SWITCH, 443), now), Ok(Opened::New(1)));
        assert_eq!(relays.open(to(OTHER, 443), now), Ok(Opened::New(2)));
        assert_eq!(relays.open(to(SWITCH, 443), now), Ok(Opened::Again(1)), "the same relay again");
        assert_eq!(relays.open(to(SWITCH, 80), now), Ok(Opened::New(3)));
        let elsewhere = To { address: Ipv4Addr::new(192, 168, 1, 2), ..to(SWITCH, 443) };
        assert!(relays.open(elsewhere, now).is_err(), "an address never probed");

        relays.probed(FACTORY, vec![OTHER]);
        assert!(relays.open(to(SWITCH, 22), now).is_err(), "gone from the latest probe");
    }

    #[test]
    fn a_relay_closes_once_it_carried_nothing_for_ten_minutes_and_its_mark_is_free_again() {
        let mut relays = Relays::default();
        let start = Instant::now();
        relays.probed(FACTORY, vec![SWITCH, OTHER]);
        let mark = relays.open(to(SWITCH, 443), start).unwrap().mark();

        relays.connected(mark);
        assert_eq!(relays.closes_at(mark), None, "carrying a connection");
        assert!(!relays.idle(mark, start + IDLE * 2));
        relays.ended(mark, start + IDLE);
        assert_eq!(relays.closes_at(mark), Some(start + IDLE * 2));
        assert!(!relays.idle(mark, start + IDLE + Duration::from_secs(1)));
        assert!(relays.idle(mark, start + IDLE * 2));
        assert_eq!(relays.open(to(OTHER, 443), start), Ok(Opened::New(2)), "its mark kept until it is closed");
        relays.close(mark);
        assert_eq!(relays.to(mark), None);
        relays.close(2);
        assert_eq!(relays.open(to(OTHER, 443), start), Ok(Opened::New(mark)), "its mark is free again");
    }

    #[test]
    fn each_relay_has_a_gateway_and_a_table_of_its_own_and_a_socket_named_by_its_mark() {
        assert_eq!(gateway(1), Ipv4Addr::new(169, 254, 0, 1));
        assert_eq!(gateway(256), Ipv4Addr::new(169, 254, 1, 0));
        assert_ne!(table(1), table(2));
        assert_eq!(socket(3), "relay-3.sock");
        assert!(is_socket("relay-3.sock"));
        assert!(!is_socket("hal.sock"));
        assert!(!is_socket("relay-x.sock"));
    }
}
