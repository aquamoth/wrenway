//! What each device carries with each server on the internet (#390), for the groups whose sites are
//! counted ([`wrenway_hal::AccessGroup::sites`]): how [`Servers`] puts a name on a connection, and the
//! kernel's count of its bytes on the name (pure).
//!
//! **What comes in**, all of it from the kernel, and none of it while no group's sites are counted:
//!
//! - the first packets each connection of such a group sends, and the answers its devices get to their
//!   DNS lookups, copied by the firewall's rules ([`crate::render::servers`]). Nothing else is copied, and
//!   nothing is held up for it;
//! - each connection as it closes, and all that are open whenever the core asks, each with its bytes,
//!   which the kernel counts itself (`nf_conntrack_acct`).
//!
//! **The name** of a connection is the one in its opening ([`opening`]). Else it is the last name that
//! device knew the server by when the connection opened: from a lookup that was answered with the server's
//! address, or another connection's opening. That covers an opening that is encrypted, a connection a
//! browser moved to another port, and what is neither TLS nor QUIC. A connection with neither is told by
//! the server's address.
//!
//! **Bytes** are told as what a connection carried since it was last told, to the group whose mark it
//! has then. Those of a connection that was open before its group's sites were counted are told from then
//! on only. Every connection to the internet is followed, whatever its group, so that one whose device
//! moves to a group that counts isn't told with all it ever carried.
//!
//! Names stay in memory, as many as [`MOST_NAMES`], and are gone once no group's sites are counted.
//!
//! Its parts: [`opening`], the server's name in a connection's first packets; [`kernel`], what the kernel
//! sends and is asked, over netlink; `follow`, the task that reads it, on sockets of its own (Linux).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::Ipv4Addr,
};

use wrenway_hal::ServerCounters;

use crate::{internet::dns, probe::HardwareAddress};

#[cfg(target_os = "linux")]
pub mod follow;
pub mod kernel;
pub mod opening;

use kernel::{Copied, Counted, Transport};
use opening::{Opening, Said};

/// The most names of servers the HAL remembers, over all devices: some hours of a busy home's.
const MOST_NAMES: usize = 20_000;

/// The most openings it puts together at a time. A name takes one or two packets, so more of them than
/// this is no browsing.
const MOST_OPENINGS: usize = 1_000;

/// The most addresses of an answer to a lookup it remembers, and the most servers it tells of at a time: what
/// was carried with any more of them is told as one's, at `0.0.0.0`.
const MOST_ADDRESSES: usize = 16;
const MOST_SERVERS: usize = 20_000;

/// What every opening at one large provider names when the real name is encrypted: no server's name.
const ENCRYPTED: &str = "cloudflare-ech.com";

/// A connection, as its device opened it: the protocol, the device's address and port, and the server's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Flow {
    pub protocol: u8,
    pub device: (Ipv4Addr, u16),
    pub server: (Ipv4Addr, u16),
}

/// What the devices carry with each server, and by which name.
#[derive(Debug, Default)]
pub struct Servers {
    /// The groups whose sites are counted, by the mark their connections have.
    groups: BTreeMap<u32, String>,
    /// Whose each address is, from the last opening it sent: for the connections that opened unseen.
    devices: HashMap<Ipv4Addr, HardwareAddress>,
    names: Names,
    openings: HashMap<Flow, Opening>,
    connections: HashMap<Flow, Connection>,
    /// How many times the open connections have been listed.
    listings: u64,
    /// The bytes sent and received, by device, group and server, since they were last told.
    carried: BTreeMap<(HardwareAddress, String, String), (u64, u64)>,
}

/// What the HAL knows of a connection.
#[derive(Debug, Default)]
struct Connection {
    /// Whose it is: who sent its opening.
    device: Option<HardwareAddress>,
    name: Option<String>,
    /// Its bytes when they were last counted.
    sent: u64,
    received: u64,
    /// The last listing it was in, or opened after.
    listed: u64,
}

impl Servers {
    /// Counts the sites of `groups` from now on, by the mark their connections have. What the others'
    /// devices carried until now is told by the listing that came just before.
    pub fn of(&mut self, groups: BTreeMap<u32, String>) {
        self.groups = groups;
    }

