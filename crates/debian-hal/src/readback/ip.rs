//! What `ip -j` and `bridge -j` list: the routing rules (`ip -j -N rule show`), each link with its
//! bridge and its IPv4 addresses (`ip -j address show`), whether the bridge filters by VLAN (`ip -d -j
//! link show`), and the VLANs each of its ports carries (`bridge -j vlan show`). Only the compared
//! fields are kept.

use std::{collections::BTreeMap, net::Ipv4Addr};

use serde::Deserialize;
use serde_json::Value;

use crate::render::Rule;

/// A routing rule as listed: the fields a rule of the HAL's has, and anything else it matches on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenRule {
    pub priority: u32,
    /// Its table by number; `None` for a rule with another action, such as `unreachable`.
    pub table: Option<u32>,
    pub suppress_prefixlength: Option<u8>,
    /// What else it matches on or does (`oif`, `fwmark`, `from` a prefix, …), as listed.
    pub more: BTreeMap<String, Value>,
}

impl SeenRule {
    /// The rule, when it is one of the shape the HAL writes: from anywhere, perhaps only for sockets
    /// bound to one interface or packets with one bit among their marks, to a table.
    /// A rule for an interface that is gone (`"oif_detached": null`, a NIC unplugged) is the same
    /// rule: it holds again for the interface by that name when it is back.
    pub fn plain(&self) -> Option<Rule> {
        let mut more = self.more.clone();
        more.remove("oif_detached");
        let oif = match more.remove("oif") {
            None => None,
            Some(Value::String(oif)) => Some(oif),
            Some(_) => return None,
        };
        // In hexadecimal, each: `0x40000`.
        let mark = more.remove("fwmark");
        if mark != more.remove("fwmask") {
            return None;
        }
        let mark = match mark {
            None => None,
            Some(Value::String(mark)) => Some(u32::from_str_radix(mark.trim_start_matches("0x"), 16).ok()?),
            Some(_) => return None,
        };
        let table = self.table.filter(|_| more.is_empty())?;
        Some(Rule { priority: self.priority, table, suppress_prefixlength: self.suppress_prefixlength, oif, mark })
    }

    /// Whether it is one of the kernel's three, which nobody owns: `local`, `main` and `default`.
    pub fn is_the_kernels(&self) -> bool {
        self.plain().is_some_and(|rule| {
            [Rule::lookup(0, 255), Rule::lookup(32766, 254), Rule::lookup(32767, 253)].contains(&rule)
        })
    }
}

impl std::fmt::Display for SeenRule {
    /// As the HAL would write it, or as listed with whatever else it matches on.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.plain() {
            Some(rule) => write!(f, "{rule}"),
            None => {
                let more = serde_json::to_string(&self.more).unwrap_or_default();
                let table = self.table.map(|t| format!(" lookup {t}")).unwrap_or_default();
                write!(f, "priority {}:{table} {more}", self.priority)
            }
        }
    }
}

/// The rules in `ip -j -N rule show`'s output. With `-N` the table comes as a number, though in a
/// string (`"table": "101"`).
pub fn rules(json: &str) -> Result<Vec<SeenRule>, String> {
    #[derive(Deserialize)]
    struct Listed {
        priority: u32,
        table: Option<String>,
        suppress_prefixlen: Option<u8>,
        #[serde(flatten)]
        more: BTreeMap<String, Value>,
    }
    let listed: Vec<Listed> = serde_json::from_str(json).map_err(|e| format!("ip rule's listing: {e}"))?;
    listed
        .into_iter()
        .map(|l| {
            let table = l.table.map(|t| t.parse().map_err(|_| format!("ip rule listed table {t:?}"))).transpose()?;
            let mut more = l.more;
            // From anywhere is no match at all, and who added it is no part of what it does.
            if more.get("src").is_some_and(|s| s == "all") {
                more.remove("src");
            }
            more.remove("protocol");
            Ok(SeenRule { priority: l.priority, table, suppress_prefixlength: l.suppress_prefixlen, more })
        })
        .collect()
}

