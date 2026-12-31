//! The nftables ruleset (pure): the reachability area and the WAN port in, the HAL's tables out, as
//! `nft -j` takes them. The HAL owns the whole ruleset: any other table is removed.
//!
//! **Two tables, both named `wrenway`:**
//!
//! - **`inet`**: what reaches the box and what is routed through it.
//!   - `prerouting`: each original-direction packet from the LAN is sent by its hardware
//!     address (`ether saddr vmap @groups`) to its group's chain, `group_<id>`, which marks the
//!     connection with the group's [`mark`] (`ct mark`). An address in no group gets the default
//!     group's. Every later check keys on the connection's mark, so replies keep it while a device that moves
//!     gets its new group on its next request, even on an open connection. A packet from one of
//!     the box's own addresses is never marked (`fib saddr type local`): a broadcast or multicast
//!     the box sends on the LAN comes back to it too, and marked there with the default group, as
//!     coming in on the bridge from no known hardware address, it would be the box's own connection
//!     no longer, and `output` would drop it as routed, a DHCPNAK among them (#187).
//!     What a device answers through a VPN plugin's tunnel ([`TUNNEL`]) is marked with its group too,
//!     though the box opened the connection: a tunnel may lead on to the internet, so `input`
//!     drops what comes through one from a group without the internet, or whose internet is off
//!     ([`super::internet_off`]).
//!   - `input` (policy drop): the box's own traffic and the replies to it pass. From the LAN side (the
//!     bridge and each group VLAN's device), DNS, DHCP, mDNS, SSDP, ping and RADIUS ([`RADIUS`]) always pass, and
//!     management ([`MANAGEMENT`]) only for a group that has it, and sshd for every device in the debug profile only ([`Ruleset::admit_ssh`]). From
//!     any other port nothing passes but the replies to the DHCP client there.
//!   - `forward` (policy drop): first, with a WAN port, a counter of the replies forwarded in from
//!     it ([`counted_from_the_wan`]), which a version on trial reads as proof that the box routes.
//!     Then replies pass; a connection from the LAN goes out of the WAN port
//!     only for a group that has the internet, and back out of the LAN bridge, routed from one of
//!     the LAN's subnets to another (the group subnets), for any group: the bridge table's `output`
//!     decides whether it reaches its destination. Nothing is opened from outside.
//!   - `output`: what the box itself sends passes, but the plugins may have only so many connections
//!     open ([`MOST_FROM_PLUGINS`]), and fewer to the box itself ([`MOST_TO_THE_BOX`]), so that one that
//!     goes wrong takes neither the household's internet nor the web UI. Every plugin runs in one group of
//!     the image's ([`crate::plugins::GROUP`]) and may not leave it, and nothing else runs in it.
//!   - `postrouting`: NAT out of the WAN port.
//!   - `leaving`, only while the box leaves a line for another (#507): marks what is open on the old
//!     one, by the box's address its connections go out as, to be routed there still; and `left`, which
//!     takes that mark off again on the way out, where the rate limits go by theirs.
//!   - `captive`, only while a group is captive (before Activate): a captive group's DNS, to any
//!     address, is redirected to Unbound's captive listener ([`CAPTIVE_PORT`]), which answers every
//!     name with the appliance, and its plain HTTP to any address to the doorway ([`DOORWAY`]).
//!     `input` lets both through for it. It keys on the connection's mark too, so an address in no
//!     list is captive while the default group is.
//! - **`bridge`**: what passes between the served ports, which the bridge forwards without the inet
//!   table seeing it, and the pause.
//!   - `prerouting`: the same marking, with the same `groups` map and group chains.
//!   - `forward` (policy drop): a connection to a device is sent by the device's hardware
//!     address (`ether daddr vmap @destinations`) to `to_<id>`, which lets it through when the
//!     connection's mark is a group that reaches `<id>`. ARP passes. What a device answers is sent
//!     by its own hardware address to its own group's `to_<id>`, so it passes only while the group
//!     that opened the connection may still reach it: one that no longer may loses what was open too
//!     (#454). Broadcast and multicast pass only within a group that reaches itself: on its VLAN, and on
//!     the LAN untagged out of the ports its devices are on. The kernel learns those ports ([`Filled::Places`]) from
//!     what the devices send; a port no device was heard on yet gets them all.
//!   - `input` and `output`: a paused device (`@paused`) gets only ARP and DHCP from the box, and
//!     reaches nobody, both ways, open connections included.
//!   - `input` holds what a device answers another of the LAN's subnets, which the box routes, to the
//!     same as `forward` does.
//!   - `output` keeps what the box passes on of the devices' searches ([`crate::discovery`]) to the ports
//!     its group's devices are on in the same way.
//!   - `output` also sends a connection the box routed between the LAN's subnets on by its
//!     destination's hardware address (`@destinations`), as `forward` does between the served
//!     ports: so a group reaches another's devices through the box only as its rules say. The
//!     box's own connections carry no group's mark, so they pass, and so does whatever a plugin sends,
//!     whose tunnel to a device does carry one.
//!
//! **What a captive group sends that is dropped** is logged first, to the kernel's log and so the
//! journal, at most [`LOG_RATE`] packets a second per rule, with a prefix naming the group (`wrenway
//! setup dropped: `): in `input`, `forward` and each `to_<id>`. Nothing of it crosses the contract.
//!
//! Who is in which group, and who is paused, are set and map elements: the converger adds and
//! deletes them, never flushing, so a pause or a move changes only them. The rules change only when
//! a group's own rules, the default group or the WAN port do. Ports are matched by name, since a
//! replugged USB NIC is a new interface.
//!
//! The black hole has a third table, `netdev` ([`super::black_hole`]), which drops a black-holed
//! device's frames on the served ports before any of this sees them, and from Activate on other DHCP
//! servers' answers and router advertisements too ([`super::other_servers`]). The rate limits add their own
//! chains and maps, in `inet` and in the `netdev` table on the bridge's egress, from their module
//! ([`super::rate_limits::firewall`]).
//!
//! The counters add a set and a chain of their own to each of the two tables ([`super::counters`]).
//!
//! While a group's sites are counted, `forward` and `output` copy to the HAL what names the servers its
//! devices use ([`super::servers`]).
//!
//! Internet off adds a set and a chain of its own to the `inet` table ([`super::internet_off`]),
//! keyed on the connection's mark too.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use serde_json::{Value, json};
use wrenway_hal::Reachability;

use super::{BRIDGE, counters, networkd::vlan_interface, servers, unbound::CAPTIVE_PORT};
use crate::{
    discovery::{PASSED_ON, SSDP_PORT},
    drift::Area,
};

/// The name of each of the HAL's tables.
pub const TABLE: &str = "wrenway";

/// The core's served ports, management: its web UI and REST API, over HTTP and HTTPS.
pub const MANAGEMENT: [u16; 2] = [80, 443];

/// The appliance's DNS, DHCP server and mDNS ports, which every device on the LAN that isn't
/// paused reaches, and nothing on the WAN side does.
pub const DNS: u16 = 53;

/// How many connections the plugins may have open together, the image's closed ruleset as this one. The
/// kernel tracks 262,144 for the whole box, the household's included, and one that fills that table alone
/// would take the internet from everyone; a VPN for a whole household has some hundreds.
const MOST_FROM_PLUGINS: u32 = 4096;
/// How many TCP connections the plugins may have open together to the box itself, such as to the web UI
/// for the owner's devices outside, which come in through a VPN's plugin. The core may have 1024 files
/// open.
const MOST_TO_THE_BOX: u32 = 256;
pub const DHCP_SERVER: u16 = 67;
pub const MDNS: u16 = 5353;
pub const DHCP_CLIENT: u16 = 68;

/// The chain that keeps what the box passes on of the devices' searches to their group's ports.
const SEARCHES: &str = "searches";

/// The appliance's RADIUS server, which the LAN side reaches: the switches and access points are on
/// the LAN untagged, or on the VLAN of the Infrastructure network, a group the core hands like any
/// other. FreeRADIUS answers only the RADIUS area's clients ([`super::radius`]), by address and secret.
pub const RADIUS: u16 = super::radius::PORT;

/// The port of the tunnels a VPN's plugin has with devices, those at home included: WireGuard's in
/// Tailscale's (`plugins/tailscale/src/daemon.rs`).
pub const TUNNEL: u16 = 41641;

/// The debug profile's sshd, which only a HAL told so lets the LAN bridge reach ([`Ruleset::admit_ssh`]).
pub const SSH: u16 = 22;

/// The mark of a packet of a connection that stays on the line the box is leaving, which its routing rule
/// matches ([`super::LEAVING`]): a bit of its own beside the rate limits' marks, which such a packet has
/// too, and apart from the counters'.
pub const LEAVING_MARK: u32 = 0x4_0000;

/// The priority of the chains that mark each connection with its group: after connection tracking.
const MARKING: i32 = -150;

/// The priority of the chain that redirects a captive group: destination NAT's, after the marking.
const REDIRECTING: i32 = -100;

/// The chain that sends DNS from a group VLAN to the box on to the box's address on that VLAN.
pub const OWN_LISTENER: &str = "own_listener";

/// The doorway: plain HTTP on the core's served port, where a captive group's HTTP to any address
/// lands.
pub const DOORWAY: u16 = 80;

/// How many dropped packets a second each log rule logs at most, after a burst of [`LOG_BURST`].
const LOG_RATE: u32 = 10;
const LOG_BURST: u32 = 20;

/// A family of nftables tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    Inet,
    Bridge,
    Netdev,
}