    /// A packet the firewall copied: a DNS answer to a device, or one of the first of a connection's.
    pub fn copied(&mut self, copied: &Copied) {
        match *copied {
            Copied::Lookup { device, answer } => {
                let Some((name, addresses)) = dns::looked_up(answer) else { return };
                let Some(name) = host_name(&name) else { return };
                for address in addresses.into_iter().take(MOST_ADDRESSES) {
                    self.names.put((device, address), name.clone());
                }
            }
            Copied::Opening { from, flow, transport } => self.opens(from, flow, transport),
        }
    }

    fn opens(&mut self, from: HardwareAddress, flow: Flow, transport: Transport) {
        let between = (flow.device.0, flow.server.0);
        self.devices.insert(flow.device.0, from);
        let known = || self.names.get(&between);
        let connection = self.connections.entry(flow).or_insert_with(|| Connection {
            name: known(),
            listed: self.listings,
            ..Connection::default()
        });
        connection.device.get_or_insert(from);
        if matches!(transport, Transport::Segment { opens: true, .. }) {
            // The same ports again.
            (connection.device, connection.name) = (Some(from), known());
            self.openings.remove(&flow);
        }
        if self.openings.len() >= MOST_OPENINGS {
            self.openings.clear();
        }
        let opening = self.openings.entry(flow).or_default();
        let said = match transport {
            Transport::Segment { sequence, payload, .. } => opening.segment(sequence, payload),
            Transport::Datagram(payload) => opening.datagram(payload),
        };
        if said == Said::NotYet {
            return;
        }
        self.openings.remove(&flow);
        if let Said::Name(name) = said
            && name != ENCRYPTED
        {
            connection.name = Some(name.clone());
            self.names.put(between, name);
        }
    }

    /// All the connections that are open now. The first listing only sets out what each has carried.
    pub fn listed(&mut self, open: &[Counted]) {
        self.listings += 1;
        for counted in open {
            self.count(counted, self.listings > 1);
        }
        // One that closes is told by itself. Should that be lost, it is let go once it is missing twice.
        let listings = self.listings;
        self.connections.retain(|_, connection| listings - connection.listed < 2);
        self.openings.retain(|flow, _| self.connections.contains_key(flow));
        let there: HashSet<Ipv4Addr> = self.connections.keys().map(|flow| flow.device.0).collect();
        self.devices.retain(|address, _| there.contains(address));
    }

    /// A connection closed, with all it carried.
    pub fn closed(&mut self, counted: &Counted) {
        self.count(counted, self.listings > 0);
        self.connections.remove(&counted.flow);
        self.openings.remove(&counted.flow);
    }

    /// What each device carried with each server since this was last asked.
    pub fn carried(&mut self) -> Vec<ServerCounters> {
        std::mem::take(&mut self.carried)
            .into_iter()
            .map(|((device, group, server), (sent_bytes, received_bytes))| ServerCounters {
                hardware_address: device.to_string(),
                group,
                server,
                sent_bytes,
                received_bytes,
            })
            .collect()
    }

    /// Takes in how far a connection has come, and, when it is `told`, what it carried since last time.
    fn count(&mut self, now: &Counted, told: bool) {
        if !now.internet {
            return;
        }
        let (device, server) = (now.flow.device.0, now.flow.server.0);
        let connection = self.connections.entry(now.flow).or_default();
        connection.listed = self.listings;
        if now.sent < connection.sent || now.received < connection.received {
            // Another connection, with the same ports.
            *connection = Connection { listed: self.listings, ..Connection::default() };
        }
        let group = self.groups.get(&now.mark).filter(|_| told);
        connection.device = connection.device.or_else(|| self.devices.get(&device).copied());
        if group.is_some() && connection.device.is_none() {
            // Told once the device is known, by the next connection it opens.
            return;
        }
        let sent = now.sent - std::mem::replace(&mut connection.sent, now.sent);
        let received = now.received - std::mem::replace(&mut connection.received, now.received);
        let (Some(group), Some(whose), true) = (group, connection.device, sent + received > 0) else { return };
        connection.name = connection.name.take().or_else(|| self.names.get(&(device, server)));
        let name = connection.name.clone().unwrap_or_else(|| server.to_string());
        let mut key = (whose, group.clone(), name);
        if self.carried.len() >= MOST_SERVERS && !self.carried.contains_key(&key) {
            key.2 = Ipv4Addr::UNSPECIFIED.to_string();
        }
        let carried = self.carried.entry(key).or_default();
        carried.0 += sent;
        carried.1 += received;
    }
}

