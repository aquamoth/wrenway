//! The renderer (pure): the whole desired state of every area the HAL has been handed, and the
//! facts it knows (its ports), in; the OS configuration out, as each tool takes it. It decides
//! nothing the core hasn't: it only says how the box carries the desired state out.
//!
//! So far it renders the networks area (with the DHCP area's ports, which form the LAN bridge), the
//! reachability area and the internet off area:
//!
//! - **networkd's files** ([`networkd`]): the LAN bridge holding the LAN address and the appliance's
//!   address in each group subnet, each served port in it, and a DHCP client on every other port, each lease in a routing table of its own;
//! - **the routing rules** the HAL owns: the connected routes in `main` first, then the WAN's
//!   table, so the WAN port's lease is the one default route; and for each port with a DHCP client,
//!   its own table for sockets bound to it, which the internet check uses;
//! - **the nftables ruleset** ([`nftables`]): who reaches what, the pause, and NAT out of the WAN
//!   port, once the reachability area has been handed, with the black hole ([`black_hole`]) on
//!   the served ports and the box's own radio, other DHCP servers blocked there from Activate on
//!   ([`other_servers`]), the groups whose internet is off ([`internet_off`]), and
//!   each device's bytes to and from the internet counted ([`counters`]);
//! - **the sysctls** the HAL relies on, each set, never assumed;
//!
//! the DHCP area's server:
//!
//! - **dnsmasq's configuration** ([`dnsmasq`]): DHCPv4 only, on the bridge, from the rest of the
//!   LAN subnet, and from the rest of each group subnet to the devices the DHCP area names there;
//!
//! and the rate limits area ([`rate_limits`]):
//!
//! - **the shaping**: an HTB on the LAN bridge (download) and on the WAN port (upload), with a
//!   class per throttled device; and the nftables chains and maps that sort each device's traffic
//!   into its class, added to the ruleset.
//!
//! Later areas add to [`Desired`], to [`Os`] and to the rendering of the tools they share.
//!
//! The resolver, a standing rule, renders on its own ([`unbound`]): Unbound's file follows the LAN
//! address and the WAN lease's DNS servers, which change without a call from the core.

pub mod black_hole;
pub mod counters;
pub mod dnsmasq;
pub mod internet_off;
pub mod mdns;
pub mod name_filters;
pub mod networkd;
pub mod nftables;
pub mod other_servers;
pub mod radius;
pub mod rate_limits;
pub mod servers;
pub mod unbound;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use wrenway_hal::{Dhcp, Networks, RateLimits, Reachability};

use crate::{platform::Platform, ports::Port};

/// The LAN bridge: the served ports form it, and it holds the LAN address.
pub const BRIDGE: &str = "lan";

/// The routing table of the lease on port N is `TABLES + N`: 101 for port 1.
pub const TABLES: u32 = 100;

/// The rule that looks up `main` first, without its default route, so the connected routes (the
/// LAN subnet) win over the WAN's default route.
pub const MAIN_FIRST: u32 = 1000;

/// The one rule that picks the WAN: its lease's table, right after [`MAIN_FIRST`].
pub const WAN_PICK: u32 = 1001;

/// The rule for what stays on the line the box is leaving, by its mark ([`nftables::LEAVING_MARK`]):
/// that line's table, before every other rule. Only what goes to the internet has the mark.
pub const LEAVING: u32 = 999;

/// The rule for the box's own sockets bound to port N's interface is `BOUND + N`: it looks up that
/// port's table, so the internet check over a port that isn't the WAN goes out through the port's
/// own lease. Without it the kernel would take every address as on the port's link.
pub const BOUND: u32 = 1100;

/// The `main` routing table.
pub const MAIN: u32 = 254;

/// The whole desired state the HAL has been handed, area by area.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Desired {
    /// The networks area: the WAN port and the LAN subnet.
    pub networks: Networks,
    /// The DHCP area: its ports, which form the LAN bridge with the WAN left out. Empty until the
    /// core hands it.
    pub dhcp: Dhcp,
    /// The reachability area, once the core has handed it in this run. Until then the HAL leaves the
    /// firewall as it is: closed at boot, or as the HAL last converged it before a restart.
    pub reachability: Option<Reachability>,
    /// The marks of the groups whose internet is off now ([`nftables::mark`]), carried with the
    /// reachability area's firewall.
    pub internet_off: BTreeSet<u32>,
    /// The name filters, whose groups the firewall keeps to the box's resolver.
    pub name_filters: name_filters::Filtered,
    /// The interfaces of the box's own radio there now, each network of it: the black hole hooks
    /// them as it hooks the served ports. The box's to see, not the core's to say.
    pub radio: BTreeSet<String>,
    /// The rate limits area, once the core has handed it in this run. Until then the HAL leaves the
    /// shaping as it is.
    pub rate_limits: Option<RateLimits>,
    /// Whether the LAN bridge reaches sshd too: the debug profile's, which tells the HAL so on its
    /// command line (`--ssh`). Not the core's to say.
    pub ssh: bool,
    /// Neighbour reachable time on the LAN side in milliseconds; `None` uses
    /// [`crate::presence::REACHABLE_FOR_MS`]. Only overridden by the behaviour suite.
    pub reachable_for_ms: Option<u32>,
    /// The box's address on each line, by its number, as last leased.
    pub leased: BTreeMap<u32, Ipv4Addr>,
    /// The box's addresses on the lines it has just left ([`nftables::Lines::left`]).
    pub left: Vec<Ipv4Addr>,
    /// Optional DHCP T1 renewal and T2 rebinding times in seconds; `None` leaves them to dnsmasq.
    /// Only overridden by the behaviour suite.
    pub dhcp_t1_t2: Option<(u32, u32)>,
}