impl Family {
    pub fn as_str(self) -> &'static str {
        match self {
            Family::Inet => "inet",
            Family::Bridge => "bridge",
            Family::Netdev => "netdev",
        }
    }
}

/// The HAL's whole ruleset: its tables, with their elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ruleset {
    pub tables: Vec<Table>,
}

/// One of the HAL's tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub family: Family,
    pub sets: Vec<Set>,
    /// The sets the kernel fills from the packets, by name: the HAL declares them, and neither writes
    /// nor checks what is in them.
    pub filled: Vec<Filled>,
    pub chains: Vec<Chain>,
}

/// A set the kernel fills from the packets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filled {
    /// The devices' bytes ([`super::counters`]).
    Counted(&'static str),
    /// The ports of the bridge a group's devices are heard on, on the LAN untagged ([`placed`]).
    Places(String),
}

impl Filled {
    fn name(&self) -> &str {
        match self {
            Filled::Counted(name) => name,
            Filled::Places(name) => name,
        }
    }

    fn declaration(&self, family: Family) -> Value {
        match self {
            Filled::Counted(name) => counters::declaration(family, name),
            Filled::Places(name) => json!({"set": {
                "family": family.as_str(), "table": TABLE, "name": name, "type": "ifname",
                "flags": ["timeout", "dynamic"], "timeout": PLACED_FOR, "size": MOST_PORTS,
            }}),
        }
    }
}

/// The ports any device is heard on, on the LAN untagged.
pub const PLACED: &str = "placed";

/// How long, in seconds, a port is a group's after its devices were last heard there: a day, so that a
/// computer that sleeps is still woken over the network.
const PLACED_FOR: u32 = 24 * 60 * 60;

/// The most ports a set of them holds: the kernel wants a number.
const MOST_PORTS: u32 = 256;

/// The set of the ports the group `id`'s devices are heard on.
pub fn placed(id: &str) -> String {
    format!("{PLACED}_{id}")
}

/// A chain: a base chain hooked into the kernel, or one jumped to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub name: String,
    pub hook: Option<Hook>,
    /// Each rule's expressions, as `nft -j` takes them.
    pub rules: Vec<Vec<Value>>,
}

/// Where a base chain hooks in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook {
    /// `filter` or `nat`.
    pub kind: &'static str,
    pub hook: &'static str,
    pub priority: i32,
    /// `accept` or `drop`.
    pub policy: &'static str,
    /// The interface a `netdev` chain hooks on; none in the other families.
    pub device: Option<String>,
}

/// A named set of hardware addresses or marks (`key`), or a map from them to `map`: `verdict` (a
/// chain to jump to), `mark` or `classid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    pub name: String,
    /// The area a difference in it is reported in: the one that renders it.
    pub area: Area,
    /// The type of its keys: [`HARDWARE_ADDRESS`] or [`MARK`].
    pub key: &'static str,
    pub map: Option<&'static str>,
    pub elements: BTreeSet<Element>,
}

/// A set keyed by hardware address.
pub const HARDWARE_ADDRESS: &str = "ether_addr";

/// A set keyed by mark, such as the groups' on their connections ([`mark`]).
pub const MARK: &str = "mark";

/// One element: its key, a hardware address (lowercase) or a mark (in decimal), and in a map what
/// it maps to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Element {
    pub address: String,
    pub data: Option<Data>,
}

/// What a map's element maps its address to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Data {
    /// A chain to jump to.
    Jump(String),
    /// A packet mark.
    Mark(u32),
    /// A tc class, as nft and tc write it: `1:1f3`, in hexadecimal.
    Class(String),
}

impl Element {
    /// A mark, as an element of a set keyed by [`MARK`].
    pub fn mark(mark: u32) -> Self {
        Element { address: mark.to_string(), data: None }
    }

    /// Its key as `nft -j` writes it: a mark is a number, and a hardware address is never one.
    pub fn key(&self) -> Value {
        match self.address.parse::<u32>() {
            Ok(mark) => json!(mark),
            Err(_) => json!(self.address),
        }
    }

    /// The element as `nft -j` writes it in `elem`.
    pub fn to_json(&self) -> Value {
        match &self.data {
            Some(Data::Jump(chain)) => json!([self.key(), {"jump": {"target": chain}}]),
            Some(Data::Mark(mark)) => json!([self.key(), mark]),
            Some(Data::Class(class)) => json!([self.key(), class]),
            None => self.key(),
        }
    }
}

impl std::fmt::Display for Element {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.data {
            Some(Data::Jump(chain)) => write!(f, "{} : jump {chain}", self.address),
            Some(Data::Mark(mark)) => write!(f, "{} : {mark:#x}", self.address),
            Some(Data::Class(class)) => write!(f, "{} : {class}", self.address),
            None => write!(f, "{}", self.address),
        }
    }
}

/// Where a set lives: its family, table and name.
pub type SetKey = (Family, String, String);

impl Ruleset {
    /// Lets the LAN bridge reach sshd ([`SSH`]) too: the debug profile's, which the HAL is told
    /// about on its command line. The shipped image has no sshd, and its HAL never does this.
    pub fn admit_ssh(&mut self) {
        let input = self
            .tables
            .iter_mut()
            .filter(|t| t.family == Family::Inet)
            .flat_map(|t| t.chains.iter_mut())
            .find(|c| c.name == "input");
        if let Some(input) = input {
            input.rules.push(vec![from_the_lan(), is(payload("tcp", "dport"), json!(SSH)), accept()]);
        }
    }

    /// The commands that make the tables, their sets (without elements), chains and rules, in that
    /// order, as `nft -j` takes them.
    pub fn structure(&self) -> Vec<Value> {
        let mut commands = Vec::new();
        for table in &self.tables {
            commands.push(json!({"add": {"table": table.id()}}));
        }
        for table in &self.tables {
            for set in &table.sets {
                commands.push(json!({"add": set.declaration(table.family)}));
            }
            for set in &table.filled {
                commands.push(json!({"add": set.declaration(table.family)}));
            }
            for chain in &table.chains {
                commands.push(json!({"add": {"chain": chain.declaration(table.family)}}));
            }
        }
        for table in &self.tables {
            for chain in &table.chains {
                for expr in &chain.rules {
                    let rule =
                        json!({"family": table.family.as_str(), "table": TABLE, "chain": chain.name, "expr": expr});
                    commands.push(json!({"add": {"rule": rule}}));
                }
            }
        }
        commands
    }

    /// The elements of each set.
    pub fn elements(&self) -> BTreeMap<SetKey, &BTreeSet<Element>> {
        self.sets().into_iter().map(|(key, set)| (key, &set.elements)).collect()
    }

    /// The sets the kernel fills, by their keys.
    pub fn filled(&self) -> BTreeSet<SetKey> {
        let keys = |t: &Table| {
            t.filled.iter().map(|s| (t.family, TABLE.to_string(), s.name().to_string())).collect::<Vec<_>>()
        };
        self.tables.iter().flat_map(keys).collect()
    }

    /// Every set and map the HAL fills, by its key.
    pub fn sets(&self) -> BTreeMap<SetKey, &Set> {
        self.tables
            .iter()
            .flat_map(|t| t.sets.iter().map(move |s| ((t.family, TABLE.to_string(), s.name.clone()), s)))
            .collect()
    }
}

impl Table {
    /// The table as `nft -j` names it.
    pub fn id(&self) -> Value {
        json!({"family": self.family.as_str(), "name": TABLE})
    }
}

impl Set {
    /// `{"set": …}` or `{"map": …}`, without its elements.
    pub fn declaration(&self, family: Family) -> Value {
        let mut set = json!({"family": family.as_str(), "table": TABLE, "name": self.name, "type": self.key});
        match self.map {
            Some(data) => {
                set["map"] = json!(data);
                json!({"map": set})
            }
            None => json!({"set": set}),
        }
    }
}

impl Chain {
    fn declaration(&self, family: Family) -> Value {
        let mut chain = json!({"family": family.as_str(), "table": TABLE, "name": self.name});
        if let Some(hook) = &self.hook {
            chain["type"] = json!(hook.kind);
            chain["hook"] = json!(hook.hook);
            chain["prio"] = json!(hook.priority);
            chain["policy"] = json!(hook.policy);
            if let Some(device) = &hook.device {
                chain["dev"] = json!(device);
            }
        }
        chain
    }
}

/// The mark of the group `id` on the connections its devices open: a hash of its id, so it is the
/// same in every run and after a restart, and never 0 (no group).
pub fn mark(id: &str) -> u32 {
    // FNV-1a, 32 bits.
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    hash.max(1)
}

/// The box's LAN side: the bridge, where the LAN and the group subnets are untagged, and each group
/// VLAN's device on it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanSide {
    /// Each group VLAN: its ID and the id of the group whose it is.
    pub vlans: Vec<(u16, String)>,
    /// The box's address in each group's subnet, by the group's id.
    pub addresses: BTreeMap<String, Ipv4Addr>,
}

impl LanSide {
    /// The LAN side with the group VLANs `vlans`, each with its group's id ([`super::group_vlans`]).
    pub fn of(vlans: &[(String, super::networkd::Vlan)]) -> Self {
        LanSide { vlans: vlans.iter().map(|(id, v)| (v.id, id.clone())).collect(), ..Default::default() }
    }

    /// The same, where the box has these `addresses` in the groups' subnets.
    pub fn at(self, addresses: BTreeMap<String, Ipv4Addr>) -> Self {
        LanSide { addresses, ..self }
    }