/// A link as `ip -j address show` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Its interface index.
    pub index: u32,
    pub name: String,
    /// Its hardware address, as listed (`02:00:00:00:00:02`); the loopback's is all zeroes, and
    /// some kinds of link have none.
    pub hardware_address: Option<String>,
    /// The link it is on, if any: under a port, the built-in switch's own
    /// ([`crate::openwrt::switch_ports`]).
    pub on: Option<String>,
    /// The bridge it is in, if any.
    pub master: Option<String>,
    /// Its IPv4 addresses, each with its prefix length.
    pub ipv4: Vec<(Ipv4Addr, u8)>,
    /// Those of its IPv4 addresses that end, as a DHCP lease does: on the bridge, one the HAL holds
    /// in another DHCP server's range before Activate (#318). The rest last.
    pub ending: Vec<Ipv4Addr>,
}

/// The links in `ip -j address show`'s output.
pub fn links(json: &str) -> Result<Vec<Link>, String> {
    #[derive(Deserialize)]
    struct Listed {
        ifindex: u32,
        ifname: String,
        address: Option<String>,
        link: Option<String>,
        master: Option<String>,
        #[serde(default)]
        addr_info: Vec<Address>,
    }
    #[derive(Deserialize)]
    struct Address {
        family: String,
        local: String,
        prefixlen: u8,
        /// Seconds left, or `u32::MAX` for an address that lasts.
        valid_life_time: Option<u64>,
    }
    let listed: Vec<Listed> = serde_json::from_str(json).map_err(|e| format!("ip address's listing: {e}"))?;
    listed
        .into_iter()
        .map(|l| {
            let ipv4 = l
                .addr_info
                .iter()
                .filter(|a| a.family == "inet")
                .map(|a| Ok((a.local.parse().map_err(|_| format!("ip listed address {:?}", a.local))?, a.prefixlen)))
                .collect::<Result<_, String>>()?;
            let ending = l
                .addr_info
                .iter()
                .filter(|a| a.family == "inet" && a.valid_life_time.is_some_and(|t| t < u64::from(u32::MAX)))
                .filter_map(|a| a.local.parse().ok())
                .collect();
            let hardware_address = l.address;
            Ok(Link { index: l.ifindex, name: l.ifname, hardware_address, on: l.link, master: l.master, ipv4, ending })
        })
        .collect()
}

/// A VLAN a bridge's port carries, as `bridge -j vlan show` lists it: its ID, whether untagged frames
/// that come in on the port are put on it (its PVID), and whether it goes out untagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Membership {
    pub vlan: u16,
    pub pvid: bool,
    pub untagged: bool,
}

impl std::fmt::Display for Membership {
    /// `1 (PVID, untagged)`, or `10` for a VLAN carried tagged.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let flags: Vec<&str> = [(self.pvid, "PVID"), (self.untagged, "untagged")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect();
        match flags.is_empty() {
            true => write!(f, "{}", self.vlan),
            false => write!(f, "{} ({})", self.vlan, flags.join(", ")),
        }
    }
}

/// The VLANs each bridge port (the bridge itself too) carries, by its name, from `bridge -j vlan
/// show`: a range (`vlanEnd`) as each VLAN in it.
pub fn bridge_vlans(json: &str) -> Result<BTreeMap<String, Vec<Membership>>, String> {
    #[derive(Deserialize)]
    struct Port {
        ifname: String,
        #[serde(default)]
        vlans: Vec<Vlan>,
    }
    #[derive(Deserialize)]
    struct Vlan {
        vlan: u16,
        #[serde(rename = "vlanEnd")]
        end: Option<u16>,
        #[serde(default)]
        flags: Vec<String>,
    }
    let ports: Vec<Port> = serde_json::from_str(json).map_err(|e| format!("bridge vlan's listing: {e}"))?;
    Ok(ports
        .into_iter()
        .map(|port| {
            let mut vlans: Vec<Membership> = port
                .vlans
                .iter()
                .flat_map(|v| {
                    let pvid = v.flags.iter().any(|f| f == "PVID");
                    let untagged = v.flags.iter().any(|f| f == "Egress Untagged");
                    (v.vlan..=v.end.unwrap_or(v.vlan)).map(move |vlan| Membership { vlan, pvid, untagged })
                })
                .collect();
            vlans.sort();
            (port.ifname, vlans)
        })
        .collect())
}