/// The OS configuration that carries the desired state out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Os {
    /// networkd's files, each by its name in its directory, and the links they configure.
    pub networkd: networkd::Files,
    /// The LAN bridge: its address, and the interfaces in it.
    pub bridge: Bridge,
    /// The routing rules the HAL owns. Every other rule but the kernel's three is none of the HAL's.
    pub rules: BTreeSet<Rule>,
    /// The HAL's whole nftables ruleset, once the reachability area has been handed.
    pub firewall: Option<nftables::Ruleset>,
    /// The HTB on the LAN bridge and the WAN port, once the rate limits area has been handed. Its
    /// maps are in the firewall.
    pub shaping: Option<rate_limits::Shaping>,
    /// The sysctls the HAL relies on.
    pub sysctls: Vec<Sysctl>,
    /// dnsmasq's configuration file: the DHCP server on the LAN bridge.
    pub dnsmasq: String,
    /// dnsmasq's hosts file: the devices it serves from their group's subnet.
    pub dnsmasq_hosts: String,
}

impl Os {
    /// The same configuration as `platform`'s own builds of the daemons take it.
    pub fn on(self, platform: Platform) -> Os {
        match platform {
            Platform::Debian => self,
            Platform::OpenWrt => Os { dnsmasq: dnsmasq::without_dbus(&self.dnsmasq), ..self },
        }
    }
}

/// The LAN bridge as it should be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bridge {
    /// The appliance's own address on the LAN, the bridge's first IPv4 address.
    pub address: Ipv4Addr,
    /// The LAN subnet's prefix length.
    pub prefix: u8,
    /// The appliance's address in each group subnet, the bridge's other IPv4 addresses.
    pub groups: Vec<networkd::Lan>,
    /// The group VLANs it carries, each up to a VLAN device on it holding the appliance's address in
    /// the group's subnet.
    pub vlans: Vec<networkd::Vlan>,
    /// The interfaces of the served ports that are plugged in now.
    pub members: BTreeSet<String>,
    /// Those of them that carry every group VLAN tagged: the trunks.
    pub trunks: BTreeSet<String>,
}

/// A routing rule: from any source, at `priority`, look up `table`, ignoring routes whose prefix
/// is no longer than `suppress_prefixlength` when it is set. With `oif`, it matches only the box's
/// own sockets bound to that interface; with `mark`, only packets with that bit among their marks.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rule {
    pub priority: u32,
    pub table: u32,
    pub suppress_prefixlength: Option<u8>,
    pub oif: Option<String>,
    pub mark: Option<u32>,
}

impl Rule {
    /// From any source, at `priority`, look up `table`.
    pub fn lookup(priority: u32, table: u32) -> Self {
        Rule { priority, table, suppress_prefixlength: None, oif: None, mark: None }
    }
}

impl std::fmt::Display for Rule {
    /// As `ip rule` would add it, after the priority: `priority 1001: lookup 101`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "priority {}: ", self.priority)?;
        if let Some(oif) = &self.oif {
            write!(f, "oif {oif} ")?;
        }
        if let Some(mark) = self.mark {
            write!(f, "fwmark {mark:#x}/{mark:#x} ")?;
        }
        write!(f, "lookup {}", self.table)?;
        match self.suppress_prefixlength {
            Some(length) => write!(f, " suppress_prefixlength {length}"),
            None => Ok(()),
        }
    }
}

/// A sysctl the HAL sets, by its path under `/proc/sys` (`net/ipv4/ip_forward`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sysctl {
    pub path: String,
    pub value: String,
    /// What the HAL does when the kernel doesn't offer it here.
    pub if_missing: IfMissing,
}

/// What the HAL does about a sysctl the kernel doesn't offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfMissing {
    /// The HAL can't do without it: converging fails.
    Fail,
    /// The HAL does without it, saying so: the neighbour table's thresholds exist only in the
    /// first network namespace, so a container has none.
    Warn,
    /// It is an interface's, and the interface isn't there now. One made later takes `default`'s.
    Skip,
}

impl Sysctl {
    fn set(path: impl Into<String>, value: impl Into<String>) -> Self {
        Sysctl { path: path.into(), value: value.into(), if_missing: IfMissing::Fail }
    }
}

/// The LAN a networks area holds. Refuses one whose LAN address isn't an IPv4 address with a prefix
/// length from 1 to 30.
pub fn lan(networks: &Networks) -> Result<networkd::Lan, String> {
    let address: Ipv4Addr = networks
        .lan_address
        .parse()
        .map_err(|_| format!("the LAN address {:?} isn't an IPv4 address", networks.lan_address))?;
    if !(1..=30).contains(&networks.lan_prefix) {
        return Err(format!("the LAN prefix length {} isn't from 1 to 30", networks.lan_prefix));
    }
    Ok(networkd::Lan { address, prefix: networks.lan_prefix })
}

/// The group subnets a networks area holds beside the LAN subnet, each with its group's id: every
/// group's ([`groups`]) but the one whose subnet is the LAN subnet itself (#203), which is the LAN. The
/// bridge holds an address in each, dnsmasq serves each to the devices of its group, and Unbound
/// answers on each.
pub fn group_subnets(networks: &Networks) -> Result<Vec<(String, networkd::Lan)>, String> {
    let lan = lan(networks)?;
    Ok(groups(networks)?.into_iter().filter(|(_, group)| *group != lan).collect())
}

/// The box's address in each group's subnet, by the group's id: the LAN address for the group whose subnet
/// is the LAN subnet itself.
pub fn group_addresses(networks: &Networks) -> Result<BTreeMap<String, Ipv4Addr>, String> {
    Ok(subnets_by_group(networks)?.into_iter().map(|(id, group)| (id, group.address)).collect())
}

/// The same, with each subnet's prefix length.
pub fn subnets_by_group(networks: &Networks) -> Result<BTreeMap<String, networkd::Lan>, String> {
    Ok(groups(networks)?.into_iter().collect())
}