    /// Each interface of the LAN side by name: the bridge, then each group VLAN's device.
    pub fn interfaces(&self) -> Vec<String> {
        std::iter::once(BRIDGE.to_string()).chain(self.vlans.iter().map(|(id, _)| vlan_interface(*id))).collect()
    }

    /// A packet that came in on (`iifname`), or goes out of (`oifname`), the LAN side.
    pub fn matches(&self, key: &str) -> Value {
        is(meta(key), names(&self.interfaces()))
    }

    /// A packet that came in on no interface of the LAN side.
    fn not_from(&self) -> Value {
        is_not(meta("iifname"), names(&self.interfaces()))
    }
}

/// One interface's name, or an anonymous set of several.
fn names(names: &[String]) -> Value {
    match names {
        [one] => json!(one),
        many => json!({"set": many}),
    }
}

/// The lines the internet comes in on ([`super::render`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines {
    /// The interface of the line in use, where everything new goes out.
    pub wan: Option<String>,
    /// The interface of the line the box is leaving, and the box's address there: what is open on it
    /// goes on there (#507).
    pub leaving: Option<(String, Ipv4Addr)>,
    /// The box's addresses on the lines it has just left, whose TCP connections are ended.
    pub left: Vec<Ipv4Addr>,
    /// Whether the box has a line to change to: a phone was plugged in.
    pub changes: bool,
}

impl From<Option<&str>> for Lines {
    /// The one line of a box without a phone.
    fn from(wan: Option<&str>) -> Self {
        Lines { wan: wan.map(String::from), ..Lines::default() }
    }
}

impl Lines {
    /// The interfaces traffic goes out to the internet on, and comes back in.
    pub fn interfaces(&self) -> Vec<String> {
        self.wan.iter().chain(self.leaving.iter().map(|(interface, _)| interface)).cloned().collect()
    }
}