/// Whether the bridge `ip -d -j link show` lists filters by VLAN.
pub fn vlan_filtering(json: &str) -> Result<bool, String> {
    let listed: Value = serde_json::from_str(json).map_err(|e| format!("ip link's listing: {e}"))?;
    Ok(listed[0]["linkinfo"]["info_data"]["vlan_filtering"].as_u64() == Some(1))
}
#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = include_str!("../../testdata/ip-rule.json");
    const ADDRESSES: &str = include_str!("../../testdata/ip-addr.json");

    #[test]
    fn the_rules_read_with_their_tables_as_numbers_and_the_kernels_three_are_told_apart() {
        let rules = rules(RULES).unwrap();

        let plain: Vec<Option<Rule>> = rules.iter().map(SeenRule::plain).collect();
        let rule = |priority, table| Some(Rule::lookup(priority, table));
        assert_eq!(
            plain,
            [
                rule(0, 255),
                Some(Rule { suppress_prefixlength: Some(0), ..Rule::lookup(1000, 254) }),
                rule(1001, 101),
                Some(Rule { oif: Some("wp1".into()), ..Rule::lookup(1101, 101) }),
                Some(Rule { oif: Some("wp3".into()), ..Rule::lookup(1103, 103) }),
                rule(32766, 254),
                rule(32767, 253)
            ]
        );
        let kernels: Vec<u32> = rules.iter().filter(|r| r.is_the_kernels()).map(|r| r.priority).collect();
        assert_eq!(kernels, [0, 32766, 32767]);
    }

    #[test]
    fn a_rule_that_matches_on_more_is_none_of_the_shape_the_hal_writes() {
        let rules = rules(
            r#"[{"priority":900,"src":"all","oif":"wp1","iif":"wp2","table":"101"},
                {"priority":901,"src":"192.0.2.0","srclen":24,"table":"254","protocol":"4"},
                {"priority":902,"src":"all","action":"unreachable"},
                {"priority":903,"src":"all","table":"254","protocol":"4"}]"#,
        )
        .unwrap();

        let plain: Vec<Option<Rule>> = rules.iter().map(SeenRule::plain).collect();
        assert_eq!(plain, [None, None, None, Some(Rule::lookup(903, 254))]);
    }

    #[test]
    fn a_rule_for_an_interface_that_is_gone_is_the_same_rule() {
        // As ip lists it once the interface is deleted.
        let rules = rules(r#"[{"priority":1102,"src":"all","oif":"wp2","oif_detached":null,"table":"102"}]"#).unwrap();

        assert_eq!(rules[0].plain(), Some(Rule { oif: Some("wp2".into()), ..Rule::lookup(1102, 102) }));
    }

    #[test]
    fn each_link_reads_with_its_index_hardware_address_bridge_and_ipv4_addresses_and_which_of_them_end() {
        let links = links(ADDRESSES).unwrap();

        let link = |index, name: &str, hardware_address: &str, master: Option<&str>, ipv4: &[(&str, u8)]| Link {
            index,
            name: name.into(),
            hardware_address: Some(hardware_address.into()),
            on: None,
            master: master.map(String::from),
            ipv4: ipv4.iter().map(|(a, p)| (a.parse().unwrap(), *p)).collect(),
            ending: Vec::new(),
        };
        assert_eq!(
            links,
            [
                link(1, "lo", "00:00:00:00:00:00", None, &[("127.0.0.1", 8)]),
                Link {
                    ending: vec!["198.51.100.192".parse().unwrap()],
                    ..link(2, "wp1", "02:00:00:00:00:02", None, &[("198.51.100.192", 24)])
                },
                link(3, "wp2", "02:00:00:00:00:03", Some("lan"), &[]),
                link(4, "wp3", "02:00:00:00:00:04", None, &[]),
                link(6, "lan", "02:00:00:00:00:06", None, &[("192.168.37.1", 24)]),
            ]
        );
    }

    #[test]
    fn each_bridge_port_reads_with_the_vlans_it_carries_and_a_range_as_each_vlan_in_it() {
        let vlans = bridge_vlans(include_str!("../../testdata/bridge-vlan.json")).unwrap();
        let ranged = bridge_vlans(r#"[{"ifname":"wp2","vlans":[{"vlan":10,"vlanEnd":12}]}]"#).unwrap();

        let lan = Membership { vlan: 1, pvid: true, untagged: true };
        let tagged = |vlan| Membership { vlan, pvid: false, untagged: false };
        assert_eq!(vlans["wp2"], [lan, tagged(10), tagged(20)]);
        assert_eq!(vlans["wp3"], [lan]);
        assert_eq!(ranged["wp2"], [tagged(10), tagged(11), tagged(12)]);
        assert_eq!(lan.to_string(), "1 (PVID, untagged)");
    }
}