/// Every group's subnet a networks area holds, each with its group's id, in the groups' order. One
/// group's may be the LAN subnet itself, with the LAN address (Home's on a box set up since #203,
/// contract version 31): that group is the LAN, and its VLAN, if it has one, carries the LAN subnet.
/// Refuses one whose address isn't an IPv4 address with a prefix length from 1 to 30, whose id
/// dnsmasq can't take as a tag ([`dnsmasq::valid_id`]) or another group has too, or whose subnet
/// overlaps the LAN's or another group's in any other way.
fn groups(networks: &Networks) -> Result<Vec<(String, networkd::Lan)>, String> {
    let lan = lan(networks)?;
    let subnet = |l: &networkd::Lan| (u32::from(l.address) & (u32::MAX << (32 - l.prefix)), l.prefix);
    let overlap = |a: &networkd::Lan, b: &networkd::Lan| {
        let ((a_net, a_len), (b_net, b_len)) = (subnet(a), subnet(b));
        let shorter = a_len.min(b_len);
        let mask = u32::MAX << (32 - shorter);
        a_net & mask == b_net & mask
    };
    let mut groups: Vec<(String, networkd::Lan)> = Vec::new();
    for group in &networks.groups {
        let address: Ipv4Addr = group
            .address
            .parse()
            .map_err(|_| format!("the address {:?} of group {:?} isn't an IPv4 address", group.address, group.id))?;
        if !(1..=30).contains(&group.prefix) {
            return Err(format!("the prefix length {} of group {:?} isn't from 1 to 30", group.prefix, group.id));
        }
        if !dnsmasq::valid_id(&group.id) {
            return Err(format!("the group id {:?} isn't letters, digits, _ and - only", group.id));
        }
        let this = networkd::Lan { address, prefix: group.prefix };
        let is_the_lan = this == lan && !groups.iter().any(|(_, other)| *other == lan);
        if overlap(&this, &lan) && !is_the_lan {
            return Err(format!("the subnet of group {:?} overlaps the LAN subnet", group.id));
        }
        if let Some((other, _)) = groups.iter().find(|(id, other)| *id == group.id || overlap(&this, other)) {
            return Err(format!("the subnets of groups {other:?} and {:?} overlap", group.id));
        }
        groups.push((group.id.clone(), this));
    }
    Ok(groups)
}

/// The group VLANs a networks area holds, each with its group's id, in the groups' order; a group
/// with none has none. Refuses what [`groups`] refuses, and a VLAN ID out of 2 to 4094 (1 is
/// the LAN's) or one two groups have.
pub fn group_vlans(networks: &Networks) -> Result<Vec<(String, networkd::Vlan)>, String> {
    let subnets = groups(networks)?;
    let mut vlans: Vec<(String, networkd::Vlan)> = Vec::new();
    for (group, (id, address)) in networks.groups.iter().zip(subnets) {
        let Some(vlan) = group.vlan else { continue };
        if !(2..=4094).contains(&vlan) {
            return Err(format!("the VLAN {vlan} of group {id:?} isn't from 2 to 4094"));
        }
        if let Some((other, _)) = vlans.iter().find(|(_, v)| v.id == vlan) {
            return Err(format!("the groups {other:?} and {id:?} have the same VLAN, {vlan}"));
        }
        vlans.push((id, networkd::Vlan { id: vlan, address }));
    }
    Ok(vlans)
}