/// The ruleset for `reachability` on the `lan` side, with NAT and the internet out of `lines` (the WAN
/// port's interface now, or a phone's) when there is one. A connection is its group's by the initiator's
/// hardware address on the bridge (the LAN, untagged), and by the VLAN it came in on on a group
/// VLAN, whatever its hardware address: the switch or the access point put it there. Refuses a
/// hardware address that isn't one, or is in two groups, and two groups whose marks are the same.
pub fn ruleset(lines: impl Into<Lines>, lan: &LanSide, reachability: &Reachability) -> Result<Ruleset, String> {
    let lines = lines.into();
    let outside = lines.interfaces();
    let wan = (!outside.is_empty()).then(|| names(&outside));
    let sharing = reachability.sharing.iter().map(|a| hardware_address(a)).collect::<Result<Vec<_>, _>>()?;
    let groups = &reachability.groups;
    let mut marks: BTreeMap<u32, &str> = BTreeMap::new();
    for group in groups {
        if let Some(other) = marks.insert(mark(&group.id), &group.id) {
            return Err(format!("the groups {other:?} and {:?} would share a mark", group.id));
        }
    }
    let mut members: BTreeMap<String, &str> = BTreeMap::new();
    for group in groups {
        for device in &group.devices {
            let address = hardware_address(device)?;
            if let Some(other) = members.insert(address.clone(), &group.id) {
                return Err(format!("{address} is in both {other:?} and {:?}", group.id));
            }
        }
    }
    let paused = reachability.paused.iter().map(|a| hardware_address(a)).collect::<Result<BTreeSet<_>, _>>()?;
    let default = groups.iter().find(|g| g.id == reachability.default_group);
    let marks_of = |which: &dyn Fn(&wrenway_hal::AccessGroup) -> bool| -> Vec<u32> {
        let mut marks: Vec<u32> = groups.iter().filter(|g| which(g)).map(|g| mark(&g.id)).collect();
        marks.sort();
        marks
    };
    let elements = |chain: &dyn Fn(&str) -> String| -> BTreeSet<Element> {
        members
            .iter()
            .map(|(address, id)| Element { address: address.clone(), data: Some(Data::Jump(chain(id))) })
            .collect()
    };
    let group_chains: Vec<Chain> = groups
        .iter()
        .map(|g| Chain { name: group_chain(&g.id), hook: None, rules: vec![vec![set_ct_mark(mark(&g.id)), accept()]] })
        .collect();
    // Each group VLAN with the group whose it is: one the area doesn't name is the default group's.
    let vlans: Vec<(u16, &str)> = lan
        .vlans
        .iter()
        .filter_map(|(vlan, id)| {
            let group = groups.iter().find(|g| &g.id == id).or(default)?;
            Some((*vlan, group.id.as_str()))
        })
        .collect();
    // A connection on a group VLAN is its group's, by the VLAN; on the LAN untagged, by the
    // initiator's hardware address. `by_vlan` matches a VLAN's packets in the table's own terms.
    let marking = |by_vlan: &dyn Fn(u16) -> Value, lan: Option<Value>, which: &[Value]| {
        let rule = |from: Option<Value>, to: Value| from.into_iter().chain(which.iter().cloned()).chain([to]).collect();
        let mut rules: Vec<Vec<Value>> =
            vlans.iter().map(|(vlan, id)| rule(Some(by_vlan(*vlan)), jump(&group_chain(id)))).collect();
        rules.push(rule(lan.clone(), vmap(ether("saddr"), "groups")));
        if let Some(default) = default {
            rules.push(rule(lan, jump(&group_chain(&default.id))));
        }
        rules
    };
    let on_the_vlan = |vlan: u16| is(meta("iifname"), json!(vlan_interface(vlan)));

    // inet: what reaches the box, and what is routed through it.
    let from_the_lan = || lan.matches("iifname");
    let mut input = vec![
        vec![is(meta("iif"), json!("lo")), accept()],
        replies(),
        vec![from_the_lan(), is(payload("udp", "dport"), set(&[DNS, DHCP_SERVER, SSDP_PORT, MDNS])), accept()],
        vec![from_the_lan(), is(payload("tcp", "dport"), json!(DNS)), accept()],
        vec![from_the_lan(), is(payload("icmp", "type"), json!("echo-request")), accept()],
        // RADIUS, from the LAN side: the switches and access points are on the LAN untagged or on
        // the Infrastructure network's VLAN. FreeRADIUS answers only its clients.
        vec![from_the_lan(), is(payload("udp", "dport"), json!(RADIUS)), accept()],
    ];
    // A group without the internet has no tunnel to a VPN's plugin, which may lead there.
    let offline = marks_of(&|g| !g.internet);
    if !offline.is_empty() {
        input.insert(1, vec![is(payload("udp", "dport"), json!(TUNNEL)), is(ct("mark"), set(&offline)), drop()]);
    }
    let management = marks_of(&|g| g.management);
    if !management.is_empty() {
        input.push(vec![
            from_the_lan(),
            is(payload("tcp", "dport"), set(&MANAGEMENT)),
            is(ct("mark"), set(&management)),
            accept(),
        ]);
    }
    // A captive group's DNS and plain HTTP, redirected to the captive listener and the doorway.
    let captive = marks_of(&|g| g.captive);
    let mut redirects = Vec::new();
    if !captive.is_empty() {
        let captive_only = |protocol: &str, port: u16| {
            vec![from_the_lan(), is(payload(protocol, "dport"), json!(port)), is(ct("mark"), set(&captive))]
        };
        for (protocol, from, to) in [("udp", DNS, CAPTIVE_PORT), ("tcp", DNS, CAPTIVE_PORT), ("tcp", DOORWAY, DOORWAY)]
        {
            let mut redirect = captive_only(protocol, from);
            redirect.push(json!({"redirect": {"port": to}}));
            redirects.push(redirect);
        }
        for (protocol, port) in [("udp", CAPTIVE_PORT), ("tcp", CAPTIVE_PORT), ("tcp", DOORWAY)] {
            let mut rule = captive_only(protocol, port);
            rule.push(accept());
            input.push(rule);
        }
    }
    // What a captive group sends that is dropped, logged before the drop, naming the group.
    let logged: Vec<Vec<Value>> = groups.iter().filter(|g| g.captive).map(|g| log_drop(&g.id)).collect();
    input.push(vec![
        lan.not_from(),
        is(payload("udp", "sport"), json!(DHCP_SERVER)),
        is(payload("udp", "dport"), json!(DHCP_CLIENT)),
        accept(),
    ]);
    // What names the servers a group's devices use, copied to the HAL while its sites are counted.
    let counted: Vec<u32> = servers::counted(reachability).into_keys().collect();
    let of_the_counted = || is(ct("mark"), set(&counted));
    let mut forward = Vec::new();
    // The TCP connections of a line the box has just left are ended at the device, which opens them
    // again on the line in use. What still comes in on them is let through, so that a device that only
    // receives answers it, and learns.
    if !lines.left.is_empty() {
        let left: Vec<String> = lines.left.iter().map(ToString::to_string).collect();
        forward.push(vec![from_the_lan(), original(), is(out_as(), names(&left)), is_tcp(), reset()]);
    }
    if let Some(wan) = &wan {
        // A phone whose mobile internet the box uses gets none from the box: it would go in a circle.
        if !sharing.is_empty() {
            forward.push(vec![
                from_the_lan(),
                is(ether("saddr"), names(&sharing)),
                is(meta("oifname"), wan.clone()),
                drop(),
            ]);
        }
        forward.push(counted_from_the_wan(wan));
        if !counted.is_empty() {
            forward.push(servers::lookups(vec![is(meta("iifname"), wan.clone()), of_the_counted()]));
        }
        // A connection opened before its group lost the internet goes no further either way.
        if !offline.is_empty() {
            forward.push(vec![is(meta("iifname"), wan.clone()), is(ct("mark"), set(&offline)), drop()]);
        }
    }
    forward.push(replies());
    // Between the LAN's subnets: routed through the box, for a connection of any group. Whether its
    // destination's group may be reached is the bridge table's to say, as the box sends it on.
    let any_group = marks_of(&|_| true);
    if !any_group.is_empty() {
        forward.push(vec![from_the_lan(), lan.matches("oifname"), is(ct("mark"), set(&any_group)), accept()]);
    }
    let internet = marks_of(&|g| g.internet);
    let mut postrouting = Vec::new();
    if let Some(wan) = &wan {
        if !counted.is_empty() {
            let out = vec![from_the_lan(), is(meta("oifname"), wan.clone()), of_the_counted()];
            forward.push(servers::openings(out));
        }
        if !internet.is_empty() {
            let out = || vec![from_the_lan(), is(meta("oifname"), wan.clone()), is(ct("mark"), set(&internet))];
            // One that was open on a line that is gone can't go on: the device is told at once, not
            // once it has waited for an answer.
            if lines.changes {
                forward.push([out(), vec![in_the_middle(), is_new(), reset()]].concat());
            }
            forward.push([out(), vec![counters::count_and_accept()]].concat());
        }
        postrouting.push(vec![is(meta("oifname"), wan.clone()), json!({"masquerade": null})]);
    }
    input.extend(logged.iter().cloned());
    forward.extend(logged.iter().cloned());
    let mut output = vec![many_from_plugins(), many_to_the_box_from_plugins()];
    if !counted.is_empty() {
        output.push(servers::lookups(vec![lan.matches("oifname"), of_the_counted()]));
    }
    let on_the_bridge = || Some(is(meta("iifname"), json!(BRIDGE)));
    let mut inet_chains = vec![
        base(
            "prerouting",
            hook("filter", "prerouting", MARKING, "accept"),
            [
                vec![vec![from_the_box(), accept()]],
                marking(&on_the_vlan, on_the_bridge(), &[original()]),
                marking(&on_the_vlan, on_the_bridge(), &through_a_tunnel()),
            ]
            .concat(),
        ),
        base("input", hook("filter", "input", 0, "drop"), input),
        base("forward", hook("filter", "forward", 0, "drop"), forward),
        base("output", hook("filter", "output", 0, "accept"), output),
        base("postrouting", hook("nat", "postrouting", 100, "accept"), postrouting),
    ];
    // What is open on the line the box is leaving is routed there still, by its mark ([`super::LEAVING`]):
    // beside the rate limits' mark, which stands by then, and alone is what sorts it on the way out.
    if let Some((interface, address)) = &lines.leaving {
        let open = vec![from_the_lan(), original(), is(out_as(), json!(address)), marked("|", LEAVING_MARK)];
        inet_chains.push(base("leaving", hook("filter", "prerouting", 1, "accept"), vec![open]));
        let routed = vec![is(meta("oifname"), json!(interface)), marked("&", !LEAVING_MARK)];
        inet_chains.push(base("left", hook("filter", "postrouting", 0, "accept"), vec![routed]));
    }
    if !redirects.is_empty() {
        inet_chains.push(base("captive", hook("nat", "prerouting", REDIRECTING, "accept"), redirects));
    }
    // DNS from a group VLAN to the box lands on the box's address on that VLAN, whose listener's
    // view is its group's. After a captive group's redirect, which wins.
    if !lan.vlans.is_empty() {
        let tagged = lan.interfaces()[1..].to_vec();
        let to_the_box = is(json!({"fib": {"result": "type", "flags": ["daddr"]}}), json!("local"));
        let own = ["udp", "tcp"]
            .map(|protocol| {
                vec![
                    is(meta("iifname"), names(&tagged)),
                    to_the_box.clone(),
                    is(payload(protocol, "dport"), json!(DNS)),
                    json!({"redirect": null}),
                ]
            })
            .to_vec();
        inet_chains.push(base(OWN_LISTENER, hook("nat", "prerouting", REDIRECTING + 1, "accept"), own));
    }
    inet_chains.push(counters::upload());
    inet_chains.extend(group_chains.iter().cloned());
    let inet = Table {
        family: Family::Inet,
        sets: vec![Set {
            name: "groups".into(),
            area: Area::Reachability,
            key: HARDWARE_ADDRESS,
            map: Some("verdict"),
            elements: elements(&group_chain),
        }],
        filled: vec![Filled::Counted(counters::UP)],
        chains: inet_chains,
    };

    // bridge: between the served ports, and the pause.
    let paused_in = |direction: &str, dhcp: Value| {
        vec![
            vec![is(ether(direction), json!("@paused")), is(meta("protocol"), json!("arp")), accept()],
            vec![is(ether(direction), json!("@paused")), dhcp, accept()],
            vec![is(ether(direction), json!("@paused")), drop()],
        ]
    };
    // A frame's ARP is told by its protocol, not its Ethernet type: the bridge filters by VLAN, so
    // past its ingress every frame carries its VLAN's tag, VLAN 1's too, and the type is the tag's.
    let mut between = vec![
        vec![is(ether("saddr"), json!("@paused")), drop()],
        vec![is(ether("daddr"), json!("@paused")), drop()],
        vec![is(meta("protocol"), json!("arp")), accept()],
    ];
    // By a device's own place, `address` in the frame: its group's chain, by its VLAN, or on the LAN
    // untagged by its hardware address, `which` the packets are.
    let to_the_vlan = |vlan: u16, id: &str| vec![vlan_id(vlan), jump(&to_chain(id))];
    let by_group = |which: Vec<Value>, address: &str| -> Vec<Vec<Value>> {
        let mut rules: Vec<_> =
            vlans.iter().map(|(vlan, id)| [which.clone(), to_the_vlan(*vlan, id)].concat()).collect();
        rules.push([which.clone(), vec![vmap(ether(address), "destinations")]].concat());
        rules.extend(default.map(|default| [which.clone(), vec![jump(&to_chain(&default.id))]].concat()));
        rules
    };
    // What a device answers passes only while the group that opened the connection may still reach the
    // device's own: a group that no longer may loses what was open too, both ways (#454).
    between.extend(by_group(answers(), "saddr"));
    // To everyone: within the group of whoever sends it. A group's VLAN holds nobody else's devices; the
    // LAN untagged holds every group's, so there it goes to the ports where that group's devices are.
    let within_itself = marks_of(&|g| g.reaches.contains(&g.id));
    if !within_itself.is_empty() {
        let theirs = || vec![group_addressed(), is(ct("mark"), set(&within_itself))];
        if !vlans.is_empty() {
            let tagged: Vec<u16> = vlans.iter().map(|(vlan, _)| *vlan).collect();
            between.push([theirs(), vec![is(payload("vlan", "id"), set(&tagged)), accept()]].concat());
        }
        for group in groups.iter().filter(|g| g.reaches.contains(&g.id)) {
            let its = [group_addressed(), is(ct("mark"), json!(mark(&group.id)))];
            between
                .push([&its[..], &[is(meta("oifname"), json!(format!("@{}", placed(&group.id)))), accept()]].concat());
        }
        between.push([theirs(), vec![is_not(meta("oifname"), json!(format!("@{PLACED}"))), accept()]].concat());
    }
    between.push(vec![group_addressed(), drop()]);
    // To a device on a group VLAN: its group is the VLAN's; on the LAN untagged, its hardware
    // address's.
    between.extend(by_group(vec![], "daddr"));
    // What the box sends out of the bridge: a connection a device opened, routed from one of the
    // LAN's subnets to another, goes on to its destination by the same rules as between the served
    // ports, by the destination's VLAN or hardware address. The box's own connections carry no
    // group's mark.
    let mut out = paused_in("daddr", is(payload("udp", "sport"), json!(DHCP_SERVER)));
    let mut into = paused_in("saddr", is(payload("udp", "dport"), json!(DHCP_SERVER)));
    out.push(counters::download());
    if !any_group.is_empty() {
        let routed = || vec![original(), is(ct("mark"), set(&any_group))];
        out.push(vec![from_a_plugin(), accept()]);
        out.extend(by_group(routed(), "daddr"));
        out.push([routed(), vec![drop()]].concat());
        // What a device answers another of the LAN's subnets comes in here, and is held to the same as
        // between the served ports. What it answers a VPN plugin's tunnel carries its own group's mark.
        into.push([through_a_tunnel().to_vec(), vec![accept()]].concat());
        into.extend(by_group([answers(), vec![is(ct("mark"), set(&any_group))]].concat(), "saddr"));
    }
    // What the box passes on of the devices' searches goes where the group is whose subnet it comes from: on its VLAN, or on the LAN untagged out of the ports its devices are on.
    let on_a_vlan = |ids: &[u16]| is(payload("vlan", "id"), set(ids));
    let tagged: Vec<u16> = vlans.iter().map(|(vlan, _)| *vlan).collect();
    let addresses: Vec<_> = lan.addresses.iter().filter(|(id, _)| groups.iter().any(|g| g.id == **id)).collect();
    let mut searches = Vec::new();
    if !tagged.is_empty() {
        searches.push(vec![on_a_vlan(&tagged), json!({"return": null})]);
    }
    for (id, address) in &addresses {
        searches.push(vec![
            is(payload("ip", "saddr"), json!(address)),
            is(meta("oifname"), json!(format!("@{PLACED}"))),
            is_not(meta("oifname"), json!(format!("@{}", placed(id)))),
            drop(),
        ]);
    }
    if !addresses.is_empty() {
        out.push(vec![group_addressed(), is(payload("ip", "dscp"), json!(PASSED_ON)), jump(SEARCHES)]);
    }
    let places = std::iter::once(PLACED.to_string()).chain(groups.iter().map(|g| placed(&g.id)));
    let places: Vec<Filled> = places.map(Filled::Places).collect();
    let mut bridge_chains = vec![
        base("prerouting", hook("filter", "prerouting", MARKING, "accept"), marking(&vlan_id, None, &[original()])),
        base("input", hook("filter", "input", 0, "accept"), into),
        base("forward", hook("filter", "forward", 0, "drop"), between),
        base("output", hook("filter", "output", 0, "accept"), out),
    ];
    if !addresses.is_empty() {
        bridge_chains.push(Chain { name: SEARCHES.into(), hook: None, rules: searches });
    }
    // The bridge's own marking also learns which port the group's device is on, on the LAN untagged: a
    // frame on the group's VLAN is marked before. An untagged one has no VLAN yet here.
    bridge_chains.extend(groups.iter().zip(group_chains).map(|(group, mut chain)| {
        let own: Vec<u16> = vlans.iter().filter(|(_, id)| *id == group.id).map(|(vlan, _)| *vlan).collect();
        let heard = |set: String| {
            let opening = json!({"match": {"op": "in", "left": ct("state"), "right": "new"}});
            let update = json!({"set": {"op": "update", "elem": meta("iifname"), "set": format!("@{set}")}});
            vec![opening, update]
        };
        let mut before = vec![heard(placed(&group.id)), heard(PLACED.into())];
        if !own.is_empty() {
            before.insert(0, [vec![on_a_vlan(&own)], chain.rules[0].clone()].concat());
        }
        chain.rules.splice(0..0, before);
        chain
    }));
    for group in groups {
        let reached_by = marks_of(&|g| g.reaches.contains(&group.id));
        let mut rules = Vec::new();
        if !reached_by.is_empty() {
            rules.push(vec![is(ct("mark"), set(&reached_by)), accept()]);
        }
        rules.extend(logged.iter().cloned());
        rules.push(vec![drop()]);
        bridge_chains.push(Chain { name: to_chain(&group.id), hook: None, rules });
    }
    let bridge = Table {
        family: Family::Bridge,
        sets: vec![
            Set {
                name: "groups".into(),
                area: Area::Reachability,
                key: HARDWARE_ADDRESS,
                map: Some("verdict"),
                elements: elements(&group_chain),
            },
            Set {
                name: "destinations".into(),
                area: Area::Reachability,
                key: HARDWARE_ADDRESS,
                map: Some("verdict"),
                elements: elements(&to_chain),
            },
            Set {
                name: "paused".into(),
                area: Area::Reachability,
                key: HARDWARE_ADDRESS,
                map: None,
                elements: paused.into_iter().map(|address| Element { address, data: None }).collect(),
            },
        ],
        filled: std::iter::once(Filled::Counted(counters::DOWN)).chain(places).collect(),
        chains: bridge_chains,
    };

    Ok(Ruleset { tables: vec![inet, bridge] })
}