/// The last name each device knew each server by, the oldest forgotten: once the newer half is full, it
/// takes the older one's place.
#[derive(Debug, Default)]
struct Names {
    newer: HashMap<(Ipv4Addr, Ipv4Addr), String>,
    older: HashMap<(Ipv4Addr, Ipv4Addr), String>,
}

impl Names {
    fn put(&mut self, whose: (Ipv4Addr, Ipv4Addr), name: String) {
        if self.newer.len() >= MOST_NAMES / 2 {
            self.older = std::mem::take(&mut self.newer);
        }
        self.newer.insert(whose, name);
    }

    fn get(&self, whose: &(Ipv4Addr, Ipv4Addr)) -> Option<String> {
        self.newer.get(whose).or_else(|| self.older.get(whose)).cloned()
    }
}

/// `name`, lowercase and with no dot at its end, when it can be a host's.
fn host_name(name: &str) -> Option<String> {
    let name = name.strip_suffix('.').unwrap_or(name);
    let is_one = (1..=253).contains(&name.len())
        && name.split('.').all(|label| !label.is_empty())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    is_one.then(|| name.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{
        kernel::{TCP, UDP},
        opening::tests::{QUIC_V1, bytes, hello},
        *,
    };

    const TABLET: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 10);
    const LAPTOP: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 11);
    const SERVER: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 10);
    const CHILDREN: u32 = 7;
    const HOME: u32 = 8;

    fn flow(protocol: u8, device: Ipv4Addr, port: u16) -> Flow {
        Flow { protocol, device: (device, port), server: (SERVER, 443) }
    }

    /// The servers, with the children's sites counted, and what was open before listed.
    fn servers() -> Servers {
        let mut servers = Servers::default();
        servers.of([(CHILDREN, "children".to_string())].into());
        servers.listed(&[]);
        servers
    }

    fn whose(device: Ipv4Addr) -> HardwareAddress {
        HardwareAddress([2, 0, 0, 0, 0, device.octets()[3]])
    }

    impl Servers {
        fn starts(&mut self, flow: Flow) {
            let transport = match flow.protocol {
                TCP => Transport::Segment { sequence: 99, opens: true, payload: b"" },
                _ => Transport::Datagram(b"something of its own"),
            };
            self.copied(&Copied::Opening { from: whose(flow.device.0), flow, transport });
        }

        fn sends(&mut self, flow: Flow, payload: &[u8]) {
            let transport = match flow.protocol {
                TCP => Transport::Segment { sequence: 100, opens: false, payload },
                _ => Transport::Datagram(payload),
            };
            self.copied(&Copied::Opening { from: whose(flow.device.0), flow, transport });
        }

        /// `device` looked `name` up, and was told the server's address.
        fn looks_up(&mut self, device: Ipv4Addr, name: &str) {
            let mut answer = dns::query(1, name);
            answer[2] = 0x81;
            answer[7] = 1;
            answer.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
            answer.extend(SERVER.octets());
            self.copied(&Copied::Lookup { device, answer: &answer });
        }

        /// What was carried, as `device's last octet server received`.
        fn told(&mut self) -> Vec<String> {
            let of = |c: ServerCounters| {
                assert_eq!(c.group, "children");
                assert_eq!(c.sent_bytes, c.received_bytes / 10);
                format!("{} {} {}", c.hardware_address.rsplit(':').next().unwrap(), c.server, c.received_bytes)
            };
            self.carried().into_iter().map(of).collect()
        }
    }

    /// A connection that has received so much, and sent a tenth of it.
    fn at(flow: Flow, mark: u32, received: u64) -> Counted {
        Counted { flow, internet: true, mark, sent: received / 10, received }
    }

    #[test]
    fn a_connection_goes_by_the_name_in_its_opening_over_tcp_and_in_quic() {
        let mut servers = servers();
        let (tcp, quic) = (flow(TCP, TABLET, 1), flow(UDP, TABLET, 2));
        servers.starts(tcp);
        servers.sends(tcp, &hello("www.example.org"));
        servers.sends(quic, &bytes(QUIC_V1));

        servers.listed(&[at(tcp, CHILDREN, 100), at(quic, CHILDREN, 200)]);

        assert_eq!(servers.told(), ["0a example.com 200", "0a www.example.org 100"]);
    }

    #[test]
    fn what_a_connection_carried_is_told_once_as_it_goes_and_when_it_closes() {
        let mut servers = servers();
        let tcp = flow(TCP, TABLET, 1);
        servers.starts(tcp);
        servers.sends(tcp, &hello("example.com"));

        servers.listed(&[at(tcp, CHILDREN, 100)]);
        assert_eq!(servers.told(), ["0a example.com 100"]);
        servers.listed(&[at(tcp, CHILDREN, 100)]);
        assert_eq!(servers.told(), [""; 0], "nothing since");
        servers.closed(&at(tcp, CHILDREN, 170));
        assert_eq!(servers.told(), ["0a example.com 70"]);
    }

    #[test]
    fn an_opening_without_a_name_goes_by_the_devices_own_last_lookup() {
        let mut servers = servers();
        servers.looks_up(TABLET, "old.example.com");
        servers.looks_up(TABLET, "Game.Example.com");
        servers.looks_up(LAPTOP, "other.example.org");
        let (game, encrypted) = (flow(UDP, TABLET, 1), flow(TCP, TABLET, 2));
        servers.starts(game);
        servers.starts(encrypted);
        servers.sends(encrypted, &hello(ENCRYPTED));
        servers.looks_up(TABLET, "later.example.com");

        servers.listed(&[at(game, CHILDREN, 100), at(encrypted, CHILDREN, 10)]);

        assert_eq!(servers.told(), ["0a game.example.com 110"], "as it was when they opened");
    }

    #[test]
    fn a_connection_that_moved_goes_by_the_last_one_to_the_same_server() {
        let mut servers = servers();
        servers.sends(flow(UDP, TABLET, 1), &bytes(QUIC_V1));
        let moved = flow(UDP, TABLET, 2);
        servers.sends(moved, &[0x40, 1, 2, 3]);

        servers.listed(&[at(moved, CHILDREN, 100)]);

        assert_eq!(servers.told(), ["0a example.com 100"]);
    }

    #[test]
    fn a_server_nobody_named_is_told_by_its_address() {
        let mut servers = servers();
        let game = flow(UDP, TABLET, 1);
        servers.starts(game);

        servers.listed(&[at(game, CHILDREN, 100)]);

        assert_eq!(servers.told(), ["0a 203.0.113.10 100"]);
    }

    #[test]
    fn what_was_open_before_is_told_from_then_on_only_once_its_device_is_known() {
        let mut servers = Servers::default();
        servers.of([(CHILDREN, "children".to_string())].into());
        let before = flow(TCP, TABLET, 1);
        servers.listed(&[at(before, CHILDREN, 5000)]);
        servers.listed(&[at(before, CHILDREN, 5100)]);
        assert_eq!(servers.told(), [""; 0], "whose it is isn't known yet");

        servers.looks_up(TABLET, "example.com");
        servers.starts(flow(TCP, TABLET, 2));
        servers.listed(&[at(before, CHILDREN, 5300)]);

        assert_eq!(servers.told(), ["0a example.com 300"]);
    }

    #[test]
    fn only_the_internet_and_the_groups_that_count_are_told() {
        let mut servers = servers();
        let (childs, homes, to_the_box) = (flow(TCP, TABLET, 1), flow(TCP, LAPTOP, 2), flow(TCP, TABLET, 3));
        [childs, homes, to_the_box].into_iter().for_each(|flow| servers.starts(flow));

        let inside = Counted { internet: false, ..at(to_the_box, CHILDREN, 100) };
        servers.listed(&[at(childs, CHILDREN, 100), at(homes, HOME, 4000), inside]);
        assert_eq!(servers.told(), ["0a 203.0.113.10 100"]);

        // The laptop is moved to the children's group: what it carried before isn't theirs.
        servers.listed(&[at(homes, CHILDREN, 4050)]);
        assert_eq!(servers.told(), ["0b 203.0.113.10 50"]);
    }

    #[test]
    fn another_connection_with_the_same_ports_starts_over_with_its_own_name() {
        let mut servers = servers();
        let tcp = flow(TCP, TABLET, 1);
        servers.starts(tcp);
        servers.sends(tcp, &hello("first.example.com"));
        servers.listed(&[at(tcp, CHILDREN, 1000)]);
        servers.told();

        servers.closed(&at(tcp, CHILDREN, 1000));
        servers.starts(tcp);
        servers.sends(tcp, &hello("second.example.com"));
        servers.listed(&[at(tcp, CHILDREN, 100)]);
        assert_eq!(servers.told(), ["0a second.example.com 100"]);

        // Even when nobody told that it closed.
        servers.listed(&[at(tcp, CHILDREN, 70)]);
        assert_eq!(servers.told(), ["0a second.example.com 70"], "the last name for the server");
    }

    #[test]
    fn a_connection_missing_from_two_listings_is_let_go() {
        let mut servers = servers();
        let tcp = flow(TCP, TABLET, 1);
        servers.starts(tcp);
        servers.listed(&[at(tcp, CHILDREN, 100)]);

        servers.listed(&[]);
        assert_eq!(servers.connections.len(), 1);
        servers.listed(&[]);
        assert_eq!((servers.connections.len(), servers.openings.len()), (0, 0));
    }

    #[test]
    fn only_so_many_names_and_openings_are_kept() {
        let mut names = Names::default();
        let whose = |n: u32| (TABLET, Ipv4Addr::from(n));
        for n in 0..MOST_NAMES as u32 * 2 {
            names.put(whose(n), n.to_string());
        }
        assert!(names.newer.len() + names.older.len() <= MOST_NAMES);
        assert_eq!(names.get(&whose(0)), None);
        assert_eq!(names.get(&whose(MOST_NAMES as u32 * 2 - 1)).as_deref(), Some("39999"));

        let mut servers = servers();
        (0..=MOST_OPENINGS as u16 * 2).for_each(|port| servers.starts(flow(TCP, TABLET, port)));
        assert!(servers.openings.len() <= MOST_OPENINGS);
    }

    #[test]
    fn a_connection_is_told_of_who_opened_it_whoever_says_to_have_its_address_later() {
        let mut servers = servers();
        let (tablets, forged) = (flow(TCP, TABLET, 1), flow(TCP, TABLET, 2));
        servers.starts(tablets);
        let transport = Transport::Segment { sequence: 99, opens: true, payload: b"" };
        servers.copied(&Copied::Opening { from: whose(LAPTOP), flow: forged, transport });

        servers.listed(&[at(tablets, CHILDREN, 1000)]);

        assert_eq!(servers.told(), ["0a 203.0.113.10 1000"]);
    }

    #[test]
    fn what_a_device_carries_with_more_servers_than_anyone_uses_is_told_together() {
        let mut servers = servers();
        let to = |n: usize| Flow { server: (Ipv4Addr::from(n as u32 + 1), 443), ..flow(TCP, TABLET, 1) };
        let all: Vec<Counted> = (0..MOST_SERVERS + 5).map(|n| at(to(n), CHILDREN, 10)).collect();
        all.iter().for_each(|counted| servers.starts(counted.flow));

        servers.listed(&all);

        let told = servers.told();
        assert_eq!((told.len(), told[0].as_str()), (MOST_SERVERS + 1, "0a 0.0.0.0 50"));
    }

    #[test]
    fn who_has_an_address_is_forgotten_with_its_last_connection() {
        let mut servers = servers();
        servers.starts(flow(TCP, TABLET, 1));
        (0..3).for_each(|_| servers.listed(&[]));
        assert!(servers.devices.is_empty());
    }

    #[test]
    fn a_name_no_host_can_have_is_none() {
        assert_eq!(host_name("Www.Example.com."), Some("www.example.com".into()));
        assert_eq!(host_name("_dns.example.com"), Some("_dns.example.com".into()));
        for name in ["", ".", "a..b", "a b", "å.example.com", "a/b", &"a".repeat(254)] {
            assert_eq!(host_name(name), None, "{name:?}");
        }
    }
}