/// The OS configuration for `desired`, on a box with these `ports`, the phones plugged into it since the
/// HAL started among them ([`crate::phones`]): a phone is a port that is never served. Refuses a networks area whose
/// LAN address isn't an IPv4 address with a prefix length from 1 to 30 ([`lan`]), or whose group
/// subnets or VLANs the box can't carry ([`group_vlans`]).
pub fn render(desired: &Desired, ports: &[Port]) -> Result<Os, String> {
    let networks = &desired.networks;
    let lan = lan(networks)?;
    let address = lan.address;
    let groups = group_subnets(networks)?;
    let group_lans: Vec<networkd::Lan> = groups.iter().map(|(_, l)| *l).collect();
    let served_groups: BTreeSet<&str> = groups.iter().map(|(id, _)| id.as_str()).collect();
    // The newcomers' group's subnet (#206): none, the LAN subnet, for a group the networks area doesn't
    // name or the group whose subnet is the LAN subnet.
    let newcomers = desired.dhcp.newcomers.as_deref().and_then(|id| groups.iter().find(|(g, _)| g == id));
    let newcomers = newcomers.map(|(_, subnet)| subnet);
    let vlans = group_vlans(networks)?;
    let bridge_vlans: Vec<networkd::Vlan> = vlans.iter().map(|(_, v)| *v).collect();
    let lan_side = nftables::LanSide::of(&vlans).at(group_addresses(networks)?);
    let wan = networks.wan.and_then(|wan| ports.iter().find(|p| p.number == wan));
    let served = |port: &Port| Some(port.number) != networks.wan && desired.dhcp.ports.contains(&port.number);
    let trunk = |port: &Port| served(port) && networks.trunks.contains(&port.number);

    let networkd = networkd::files(&lan, &group_lans, &bridge_vlans, ports, served, trunk);
    let members: BTreeSet<String> = ports.iter().filter(|p| served(p)).filter_map(|p| p.interface.clone()).collect();
    let trunks: BTreeSet<String> = ports.iter().filter(|p| trunk(p)).filter_map(|p| p.interface.clone()).collect();

    let mut rules = BTreeSet::from([Rule { suppress_prefixlength: Some(0), ..Rule::lookup(MAIN_FIRST, MAIN) }]);
    if let Some(wan) = networks.wan {
        rules.insert(Rule::lookup(WAN_PICK, TABLES + wan));
    }
    let leaving = networks.leaving.filter(|line| Some(*line) != networks.wan).and_then(|line| {
        let port = ports.iter().find(|p| p.number == line)?;
        Some((port, port.name.clone()?, *desired.leased.get(&line)?))
    });
    if let Some((port, ..)) = &leaving {
        rules.insert(Rule { mark: Some(nftables::LEAVING_MARK), ..Rule::lookup(LEAVING, TABLES + port.number) });
    }
    // By name, so a rule stays while its port's NIC is gone, and holds for the NIC when it is back.
    for port in ports.iter().filter(|p| !served(p)) {
        if let Some(interface) = &port.name {
            rules.insert(Rule {
                oif: Some(interface.clone()),
                ..Rule::lookup(BOUND + port.number, TABLES + port.number)
            });
        }
    }

    // The WAN's interface by name, for the rules that match it by name; and the ones there now, of it and
    // of the line being left, which shaping needs.
    let lines = nftables::Lines {
        wan: wan.and_then(|p| p.name.clone()),
        leaving: leaving.as_ref().map(|(_, name, address)| (name.clone(), *address)),
        left: desired.left.clone(),
        changes: ports.iter().any(|p| p.number >= wrenway_hal::MOBILE_FROM),
    };
    let lines_out: Vec<&str> =
        wan.into_iter().chain(leaving.map(|(port, ..)| port)).filter_map(|p| p.interface.as_deref()).collect();
    let two_lines = lines.leaving.is_some().then(|| lines.interfaces());
    let throttled = desired.rate_limits.as_ref().map(rate_limits::throttled).transpose()?;
    let firewall = match &desired.reachability {
        Some(reachability) => {
            let mut ruleset = nftables::ruleset(lines, &lan_side, reachability)?;
            if let Some(inet) = ruleset.tables.iter_mut().find(|t| t.family == nftables::Family::Inet) {
                internet_off::add(inet, &lan_side, &desired.internet_off);
                let captive = reachability.groups.iter().filter(|g| g.captive).map(|g| g.id.as_str()).collect();
                name_filters::add(inet, &lan_side, &desired.name_filters, &group_addresses(networks)?, &captive);
            }
            // The ports a switch or an access point in the Black hole is on carry nothing (#180).
            let cut: BTreeSet<String> = ports
                .iter()
                .filter(|p| served(p) && reachability.black_hole_ports.contains(&p.number))
                .filter_map(|p| p.interface.clone())
                .collect();
            // A device on the box's own Wi-Fi comes in on the radio's interface, not on a port.
            let hooked: BTreeSet<String> = members.union(&desired.radio).cloned().collect();
            let mut netdev = black_hole::table(&hooked, &reachability.black_hole, &cut)?;
            // From Activate on, no other DHCP server gets in on the LAN side (#312).
            if desired.dhcp.block_other_servers {
                other_servers::block(&mut netdev, &hooked.difference(&cut).cloned().collect());
            }
            ruleset.tables.push(netdev);
            if let Some(throttled) = &throttled {
                rate_limits::firewall(&mut ruleset, throttled, &lan_side);
                if let Some(lines) = &two_lines {
                    rate_limits::on_both_lines(&mut ruleset, throttled, lines);
                }
            }
            if desired.ssh {
                ruleset.admit_ssh();
            }
            Some(ruleset)
        }
        None => None,
    };
    let interfaces: Vec<&str> = ports.iter().filter_map(|p| p.interface.as_deref()).collect();

    let mut leases = dnsmasq::Leases::of(&desired.dhcp)?;
    leases.t1_t2 = desired.dhcp_t1_t2;
    let reachable_for_ms = desired.reachable_for_ms.unwrap_or(crate::presence::REACHABLE_FOR_MS);

    Ok(Os {
        networkd,
        bridge: Bridge {
            address,
            prefix: networks.lan_prefix,
            groups: group_lans,
            vlans: bridge_vlans,
            members,
            trunks,
        },
        rules,
        firewall,
        shaping: throttled.map(|throttled| rate_limits::shaping(&throttled, &lines_out, &interfaces)),
        dnsmasq: dnsmasq::config(&lan, &groups, &vlans, newcomers, leases, dnsmasq::Quiet::of(&desired.dhcp)),
        dnsmasq_hosts: dnsmasq::hosts(&desired.dhcp, &served_groups)?,
        sysctls: sysctls(ports, &lan_side, reachable_for_ms),
    })
}