/// The chain that marks a connection opened by a device of the group `id`.
pub fn group_chain(id: &str) -> String {
    format!("group_{id}")
}

/// The chain that says which groups may open connections to a device of the group `id`.
pub fn to_chain(id: &str) -> String {
    format!("to_{id}")
}

/// A hardware address, lowercase as nft lists it; refused unless it is six hexadecimal octets.
pub(crate) fn hardware_address(address: &str) -> Result<String, String> {
    let octets: Vec<&str> = address.split(':').collect();
    let valid = octets.len() == 6 && octets.iter().all(|o| o.len() == 2 && o.chars().all(|c| c.is_ascii_hexdigit()));
    if valid { Ok(address.to_ascii_lowercase()) } else { Err(format!("{address:?} isn't a hardware address")) }
}

fn base(name: &str, hook: Hook, rules: Vec<Vec<Value>>) -> Chain {
    Chain { name: name.into(), hook: Some(hook), rules }
}

fn hook(kind: &'static str, hook: &'static str, priority: i32, policy: &'static str) -> Hook {
    Hook { kind, hook, priority, policy, device: None }
}

fn meta(key: &str) -> Value {
    json!({"meta": {"key": key}})
}

pub(super) fn payload(protocol: &str, field: &str) -> Value {
    json!({"payload": {"protocol": protocol, "field": field}})
}

pub(super) fn ether(field: &str) -> Value {
    payload("ether", field)
}

pub(super) fn ct(key: &str) -> Value {
    json!({"ct": {"key": key}})
}

pub(super) fn is(left: Value, right: Value) -> Value {
    json!({"match": {"op": "==", "left": left, "right": right}})
}

fn is_not(left: Value, right: Value) -> Value {
    json!({"match": {"op": "!=", "left": left, "right": right}})
}

/// One value, or an anonymous set of several.
pub(super) fn set<T: Into<Value> + Copy>(values: &[T]) -> Value {
    match values {
        [one] => (*one).into(),
        many => json!({"set": many.iter().map(|v| (*v).into()).collect::<Vec<Value>>()}),
    }
}

/// A frame tagged with the VLAN `id`.
fn vlan_id(id: u16) -> Value {
    is(payload("vlan", "id"), json!(id))
}
/// Changes the packet's mark by `bits`: adds them (`|`), or keeps no others (`&`).
fn marked(op: &str, bits: u32) -> Value {
    json!({"mangle": {"key": meta("mark"), "value": {op: [meta("mark"), bits]}}})
}

fn from_the_lan() -> Value {
    is(meta("iifname"), json!(BRIDGE))
}

/// What a plugin sends.
fn from_a_plugin() -> Value {
    is(meta("skgid"), json!(crate::plugins::GROUP))
}

/// What a device answers through the tunnel that a VPN's plugin opened to it.
fn through_a_tunnel() -> [Value; 2] {
    [is(ct("direction"), json!("reply")), is(payload("udp", "dport"), json!(TUNNEL))]
}

/// A connection a plugin opens beyond the [`MOST_FROM_PLUGINS`] all of them have open: it isn't.
fn many_from_plugins() -> Vec<Value> {
    vec![
        from_a_plugin(),
        json!({"match": {"op": "in", "left": ct("state"), "right": "new"}}),
        json!({"ct count": {"val": MOST_FROM_PLUGINS, "inv": true}}),
        drop(),
    ]
}

/// The same for the connections the plugins open to the box itself, beyond [`MOST_TO_THE_BOX`].
fn many_to_the_box_from_plugins() -> Vec<Value> {
    vec![
        from_a_plugin(),
        is(json!({"fib": {"result": "type", "flags": ["daddr"]}}), json!("local")),
        is(meta("l4proto"), json!("tcp")),
        json!({"match": {"op": "in", "left": ct("state"), "right": "new"}}),
        json!({"ct count": {"val": MOST_TO_THE_BOX, "inv": true}}),
        drop(),
    ]
}

/// Counts the packets forwarded in from the WAN port in a connection's reply direction: traffic
/// that went out through the box and came back. A version on trial (`wrenway-trial`) is kept only
/// once this has counted one, after Activate (docs/design/upgrades.md, "The trial"). It passes
/// everything on to the next rule. Every packet in from the WAN port is marked on the way, for the
/// device's byte count ([`counters`]).
fn counted_from_the_wan(wan: &Value) -> Vec<Value> {
    vec![
        is(meta("iifname"), wan.clone()),
        counters::mark_from_the_wan(),
        is(ct("direction"), json!("reply")),
        json!({"counter": null}),
    ]
}

/// Established traffic also includes requests on an open connection. Only the return
/// direction may skip the current group's checks (#228).
fn replies() -> Vec<Value> {
    [answers(), vec![accept()]].concat()
}

/// What answers an open connection.
fn answers() -> Vec<Value> {
    vec![
        is(ct("direction"), json!("reply")),
        json!({"match": {"op": "in", "left": ct("state"), "right": ["established", "related"]}}),
    ]
}

/// The box's address a connection goes out to the internet as: the one it has on the connection's line.
fn out_as() -> Value {
    json!({"ct": {"key": "ip daddr", "dir": "reply"}})
}

fn is_tcp() -> Value {
    is(meta("l4proto"), json!("tcp"))
}

fn is_new() -> Value {
    json!({"match": {"op": "in", "left": ct("state"), "right": "new"}})
}

/// A TCP packet that opens no connection.
fn in_the_middle() -> Value {
    let flags = json!({"&": [payload("tcp", "flags"), {"|": ["fin", "syn", "rst", "ack"]}]});
    is_not(flags, json!("syn"))
}

/// Refuses a TCP packet as the far end of a connection that is gone would.
fn reset() -> Value {
    json!({"reject": {"type": "tcp reset"}})
}

fn original() -> Value {
    is(ct("direction"), json!("original"))
}

/// A packet from one of the box's own addresses.
fn from_the_box() -> Value {
    is(json!({"fib": {"result": "type", "flags": ["saddr"]}}), json!("local"))
}

/// A frame to a broadcast or multicast address.
fn group_addressed() -> Value {
    is(json!({"&": [ether("daddr"), "01:00:00:00:00:00"]}), json!("01:00:00:00:00:00"))
}