/// Forwarding on, reverse-path filtering off everywhere (a reply on a port that isn't the WAN
/// would be dropped by it), IPv6 off, room in the neighbour table for every device to stay, and
/// the LAN bridge's neighbour entries confirmed often enough for presence. The image sets the fixed
/// ones from boot too (`image/image.extra/usr/lib/sysctl.d/90-wrenway.conf`): keep the two alike.
/// A new interface takes `default`'s values, and one that exists keeps its own, so each port, the
/// bridge and each group VLAN's device get theirs too. A group VLAN's device also answers ARP for
/// an address the box reaches through another interface (`proxy_arp`): a device on the VLAN
/// reaches one of its group's on the untagged LAN through the box, in the subnet they share; and it
/// takes a device's gratuitous ARP in its subnet into the neighbour table (`arp_accept`), so a device
/// that announces its address as it comes up is routed there before its first packet ([`crate::host_routes`]).
fn sysctls(ports: &[Port], lan: &nftables::LanSide, reachable_for_ms: u32) -> Vec<Sysctl> {
    let mut sysctls = vec![
        Sysctl::set("net/ipv4/ip_forward", "1"),
        Sysctl::set("net/ipv4/conf/all/rp_filter", "0"),
        Sysctl::set("net/ipv4/conf/default/rp_filter", "0"),
        // Traffic between the LAN's subnets is routed through the box: no redirect sends a device
        // around it.
        Sysctl::set("net/ipv4/conf/all/send_redirects", "0"),
        Sysctl::set("net/ipv4/conf/default/send_redirects", "0"),
    ];
    let lan_side = lan.interfaces();
    let skip = |path: String, value: &str| Sysctl { if_missing: IfMissing::Skip, ..Sysctl::set(path, value) };
    let interfaces = ports.iter().filter_map(|p| p.name.as_deref()).chain(lan_side.iter().map(String::as_str));
    sysctls.extend(interfaces.map(|i| skip(format!("net/ipv4/conf/{i}/rp_filter"), "0")));
    sysctls.extend(lan_side.iter().map(|i| skip(format!("net/ipv4/conf/{i}/send_redirects"), "0")));
    sysctls.extend(lan_side[1..].iter().map(|i| skip(format!("net/ipv4/conf/{i}/proxy_arp"), "1")));
    sysctls.extend(lan_side[1..].iter().map(|i| skip(format!("net/ipv4/conf/{i}/arp_accept"), "2")));
    sysctls.extend([
        Sysctl::set("net/ipv6/conf/all/disable_ipv6", "1"),
        Sysctl::set("net/ipv6/conf/default/disable_ipv6", "1"),
        Sysctl { if_missing: IfMissing::Warn, ..Sysctl::set("net/ipv4/neigh/default/gc_thresh1", "512") },
    ]);
    // Presence: a device that left is probed again soon enough to be offline within a minute.
    let reachable_for = reachable_for_ms.to_string();
    sysctls.extend(lan_side.iter().map(|i| skip(format!("net/ipv4/neigh/{i}/base_reachable_time_ms"), &reachable_for)));
    sysctls
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ports::Nic;

    /// The behaviour suite's box: three ports, all plugged in.
    pub fn ports() -> Vec<Port> {
        (1..=3)
            .map(|n| Port {
                number: n,
                nic: Nic::Name(format!("wp{n}")),
                interface: Some(format!("wp{n}")),
                name: Some(format!("wp{n}")),
            })
            .collect()
    }

    pub fn desired(wan: Option<u32>, served: &[u32]) -> Desired {
        Desired {
            networks: Networks {
                wan,
                lan_address: "192.168.37.1".into(),
                lan_prefix: 24,
                groups: vec![],
                trunks: vec![],
                ..Networks::default()
            },
            dhcp: Dhcp { ports: served.to_vec(), ..Dhcp::default() },
            reachability: None,
            internet_off: BTreeSet::new(),
            name_filters: Default::default(),
            radio: BTreeSet::new(),
            rate_limits: None,
            ssh: false,
            reachable_for_ms: None,
            leased: BTreeMap::new(),
            left: vec![],
            dhcp_t1_t2: None,
        }
    }

    #[test]
    fn a_difference_in_a_set_is_reported_in_the_area_that_renders_the_set() {
        use crate::drift::Area;

        let mut every_area = desired(Some(1), &[2, 3]);
        every_area.reachability = Some(nftables::tests::reachability());
        every_area.internet_off = [nftables::mark("kids")].into();
        every_area.rate_limits = Some(rate_limits::tests::rate_limits());
        let ruleset = render(&every_area, &ports()).unwrap().firewall.unwrap();

        let areas: Vec<(String, Area)> = ruleset
            .sets()
            .into_iter()
            .map(|((family, _, name), set)| (format!("{} {name}", family.as_str()), set.area))
            .collect();
        let expected = [
            ("inet groups", Area::Reachability),
            ("inet internet_off", Area::InternetOff),
            ("inet throttled_up", Area::RateLimits),
            ("bridge destinations", Area::Reachability),
            ("bridge groups", Area::Reachability),
            ("bridge paused", Area::Reachability),
            ("netdev black_hole", Area::Reachability),
            ("netdev throttled_down", Area::RateLimits),
        ];
        assert_eq!(areas, expected.map(|(set, area)| (set.to_string(), area)));
    }

    #[test]
    fn the_served_ports_but_the_wan_form_the_bridge_which_holds_the_lan_address() {
        let os = render(&desired(Some(1), &[1, 2, 3]), &ports()).unwrap();

        assert_eq!(
            os.bridge,
            Bridge {
                address: "192.168.37.1".parse().unwrap(),
                prefix: 24,
                groups: vec![],
                vlans: vec![],
                members: ["wp2".to_string(), "wp3".to_string()].into(),
                trunks: Default::default(),
            }
        );
    }

    #[test]
    fn an_unplugged_served_port_is_in_no_bridge_until_it_has_an_interface() {
        let mut ports = ports();
        ports[2].interface = None;

        let os = render(&desired(Some(1), &[2, 3]), &ports).unwrap();

        assert_eq!(os.bridge.members, ["wp2".to_string()].into());
    }

    fn rules(os: &Os) -> Vec<String> {
        os.rules.iter().map(Rule::to_string).collect()
    }

    #[test]
    fn main_comes_first_without_its_default_route_then_the_wans_table() {
        let os = render(&desired(Some(3), &[1, 2]), &ports()).unwrap();

        assert_eq!(
            rules(&os),
            [
                "priority 1000: lookup 254 suppress_prefixlength 0",
                "priority 1001: lookup 103",
                "priority 1103: oif wp3 lookup 103",
            ]
        );
    }

    /// The ports and a phone, as [`crate::phones::Phones::lines`] has it.
    fn ports_and_a_phone() -> Vec<Port> {
        let mut lines = ports();
        lines.push(Port {
            number: 101,
            nic: Nic::Name("usb0".into()),
            interface: Some("usb0".into()),
            name: Some("usb0".into()),
        });
        lines
    }

    #[test]
    fn a_phone_is_a_line_with_a_table_of_its_own_and_never_joins_the_lan() {
        let os = render(&desired(Some(101), &[2, 3]), &ports_and_a_phone()).unwrap();

        assert_eq!(
            rules(&os)[1..],
            ["priority 1001: lookup 201", "priority 1101: oif wp1 lookup 101", "priority 1201: oif usb0 lookup 201",]
        );
        assert_eq!(os.bridge.members, ["wp2".to_string(), "wp3".into()].into());
        assert!(os.networkd.files.keys().any(|name| name.contains("port-101")), "{:?}", os.networkd.files.keys());
    }

    #[test]
    fn what_is_open_on_the_line_being_left_goes_on_there_once_its_address_is_known() {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.networks.leaving = Some(101);
        let unknown = render(&desired, &ports_and_a_phone()).unwrap();
        desired.leased = [(101, "192.0.2.150".parse().unwrap())].into();

        let os = render(&desired, &ports_and_a_phone()).unwrap();

        assert_eq!(rules(&os)[0], "priority 999: fwmark 0x40000/0x40000 lookup 201");
        assert!(!rules(&unknown).iter().any(|r| r.contains("fwmark")));
    }

    #[test]
    fn an_upload_limit_holds_on_the_line_being_left_as_on_the_one_in_use() {
        let mut desired = Desired { rate_limits: Some(Default::default()), ..desired(Some(1), &[2, 3]) };
        let shaped = |desired: &Desired| {
            let shaping = render(desired, &ports_and_a_phone()).unwrap().shaping.unwrap();
            shaping.shapers.into_iter().filter(|(_, shaper)| shaper.marked).map(|(line, _)| line).collect::<Vec<_>>()
        };
        assert_eq!(shaped(&desired), ["wp1"]);
        desired.networks.leaving = Some(101);
        desired.leased = [(101, "192.0.2.150".parse().unwrap())].into();
        assert_eq!(shaped(&desired), ["usb0", "wp1"]);
    }

    #[test]
    fn with_no_wan_no_table_is_picked() {
        let os = render(&desired(None, &[1, 2, 3]), &ports()).unwrap();

        assert_eq!(rules(&os), ["priority 1000: lookup 254 suppress_prefixlength 0"]);
    }

    #[test]
    fn sockets_bound_to_a_port_with_a_dhcp_client_look_up_its_own_table_wan_or_not() {
        let mut ports = ports();
        ports[1].interface = None;
        ports[1].name = None;

        let os = render(&desired(Some(1), &[3]), &ports).unwrap();

        assert_eq!(
            rules(&os),
            [
                "priority 1000: lookup 254 suppress_prefixlength 0",
                "priority 1001: lookup 101",
                "priority 1101: oif wp1 lookup 101",
            ],
            "port 2 hasn't been plugged in, and port 3 is served"
        );
        let none_served = render(&desired(None, &[]), &self::ports()).unwrap();
        assert_eq!(
            rules(&none_served)[1..],
            [
                "priority 1101: oif wp1 lookup 101",
                "priority 1102: oif wp2 lookup 102",
                "priority 1103: oif wp3 lookup 103"
            ]
        );
    }

    #[test]
    fn while_a_ports_nic_is_gone_what_matches_its_name_stays_and_what_needs_its_device_waits() {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.reachability = Some(nftables::tests::reachability());
        desired.rate_limits = Some(rate_limits::tests::rate_limits());
        let all_there = render(&desired, &ports()).unwrap();
        let mut gone = ports();
        gone[0].interface = None;
        gone[1].interface = None;

        let os = render(&desired, &gone).unwrap();

        assert_eq!(os.networkd.files, all_there.networkd.files, "networkd's files stay");
        assert_eq!(rules(&os), rules(&all_there), "the WAN's rules stay");
        assert_eq!(os.sysctls, all_there.sysctls, "the ports' own sysctls are skipped while they are gone");
        let firewall = os.firewall.unwrap();
        let inet = |r: &nftables::Ruleset| r.tables.iter().find(|t| t.family == nftables::Family::Inet).cloned();
        assert_eq!(inet(&firewall), inet(all_there.firewall.as_ref().unwrap()), "NAT out of the WAN stays");
        assert_eq!(os.bridge.members, ["wp3".to_string()].into(), "only an interface there can be in the bridge");
        let netdev = firewall.tables.iter().find(|t| t.family == nftables::Family::Netdev).unwrap();
        let chains: Vec<&str> = netdev.chains.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            chains,
            ["ingress_wp3", "egress_wp3", rate_limits::DOWN_CHAIN],
            "no chain hooks a device that is gone"
        );
        let shaping = os.shaping.unwrap();
        assert_eq!(shaping.shapers.keys().collect::<Vec<_>>(), ["lan"], "no HTB on a WAN that is gone");
        assert_eq!(shaping.unshaped, ["wp3".to_string()].into());
    }

    #[test]
    fn forwarding_is_on_reverse_path_filtering_and_redirects_off_ipv6_off_and_lan_entries_confirmed_often() {
        let os = render(&desired(Some(1), &[2]), &ports()).unwrap();

        let set: Vec<String> = os.sysctls.iter().map(|s| format!("{}={}", s.path, s.value)).collect();
        assert_eq!(
            set,
            [
                "net/ipv4/ip_forward=1",
                "net/ipv4/conf/all/rp_filter=0",
                "net/ipv4/conf/default/rp_filter=0",
                "net/ipv4/conf/all/send_redirects=0",
                "net/ipv4/conf/default/send_redirects=0",
                "net/ipv4/conf/wp1/rp_filter=0",
                "net/ipv4/conf/wp2/rp_filter=0",
                "net/ipv4/conf/wp3/rp_filter=0",
                "net/ipv4/conf/lan/rp_filter=0",
                "net/ipv4/conf/lan/send_redirects=0",
                "net/ipv6/conf/all/disable_ipv6=1",
                "net/ipv6/conf/default/disable_ipv6=1",
                "net/ipv4/neigh/default/gc_thresh1=512",
                "net/ipv4/neigh/lan/base_reachable_time_ms=10000",
            ]
        );
        let warn: Vec<&str> =
            os.sysctls.iter().filter(|s| s.if_missing == IfMissing::Warn).map(|s| s.path.as_str()).collect();
        assert_eq!(warn, ["net/ipv4/neigh/default/gc_thresh1"], "a container has no neighbour thresholds");
        let skip = os.sysctls.iter().filter(|s| s.if_missing == IfMissing::Skip).count();
        assert_eq!(skip, 6, "the ports' and the bridge's own, while they aren't there");
    }

    #[test]
    fn a_lan_address_that_isnt_ipv4_or_a_prefix_out_of_range_is_refused() {
        let mut bad = desired(None, &[]);
        bad.networks.lan_address = String::new();
        assert_eq!(render(&bad, &ports()), Err("the LAN address \"\" isn't an IPv4 address".into()));

        let mut bad = desired(None, &[]);
        bad.networks.lan_prefix = 31;
        assert_eq!(render(&bad, &ports()), Err("the LAN prefix length 31 isn't from 1 to 30".into()));
    }

    fn group(id: &str, address: &str, prefix: u8) -> wrenway_hal::GroupNetwork {
        wrenway_hal::GroupNetwork { id: id.into(), address: address.into(), prefix, vlan: None }
    }

    #[test]
    fn the_group_subnets_join_the_bridge_and_dnsmasq_serves_each_to_the_devices_the_dhcp_area_names() {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.networks.groups = vec![group("home", "192.168.42.1", 24), group("visitors", "192.168.43.1", 24)];
        desired.dhcp.groups =
            vec![wrenway_hal::DhcpGroup { id: "home".into(), devices: vec!["02:00:00:00:00:01".into()] }];

        let os = render(&desired, &ports()).unwrap();

        let held: Vec<String> = os.bridge.groups.iter().map(|g| format!("{}/{}", g.address, g.prefix)).collect();
        assert_eq!(held, ["192.168.42.1/24", "192.168.43.1/24"]);
        assert!(os.dnsmasq.contains("dhcp-range=tag:group-visitors,192.168.43.2,192.168.43.254,255.255.255.0\n"));
        assert_eq!(dnsmasq::host_lines(&os.dnsmasq_hosts), ["02:00:00:00:00:01,set:group-home"]);
    }

    fn with_vlan(id: &str, address: &str, vlan: u16) -> wrenway_hal::GroupNetwork {
        wrenway_hal::GroupNetwork { vlan: Some(vlan), ..group(id, address, 24) }
    }

    #[test]
    fn each_group_vlan_reaches_the_bridge_and_only_a_served_trunk_carries_them() {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.networks.groups =
            vec![with_vlan("home", "192.168.42.1", 10), with_vlan("visitors", "192.168.43.1", 20)];
        desired.networks.trunks = vec![1, 2];
        desired.reachability = Some(nftables::tests::reachability());

        let os = render(&desired, &ports()).unwrap();

        let vlans: Vec<u16> = os.bridge.vlans.iter().map(|v| v.id).collect();
        assert_eq!(vlans, [10, 20]);
        assert_eq!(os.bridge.trunks, ["wp2".to_string()].into(), "the WAN's port is never a trunk");
        assert!(os.networkd.files.contains_key("11-wrenway-lan.20.netdev"));
        assert!(os.dnsmasq.contains("interface=lan.20\n"));
        let set: Vec<String> = os.sysctls.iter().map(|s| format!("{}={}", s.path, s.value)).collect();
        assert!(set.contains(&"net/ipv4/conf/lan.10/proxy_arp=1".to_string()), "{set:?}");
        assert!(!set.iter().any(|s| s.starts_with("net/ipv4/conf/lan/proxy_arp")), "never on the untagged LAN");
        assert!(set.contains(&"net/ipv4/neigh/lan.20/base_reachable_time_ms=10000".to_string()));
    }

    #[test]
    fn a_group_vlan_out_of_range_or_two_groups_with_one_vlan_are_refused() {
        let refused = |groups: Vec<wrenway_hal::GroupNetwork>| {
            let mut bad = desired(None, &[]);
            bad.networks.groups = groups;
            render(&bad, &ports()).unwrap_err()
        };

        assert_eq!(
            refused(vec![with_vlan("home", "192.168.42.1", 1)]),
            "the VLAN 1 of group \"home\" isn't from 2 to 4094"
        );
        assert_eq!(
            refused(vec![with_vlan("home", "192.168.42.1", 10), with_vlan("kids", "192.168.43.1", 10)]),
            "the groups \"home\" and \"kids\" have the same VLAN, 10"
        );
    }

    #[test]
    fn a_group_on_the_lan_subnet_itself_is_the_lan_and_its_vlan_carries_the_lan_subnet() {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.networks.groups =
            vec![with_vlan("home", "192.168.37.1", 10), with_vlan("visitors", "192.168.43.1", 20)];
        desired.dhcp.groups = vec![
            wrenway_hal::DhcpGroup { id: "home".into(), devices: vec!["02:00:00:00:00:01".into()] },
            wrenway_hal::DhcpGroup { id: "visitors".into(), devices: vec!["02:00:00:00:00:02".into()] },
        ];

        let os = render(&desired, &ports()).unwrap();

        let held: Vec<String> = os.bridge.groups.iter().map(|g| format!("{}/{}", g.address, g.prefix)).collect();
        assert_eq!(held, ["192.168.43.1/24"], "the bridge holds the LAN address once, as the LAN's");
        assert!(!os.dnsmasq.contains("tag:group-home"), "Home's devices are served from the LAN's range");
        assert!(os.dnsmasq.contains("dhcp-range=tag:lan-subnet,192.168.37.2,192.168.37.254,255.255.255.0"));
        assert!(os.dnsmasq.contains("dhcp-range=tag:!known,192.168.37.2,192.168.37.254,255.255.255.0"));
        assert!(os.dnsmasq.contains("dhcp-range=tag:lan.10,192.168.37.2,192.168.37.254,255.255.255.0"));
        assert_eq!(os.dnsmasq.matches("dhcp-range=192.168.37.0,static,255.255.255.0\n").count(), 1);
        assert_eq!(
            dnsmasq::host_lines(&os.dnsmasq_hosts),
            ["02:00:00:00:00:01,set:lan-subnet", "02:00:00:00:00:02,set:group-visitors"]
        );
        let vlans: Vec<(u16, String)> = os.bridge.vlans.iter().map(|v| (v.id, v.address.address.to_string())).collect();
        assert_eq!(vlans, [(10, "192.168.37.1".to_string()), (20, "192.168.43.1".to_string())]);
    }

    #[test]
    fn a_newcomer_is_served_from_the_subnet_of_the_group_the_dhcp_area_names_else_from_the_lan() {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.networks.groups = vec![group("home", "192.168.37.1", 24), group("untrusted", "192.168.44.1", 24)];
        let newcomers_from = |group: Option<&str>| {
            let mut desired = desired.clone();
            desired.dhcp.newcomers = group.map(str::to_string);
            let os = render(&desired, &ports()).unwrap();
            let line = os.dnsmasq.lines().find(|line| line.starts_with("dhcp-range=tag:!known,")).unwrap();
            line.trim_start_matches("dhcp-range=tag:!known,").split(',').next().unwrap().to_string()
        };

        assert_eq!(newcomers_from(Some("untrusted")), "192.168.44.2", "Untrusted's, from Activate on (#206)");
        assert_eq!(newcomers_from(None), "192.168.37.2", "the LAN subnet, before Activate");
        assert_eq!(newcomers_from(Some("home")), "192.168.37.2", "Home's is the LAN subnet");
        assert_eq!(newcomers_from(Some("garage")), "192.168.37.2", "a group with no subnet");
    }

    #[test]
    fn a_second_group_on_the_lan_subnet_or_one_inside_it_is_refused() {
        let refused = |groups: Vec<wrenway_hal::GroupNetwork>| {
            let mut bad = desired(None, &[]);
            bad.networks.groups = groups;
            render(&bad, &ports()).unwrap_err()
        };

        assert_eq!(
            refused(vec![group("home", "192.168.37.1", 24), group("kids", "192.168.37.1", 24)]),
            "the subnet of group \"kids\" overlaps the LAN subnet"
        );
        assert_eq!(
            refused(vec![group("home", "192.168.37.1", 25)]),
            "the subnet of group \"home\" overlaps the LAN subnet"
        );
    }

    #[test]
    fn a_group_subnet_that_isnt_one_or_overlaps_the_lan_or_another_is_refused() {
        let refused = |groups: Vec<wrenway_hal::GroupNetwork>| {
            let mut bad = desired(None, &[]);
            bad.networks.groups = groups;
            render(&bad, &ports()).unwrap_err()
        };

        assert_eq!(
            refused(vec![group("home", "router", 24)]),
            "the address \"router\" of group \"home\" isn't an IPv4 address"
        );
        assert_eq!(
            refused(vec![group("home", "192.168.42.1", 31)]),
            "the prefix length 31 of group \"home\" isn't from 1 to 30"
        );
        assert_eq!(
            refused(vec![group("home", "192.168.37.9", 24)]),
            "the subnet of group \"home\" overlaps the LAN subnet"
        );
        assert_eq!(
            refused(vec![group("home", "192.168.42.1", 24), group("kids", "192.168.0.1", 16)]),
            "the subnet of group \"kids\" overlaps the LAN subnet"
        );
        assert_eq!(
            refused(vec![group("home", "192.168.42.1", 24), group("kids", "192.168.42.129", 25)]),
            "the subnets of groups \"home\" and \"kids\" overlap"
        );
        assert_eq!(
            refused(vec![group("home, set:x", "192.168.42.1", 24)]),
            "the group id \"home, set:x\" isn't letters, digits, _ and - only"
        );
    }

    #[test]
    fn the_rate_limits_shape_the_bridge_and_the_wan_and_share_the_black_holes_netdev_table() {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.rate_limits = Some(rate_limits::tests::rate_limits());

        let without_firewall = render(&desired, &ports()).unwrap();
        desired.reachability = Some(nftables::tests::reachability());
        let os = render(&desired, &ports()).unwrap();

        assert!(without_firewall.firewall.is_none(), "the maps wait for the reachability area");
        let shaping = os.shaping.unwrap();
        assert_eq!(shaping.shapers.keys().collect::<Vec<_>>(), ["lan", "wp1"]);
        assert_eq!(shaping.unshaped, ["wp2".to_string(), "wp3".to_string()].into());
        let firewall = os.firewall.unwrap();
        let netdev: Vec<&nftables::Table> =
            firewall.tables.iter().filter(|t| t.family == nftables::Family::Netdev).collect();
        assert_eq!(netdev.len(), 1);
        assert!(netdev[0].chains.iter().any(|c| c.name == rate_limits::DOWN_CHAIN));
        assert!(netdev[0].sets.iter().any(|s| s.name == black_hole::SET));
    }

    #[test]
    fn the_debug_profiles_sshd_is_reached_from_the_lan_only_when_the_hal_is_told_to() {
        let mut debug = desired(Some(1), &[2]);
        debug.reachability = Some(super::nftables::tests::reachability());
        let plain = render(&debug, &ports()).unwrap().firewall.unwrap();
        debug.ssh = true;

        let mut admitted = plain.clone();
        admitted.admit_ssh();
        assert_eq!(render(&debug, &ports()).unwrap().firewall, Some(admitted));
    }
}