/// Logs a packet of the group `id`'s that is about to be dropped, to the kernel's log (and so the
/// journal), at most [`LOG_RATE`] a second, with a prefix naming the group. It decides nothing.
fn log_drop(id: &str) -> Vec<Value> {
    // The kernel takes a prefix of at most 127 bytes.
    let name: String = id.chars().take(64).collect();
    vec![
        is(ct("mark"), json!(mark(id))),
        json!({"limit": {"rate": LOG_RATE, "burst": LOG_BURST, "per": "second"}}),
        json!({"log": {"prefix": format!("wrenway {name} dropped: "), "level": "info"}}),
    ]
}

fn set_ct_mark(mark: u32) -> Value {
    json!({"mangle": {"key": ct("mark"), "value": mark}})
}

fn vmap(key: Value, map: &str) -> Value {
    json!({"vmap": {"key": key, "data": format!("@{map}")}})
}

fn jump(chain: &str) -> Value {
    json!({"jump": {"target": chain}})
}

pub(super) fn accept() -> Value {
    json!({"accept": null})
}

pub(super) fn drop() -> Value {
    json!({"drop": null})
}

#[cfg(test)]
pub(crate) mod tests {
    use wrenway_hal::AccessGroup;

    use super::*;

    pub fn group(id: &str, devices: &[&str], reaches: &[&str], internet: bool, management: bool) -> AccessGroup {
        AccessGroup {
            id: id.into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
            reaches: reaches.iter().map(|r| r.to_string()).collect(),
            internet,
            management,
            captive: false,
            sites: false,
        }
    }

    /// Home reaches itself and the IoT group, the internet and management; IoT reaches nothing, and
    /// is the default group.
    pub fn reachability() -> Reachability {
        Reachability {
            groups: vec![
                group("home", &["02:00:00:00:00:01", "02:00:00:00:00:02"], &["home", "iot"], true, true),
                group("iot", &["02:00:00:00:00:03"], &[], false, false),
            ],
            default_group: "iot".into(),
            black_hole: vec![],
            black_hole_ports: vec![],
            paused: vec!["02:00:00:00:00:02".into()],
            ..Reachability::default()
        }
    }

    fn table(ruleset: &Ruleset, family: Family) -> &Table {
        ruleset.tables.iter().find(|t| t.family == family).unwrap()
    }

    fn chain<'a>(table: &'a Table, name: &str) -> &'a Chain {
        table.chains.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no chain {name}"))
    }

    fn elements(table: &Table, set: &str) -> Vec<String> {
        table.sets.iter().find(|s| s.name == set).unwrap().elements.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_groups_mark_is_its_ids_and_never_0() {
        assert_eq!(mark("home"), mark("home"));
        assert_ne!(mark("home"), mark("iot"));
        assert_ne!(mark(""), 0);
    }

    #[test]
    fn each_device_jumps_to_its_groups_chain_which_marks_the_connection() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();

        for family in [Family::Inet, Family::Bridge] {
            let table = table(&ruleset, family);
            assert_eq!(
                elements(table, "groups"),
                [
                    "02:00:00:00:00:01 : jump group_home",
                    "02:00:00:00:00:02 : jump group_home",
                    "02:00:00:00:00:03 : jump group_iot"
                ]
            );
            assert_eq!(chain(table, "group_home").rules.last(), Some(&vec![set_ct_mark(mark("home")), accept()]));
        }
        let bridge = table(&ruleset, Family::Bridge);
        assert_eq!(elements(bridge, "destinations")[2], "02:00:00:00:00:03 : jump to_iot");
        assert_eq!(elements(bridge, "paused"), ["02:00:00:00:00:02"]);
    }

    #[test]
    fn what_is_for_everyone_stays_on_the_groups_vlan_and_on_the_ports_its_devices_are_on() {
        let addresses =
            [("home".to_string(), Ipv4Addr::new(192, 168, 42, 1)), ("gone".into(), Ipv4Addr::new(10, 0, 0, 1))];
        let ruleset = ruleset(Some("wp1"), &vlans().at(addresses.into()), &reachability()).unwrap();
        let bridge = table(&ruleset, Family::Bridge);
        let out_of = |op: &str, set: &str| json!({"match": {"op": op, "left": meta("oifname"), "right": set}});
        let home = || is(ct("mark"), json!(mark("home")));

        let between = &chain(bridge, "forward").rules;
        let to_everyone: Vec<_> = between.iter().filter(|r| r[0] == group_addressed()).collect();
        let on_a_vlan = is(payload("vlan", "id"), set(&[10u16, 20, 30]));
        assert_eq!(
            to_everyone,
            [
                &vec![group_addressed(), home(), on_a_vlan, accept()],
                &vec![group_addressed(), home(), out_of("==", "@placed_home"), accept()],
                &vec![group_addressed(), home(), out_of("!=", "@placed"), accept()],
                &vec![group_addressed(), drop()],
            ],
            "only Home reaches itself"
        );
        let learnt = |chain: &Chain| {
            let sets = chain.rules.iter().flatten().filter_map(|e| e["set"]["set"].as_str());
            sets.map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(learnt(chain(bridge, "group_iot")), ["@placed_iot", "@placed"]);
        assert_eq!(learnt(chain(table(&ruleset, Family::Inet), "group_iot")), Vec::<String>::new());
        assert_eq!(chain(bridge, "output").rules.last().unwrap().last(), Some(&jump("searches")));
        let searches = &chain(bridge, "searches").rules;
        assert_eq!(searches.len(), 2, "on a VLAN, and for a group there is alone");
        let from_homes = is(payload("ip", "saddr"), json!("192.168.42.1"));
        assert_eq!(searches[1], [from_homes, out_of("==", "@placed"), out_of("!=", "@placed_home"), drop()]);
    }

    #[test]
    fn an_address_in_no_group_gets_the_default_groups_mark() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();

        let marking = &chain(table(&ruleset, Family::Inet), "prerouting").rules;
        let lan = || is(meta("iifname"), json!("lan"));
        let marks = |which: &[Value]| {
            let to = [vmap(ether("saddr"), "groups"), jump("group_iot")];
            to.map(|to| [vec![lan()], which.to_vec(), vec![to]].concat())
        };
        assert_eq!(marking[1..], [marks(&[original()]), marks(&through_a_tunnel())].concat());
        let between = &chain(table(&ruleset, Family::Bridge), "forward").rules;
        assert_eq!(between.last(), Some(&vec![jump("to_iot")]));
    }

    /// A broadcast the box sends on the LAN, such as a DHCPNAK, comes back to it too: marked there
    /// with the default group, `output` would take it for routed and drop it (#187).
    #[test]
    fn the_boxs_own_packets_are_marked_with_no_group_before_anything_else() {
        for lan_side in [Default::default(), vlans()] {
            let ruleset = ruleset(Some("wp1"), &lan_side, &reachability()).unwrap();

            let marking = &chain(table(&ruleset, Family::Inet), "prerouting").rules;
            assert_eq!(marking[0], [from_the_box(), accept()]);
            assert!(!marking[1..].iter().flatten().any(|e| e == &from_the_box()));
        }
    }

    #[test]
    fn a_group_is_reached_by_the_marks_of_the_groups_that_reach_it_and_by_nothing_else() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let bridge = table(&ruleset, Family::Bridge);

        assert_eq!(chain(bridge, "to_iot").rules, [vec![is(ct("mark"), json!(mark("home"))), accept()], vec![drop()]]);
        assert_eq!(chain(bridge, "to_home").rules[0][0], is(ct("mark"), json!(mark("home"))));
    }

    #[test]
    fn radius_reaches_the_box_from_the_lan_side_whatever_the_group_so_from_the_infrastructure_vlan_too() {
        let ruleset = ruleset(Some("wp1"), &vlans(), &reachability()).unwrap();
        let input = &chain(table(&ruleset, Family::Inet), "input").rules;

        let radius: Vec<_> =
            input.iter().filter(|rule| rule.contains(&is(payload("udp", "dport"), json!(1812)))).collect();
        let lan_side = json!({"set": ["lan", "lan.10", "lan.20", "lan.30"]});
        assert_eq!(radius, [&vec![is(meta("iifname"), lan_side), is(payload("udp", "dport"), json!(1812)), accept()]]);
    }

    #[test]
    fn management_and_the_internet_are_for_the_marks_of_the_groups_that_have_them() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let inet = table(&ruleset, Family::Inet);

        let input = &chain(inet, "input").rules;
        let tunnel = vec![is(payload("udp", "dport"), json!(41641)), is(ct("mark"), json!(mark("iot"))), drop()];
        assert_eq!(input[1..3], [tunnel, replies()], "nor through a VPN's plugin");
        let management = &input[7];
        assert_eq!(management[1], is(payload("tcp", "dport"), json!({"set": [80, 443]})));
        assert_eq!(management[2], is(ct("mark"), json!(mark("home"))));
        let cut = [is(meta("iifname"), json!("wp1")), is(ct("mark"), json!(mark("iot"))), drop()];
        assert_eq!(chain(inet, "forward").rules[1], cut, "what it had open is cut too");
        let internet = &chain(inet, "forward").rules[4];
        assert_eq!(internet[1], is(meta("oifname"), json!("wp1")));
        assert_eq!(internet[2], is(ct("mark"), json!(mark("home"))));
        assert_eq!(
            chain(inet, "postrouting").rules,
            [vec![is(meta("oifname"), json!("wp1")), json!({"masquerade": null})]]
        );
    }

    #[test]
    fn the_plugins_have_only_so_many_connections_open_and_all_else_the_box_sends_passes() {
        for reachability in [reachability(), Reachability::default()] {
            let ruleset = ruleset(Some("wp1"), &vlans(), &reachability).unwrap();
            let output = chain(table(&ruleset, Family::Inet), "output");

            assert_eq!(output.hook.as_ref().unwrap().policy, "accept");
            let own = json!({"fib": {"result": "type", "flags": ["daddr"]}});
            let new = json!({"match": {"op": "in", "left": ct("state"), "right": "new"}});
            let over = |most: u32| json!({"ct count": {"val": most, "inv": true}});
            let plugins = is(meta("skgid"), json!("wrenway-plugins"));
            let tcp = is(meta("l4proto"), json!("tcp"));
            let all = vec![plugins.clone(), new.clone(), over(4096), drop()];
            let to_the_box = vec![plugins, is(own, json!("local")), tcp, new, over(256), drop()];
            assert_eq!(output.rules, [all, to_the_box]);
        }
    }

    /// Every group's mark, as the rules list them: the connections a device opened.
    fn any_group() -> Value {
        let mut marks = [mark("home"), mark("iot")];
        marks.sort();
        json!({"set": marks})
    }

    #[test]
    fn with_no_wan_nothing_goes_out_or_is_masqueraded_but_the_lans_subnets_are_routed_between() {
        let ruleset = ruleset(None, &Default::default(), &reachability()).unwrap();
        let inet = table(&ruleset, Family::Inet);

        let routed = vec![from_the_lan(), is(meta("oifname"), json!("lan")), is(ct("mark"), any_group()), accept()];
        assert_eq!(chain(inet, "forward").rules, [replies(), routed]);
        assert!(chain(inet, "postrouting").rules.is_empty());
    }

    fn forwarded(lines: impl Into<Lines>, reachability: &Reachability) -> Vec<Vec<Value>> {
        let ruleset = ruleset(lines, &Default::default(), reachability).unwrap();
        chain(table(&ruleset, Family::Inet), "forward").rules.clone()
    }

    #[test]
    fn while_a_line_is_left_what_is_open_on_it_is_marked_and_both_go_out() {
        let phone = Ipv4Addr::new(192, 0, 2, 150);
        let lines = Lines { leaving: Some(("usb0".into(), phone)), ..Some("wp1").into() };
        let ruleset = ruleset(lines, &Default::default(), &reachability()).unwrap();
        let inet = table(&ruleset, Family::Inet);

        let mark = |op: &str, bits: u32| json!({"mangle": {"key": meta("mark"), "value": {op: [meta("mark"), bits]}}});
        assert_eq!(
            chain(inet, "leaving").rules,
            [vec![from_the_lan(), original(), is(out_as(), json!(phone)), mark("|", 0x4_0000)]],
            "beside the rate limit's mark"
        );
        assert_eq!(chain(inet, "left").rules, [[is(meta("oifname"), json!("usb0")), mark("&", 0xfffb_ffff)]]);
        assert_eq!(
            chain(inet, "postrouting").rules,
            [[is(meta("oifname"), json!({"set": ["wp1", "usb0"]})), json!({"masquerade": null})]]
        );
    }

    #[test]
    fn what_is_open_on_a_line_just_left_is_reset_before_anything_else() {
        let left = Ipv4Addr::new(192, 0, 2, 150);
        let rules = forwarded(Lines { left: vec![left], ..Some("wp1").into() }, &reachability());

        assert_eq!(rules[0], [from_the_lan(), original(), is(out_as(), json!("192.0.2.150")), is_tcp(), reset()]);
    }

    #[test]
    fn a_tcp_connection_the_box_doesnt_know_is_reset_only_where_there_is_a_line_to_change_to() {
        let resets = |lines: Lines| {
            let rules = forwarded(lines, &reachability());
            rules.iter().filter(|rule| rule.last() == Some(&reset())).count()
        };

        assert_eq!(resets(Some("wp1").into()), 0);
        assert_eq!(resets(Lines { changes: true, ..Some("wp1").into() }), 1);
    }

    #[test]
    fn the_phone_in_use_gets_no_internet_from_the_box_and_everything_else_as_before() {
        let sharing = Reachability { sharing: vec!["02:00:00:00:00:01".into()], ..reachability() };

        let rules = forwarded(Some("usb0"), &sharing);

        let dropped = [
            from_the_lan(),
            is(ether("saddr"), json!("02:00:00:00:00:01")),
            is(meta("oifname"), json!("usb0")),
            drop(),
        ];
        assert_eq!(rules[0], dropped);
        assert_eq!(rules[1..], forwarded(Some("usb0"), &reachability()));
    }

    #[test]
    fn replies_forwarded_in_from_the_wan_are_counted_first_and_pass_on() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let first = &chain(table(&ruleset, Family::Inet), "forward").rules[0];
        assert_eq!(
            first,
            &vec![
                is(meta("iifname"), json!("wp1")),
                counters::mark_from_the_wan(),
                is(ct("direction"), json!("reply")),
                json!({"counter": null})
            ]
        );
    }

    #[test]
    fn while_a_groups_sites_are_counted_its_openings_and_its_answers_to_lookups_are_copied_and_nobody_elses() {
        let mut counting = reachability();
        counting.groups[0].sites = true;
        // One without the internet has no sites, whatever it is asked.
        counting.groups[1].sites = true;
        let rules = |reachability: &Reachability, wan, name: &str| {
            let ruleset = ruleset(wan, &vlans(), reachability).unwrap();
            chain(table(&ruleset, Family::Inet), name).rules.clone()
        };
        let of_home = is(ct("mark"), json!(mark("home")));
        let at_most = json!({"limit": {"rate": 5000, "burst": 5000, "per": "second"}});
        let copy = json!({"log": {"group": 390, "snaplen": 4096, "queue-threshold": 1}});
        let answer = [
            of_home,
            is(meta("l4proto"), json!("udp")),
            is(json!({"ct": {"key": "proto-dst", "dir": "original"}}), json!(53)),
            at_most.clone(),
            json!({"log": {"prefix": "lookup", "group": 390, "snaplen": 4096, "queue-threshold": 1}}),
        ];

        let forward = rules(&counting, Some("wp1"), "forward");
        assert_eq!(forward[1], [&[is(meta("iifname"), json!("wp1"))], answer.as_slice()].concat());
        assert_eq!(forward[3], replies(), "only then, for they end there");
        let first_packets = json!({"ct": {"key": "packets", "dir": "original"}});
        let opening = [
            is(meta("l4proto"), json!({"set": ["tcp", "udp"]})),
            is(first_packets, json!({"range": [1, 10]})),
            at_most,
            copy,
        ];
        assert_eq!(forward[5], [&forward[6][..3], opening.as_slice()].concat(), "what goes out, right before it does");
        let output = rules(&counting, Some("wp1"), "output");
        assert_eq!(output[2], [&[vlans().matches("oifname")], answer.as_slice()].concat());

        // Nothing else changes, and nothing at all while no group's are.
        let without = |mut rules: Vec<Vec<Value>>| {
            rules.retain(|rule| !rule.last().unwrap()["log"].is_object());
            rules
        };
        for (wan, name) in [(Some("wp1"), "forward"), (Some("wp1"), "output"), (None, "forward")] {
            let plain = rules(&reachability(), wan, name);
            assert_eq!(without(plain.clone()), plain);
            assert_eq!(without(rules(&counting, wan, name)), plain);
        }
    }

    #[test]
    fn a_connection_routed_between_the_lans_subnets_reaches_its_destination_by_its_groups_rules() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let bridge = table(&ruleset, Family::Bridge);

        let out = &chain(bridge, "output").rules;
        let routed = || vec![original(), is(ct("mark"), any_group())];
        assert_eq!(
            out[3..],
            [
                counters::download(),
                vec![from_a_plugin(), accept()],
                [routed(), vec![vmap(ether("daddr"), "destinations")]].concat(),
                [routed(), vec![jump("to_iot")]].concat(),
                [routed(), vec![drop()]].concat(),
            ],
            "after the pause: by the destination's hardware address, as between the ports"
        );
    }

    #[test]
    fn before_the_core_names_any_group_nothing_is_routed_between_the_lans_subnets() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &Reachability::default()).unwrap();

        assert_eq!(chain(table(&ruleset, Family::Bridge), "output").rules.len(), 4, "the pause and the count");
    }

    /// Before Activate, as the core hands it: the device driving setup in Home, and the setup group,
    /// captive, with management, no internet and reaching nobody, which is the default group.
    pub fn before_activate() -> Reachability {
        let mut setup = group("setup", &["02:00:00:00:00:03"], &[], false, true);
        setup.captive = true;
        Reachability {
            groups: vec![group("home", &["02:00:00:00:00:01"], &["home"], true, true), setup],
            default_group: "setup".into(),
            black_hole: vec![],
            black_hole_ports: vec![],
            paused: vec![],
            ..Reachability::default()
        }
    }

    fn redirect(protocol: &str, from: u16, to: u16) -> Vec<Value> {
        vec![
            from_the_lan(),
            is(payload(protocol, "dport"), json!(from)),
            is(ct("mark"), json!(mark("setup"))),
            json!({"redirect": {"port": to}}),
        ]
    }

    fn logged(prefix: &str) -> Vec<Value> {
        vec![
            is(ct("mark"), json!(mark("setup"))),
            json!({"limit": {"rate": 10, "burst": 20, "per": "second"}}),
            json!({"log": {"prefix": prefix, "level": "info"}}),
        ]
    }

    #[test]
    fn a_captive_groups_dns_goes_to_the_captive_listener_and_its_plain_http_to_the_doorway() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &before_activate()).unwrap();
        let inet = table(&ruleset, Family::Inet);

        let captive = chain(inet, "captive");
        assert_eq!(captive.hook, Some(hook("nat", "prerouting", -100, "accept")), "after the marking");
        assert_eq!(captive.rules, [redirect("udp", 53, 5053), redirect("tcp", 53, 5053), redirect("tcp", 80, 80)]);
        let input = &chain(inet, "input").rules;
        for protocol in ["udp", "tcp"] {
            let listener = vec![
                from_the_lan(),
                is(payload(protocol, "dport"), json!(5053)),
                is(ct("mark"), json!(mark("setup"))),
                accept(),
            ];
            assert!(input.contains(&listener), "{protocol} to the captive listener");
        }
        let doorway = vec![
            from_the_lan(),
            is(payload("tcp", "dport"), json!(80)),
            is(ct("mark"), json!(mark("setup"))),
            accept(),
        ];
        assert!(input.contains(&doorway), "the doorway, management or not");
    }

    #[test]
    fn a_captive_groups_dropped_traffic_is_logged_rate_limited_naming_the_group() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &before_activate()).unwrap();
        let (inet, bridge) = (table(&ruleset, Family::Inet), table(&ruleset, Family::Bridge));

        let prefix = "wrenway setup dropped: ";
        assert_eq!(chain(inet, "input").rules.last(), Some(&logged(prefix)), "then the policy drops it");
        assert_eq!(chain(inet, "forward").rules.last(), Some(&logged(prefix)));
        let to_home = &chain(bridge, "to_home").rules;
        assert_eq!(to_home[to_home.len() - 2..], [logged(prefix), vec![drop()]]);
        let to_setup = &chain(bridge, "to_setup").rules;
        assert_eq!(to_setup[to_setup.len() - 2..], [logged(prefix), vec![drop()]]);
    }

    #[test]
    fn with_no_captive_group_nothing_is_redirected_or_logged() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();

        let rules = ruleset.tables.iter().flat_map(|t| &t.chains).flat_map(|c| &c.rules).flatten();
        assert!(!rules.clone().any(|e| e.get("redirect").is_some() || e.get("log").is_some()));
        assert!(!table(&ruleset, Family::Inet).chains.iter().any(|c| c.name == "captive"));
    }

    #[test]
    fn before_the_core_names_any_group_only_dns_dhcp_mdns_and_ping_reach_the_box() {
        let ruleset = ruleset(Some("wp1"), &Default::default(), &Reachability::default()).unwrap();
        let inet = table(&ruleset, Family::Inet);

        assert_eq!(chain(inet, "prerouting").rules.len(), 3, "the box's own, and no default group");
        assert!(!chain(inet, "input").rules.iter().flatten().any(|e| e.to_string().contains("443")));
        assert_eq!(
            chain(inet, "forward").rules,
            [counted_from_the_wan(&json!("wp1")), replies()],
            "the counter and replies only"
        );
    }

    #[test]
    fn an_address_that_isnt_one_or_is_in_two_groups_is_refused() {
        let mut twice = reachability();
        twice.groups[1].devices.push("02:00:00:00:00:01".into());
        let mut bad = reachability();
        bad.paused.push("router".into());

        assert_eq!(
            ruleset(None, &Default::default(), &twice),
            Err("02:00:00:00:00:01 is in both \"home\" and \"iot\"".into())
        );
        assert_eq!(ruleset(None, &Default::default(), &bad), Err("\"router\" isn't a hardware address".into()));
    }

    #[test]
    fn addresses_are_lowercased_as_nft_lists_them() {
        let mut upper = reachability();
        upper.paused = vec!["02:00:00:00:00:AB".into()];

        let ruleset = ruleset(None, &Default::default(), &upper).unwrap();

        assert_eq!(elements(table(&ruleset, Family::Bridge), "paused"), ["02:00:00:00:00:ab"]);
    }

    #[test]
    fn the_structure_adds_tables_then_sets_and_chains_then_rules_and_no_elements() {
        let structure = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap().structure();

        let kinds: Vec<&str> =
            structure.iter().map(|c| c["add"].as_object().unwrap().keys().next().unwrap().as_str()).collect();
        let first_rule = kinds.iter().position(|k| *k == "rule").unwrap();
        assert_eq!(&kinds[..2], ["table", "table"]);
        assert!(kinds[first_rule..].iter().all(|k| *k == "rule"));
        assert!(!kinds.contains(&"element"));
        assert_eq!(
            structure[2],
            json!({"add": {"map": {"family": "inet", "table": "wrenway", "name": "groups", "type": "ether_addr", "map": "verdict"}}})
        );
    }

    #[test]
    fn admitting_ssh_lets_the_lan_bridge_reach_port_22_and_changes_nothing_else() {
        let plain = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let mut debug = plain.clone();

        debug.admit_ssh();

        let input = |r: &Ruleset| chain(table(r, Family::Inet), "input").rules.clone();
        let mut expected = input(&plain);
        expected.push(vec![from_the_lan(), is(payload("tcp", "dport"), json!(22)), accept()]);
        assert_eq!(input(&debug), expected);
        assert_eq!(table(&debug, Family::Bridge), table(&plain, Family::Bridge));
        let others = |r: &Ruleset| -> Vec<Chain> {
            table(r, Family::Inet).chains.iter().filter(|c| c.name != "input").cloned().collect()
        };
        assert_eq!(others(&debug), others(&plain));
    }

    /// Home's VLAN 10 and IoT's VLAN 20 on the bridge, and VLAN 30 of a group the area doesn't name.
    fn vlans() -> LanSide {
        LanSide { vlans: vec![(10, "home".into()), (20, "iot".into()), (30, "garage".into())], ..Default::default() }
    }

    #[test]
    fn a_connection_on_a_group_vlan_is_its_groups_whatever_its_hardware_address() {
        let ruleset = ruleset(Some("wp1"), &vlans(), &reachability()).unwrap();

        let inet = chain(table(&ruleset, Family::Inet), "prerouting");
        let on = |interface: &str, chain: &str| vec![is(meta("iifname"), json!(interface)), original(), jump(chain)];
        assert_eq!(
            inet.rules[1..4],
            [on("lan.10", "group_home"), on("lan.20", "group_iot"), on("lan.30", "group_iot")]
        );
        assert_eq!(inet.rules[4][0], is(meta("iifname"), json!("lan")), "on the LAN untagged, by hardware address");
        let bridge = table(&ruleset, Family::Bridge);
        let tagged = |vlan: u16, chain: &str| vec![vlan_id(vlan), original(), jump(chain)];
        assert_eq!(chain(bridge, "prerouting").rules[..1], [tagged(10, "group_home")]);
        let to_vlan = vec![vlan_id(20), jump("to_iot")];
        assert!(chain(bridge, "forward").rules.contains(&to_vlan), "to a device on IoT's VLAN, IoT's rules");
    }

    #[test]
    fn what_a_device_answers_passes_only_while_the_group_that_asked_may_reach_its_own() {
        let ruleset = ruleset(Some("wp1"), &vlans(), &reachability()).unwrap();
        let bridge = table(&ruleset, Family::Bridge);
        let to_its_group = |which: &[Value]| {
            let to = [
                vec![vlan_id(10), jump("to_home")],
                vec![vlan_id(20), jump("to_iot")],
                vec![vlan_id(30), jump("to_iot")],
                vec![vmap(ether("saddr"), "destinations")],
                vec![jump("to_iot")],
            ];
            to.map(|to| [which.to_vec(), to].concat())
        };

        let between = &chain(bridge, "forward").rules;
        assert_eq!(between[3..8], to_its_group(&answers()), "between the served ports");
        assert!(!between.contains(&replies()), "and no other way");
        let input = &chain(bridge, "input").rules;
        assert_eq!(input[3], [through_a_tunnel().to_vec(), vec![accept()]].concat(), "a tunnel's are its own group's");
        let mut marks = [mark("home"), mark("iot")];
        marks.sort();
        let of_a_group = [answers(), vec![is(ct("mark"), json!({"set": marks}))]].concat();
        assert_eq!(input[4..], to_its_group(&of_a_group), "and to another subnet, through the box");
    }

    #[test]
    fn every_group_vlan_is_on_the_lan_side_and_its_dns_to_the_box_lands_on_its_own_address() {
        let ruleset = ruleset(Some("wp1"), &vlans(), &reachability()).unwrap();

        let inet = table(&ruleset, Family::Inet);
        let lan_side = json!({"set": ["lan", "lan.10", "lan.20", "lan.30"]});
        assert_eq!(chain(inet, "input").rules[3][0], is(meta("iifname"), lan_side.clone()), "DNS, DHCP and mDNS");
        let routed = &chain(inet, "forward").rules[3];
        assert_eq!(routed[..2], [is(meta("iifname"), lan_side.clone()), is(meta("oifname"), lan_side)]);
        let own = chain(inet, OWN_LISTENER);
        assert_eq!(own.rules.len(), 2);
        assert_eq!(own.rules[0][0], is(meta("iifname"), json!({"set": ["lan.10", "lan.20", "lan.30"]})));
        assert_eq!(own.rules[0].last(), Some(&json!({"redirect": null})));
        let plain = super::ruleset(Some("wp1"), &LanSide::default(), &reachability()).unwrap();
        assert!(!table(&plain, Family::Inet).chains.iter().any(|c| c.name == OWN_LISTENER), "none without VLANs");
    }
}
