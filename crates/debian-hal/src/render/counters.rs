//! The counters (pure): how the ruleset counts each device's bytes to and from the internet, and
//! what `nft -j` lists of them, read.
//!
//! **Two sets the kernel fills itself**, one element per device and access group, each with a byte
//! counter of its own:
//!
//! - **Upload**: `counted_up` in the `inet` table, by the hardware address a packet came from. Its
//!   chain is on `forward` after the reachability's own, so only what may pass is counted: from the
//!   LAN side out of the WAN port.
//! - **Download**: `counted_down` in the `bridge` table, by the hardware address a packet goes to.
//!   That address isn't known on `forward` yet, so the chain there marks what came in from the WAN
//!   port ([`FROM_THE_WAN`], a packet mark), and the bridge's `output` counts what carries the mark,
//!   after the pause and after the rate limits have dropped what they drop.
//!
//! Traffic between two groups' subnets, the box's own and what the bridge passes between its ports
//! are no internet traffic and never counted.
//!
//! **The group** is the one on the connection's mark ([`super::nftables::mark`]), which the firewall
//! let the packet through by: a device that moves counts in its new group from its next packet on,
//! and one on a group VLAN counts in the VLAN's group.
//!
//! **Nobody lists the devices**: a packet from an address not counted yet adds it. The converger and
//! the readback leave the elements alone ([`super::nftables::Table::counted`]), and loading the rules
//! again keeps them, so the counts run on until the box restarts. Each chain only counts, and lets
//! every packet pass: once a set holds [`MOST_COUNTED`], a new device goes uncounted, never cut off.
//!
//! The bytes are the IP packets': no Ethernet header, and packets the NIC driver merged (GRO) count
//! one IP and TCP header for all of them.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use wrenway_hal::DeviceCounters;

use super::nftables::{Chain, Family, Hook, LanSide, Ruleset, ether, is, mark};

/// The set, and the chain that fills it, for what the devices send.
pub const UP: &str = "counted_up";

/// The set, and the chain that fills it, for what they receive.
pub const DOWN: &str = "counted_down";

/// The mark of a packet routed in from the WAN port, from `forward` to the bridge's `output`: apart
/// from the marks of the rate limits' classes ([`super::rate_limits::class_mark`]).
const FROM_THE_WAN: u32 = 0x2_0000;

/// The most devices each set counts, a device in two groups twice.
pub const MOST_COUNTED: u32 = 4096;

/// The priority of the counting chains: after the chains that decide (0).
const COUNTING: i32 = 10;

/// Adds the sets and chains that count what the devices on the `lan` side send to and receive from
/// the internet, out of `wan`, the WAN port's interface. The sets are there without a WAN too, so
/// one that goes and comes back loses no count.
pub fn add(ruleset: &mut Ruleset, wan: Option<&str>, lan: &LanSide) {
    let meta = |key: &str| json!({"meta": {"key": key}});
    for table in &mut ruleset.tables {
        let (name, hook, rules) = match table.family {
            Family::Inet => {
                let rules = wan.map(|wan| {
                    let mark = json!({"mangle": {"key": meta("mark"), "value": FROM_THE_WAN}});
                    vec![
                        vec![lan.matches("iifname"), is(meta("oifname"), json!(wan)), counted(UP, "saddr")],
                        vec![is(meta("iifname"), json!(wan)), mark],
                    ]
                });
                (UP, "forward", rules.unwrap_or_default())
            }
            Family::Bridge => {
                (DOWN, "output", vec![vec![is(meta("mark"), json!(FROM_THE_WAN)), counted(DOWN, "daddr")]])
            }
            Family::Netdev => continue,
        };
        table.counted.push(name);
        table.chains.push(Chain {
            name: name.into(),
            hook: Some(Hook { kind: "filter", hook, priority: COUNTING, policy: "accept", device: None }),
            rules,
        });
    }
}

/// The set `name` as the HAL declares it: by hardware address and mark, filled by the packets.
pub fn declaration(family: Family, name: &str) -> Value {
    json!({"set": {
        "family": family.as_str(), "table": super::nftables::TABLE, "name": name,
        "type": [super::nftables::HARDWARE_ADDRESS, super::nftables::MARK],
        "flags": ["dynamic"], "size": MOST_COUNTED,
    }})
}

/// Counts the packet in the set `name`, by its Ethernet `field` and its connection's mark.
fn counted(name: &str, field: &str) -> Value {
    json!({"set": {
        "op": "add",
        "elem": {"concat": [ether(field), {"ct": {"key": "mark"}}]},
        "set": format!("@{name}"),
        "stmt": [{"counter": null}],
    }})
}

/// Each device's byte counts, by hardware address, then by group, from `nft -j`'s listing of each
/// set; `groups` are the ids of the groups there are, by which a mark is read.
pub fn devices<'a>(
    up: &str,
    down: &str,
    groups: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<DeviceCounters>, String> {
    let ids: BTreeMap<u32, &str> = groups.into_iter().map(|id| (mark(id), id)).collect();
    let mut devices: BTreeMap<(String, u32), DeviceCounters> = BTreeMap::new();
    for (listing, sent) in [(up, true), (down, false)] {
        for (hardware_address, mark, bytes) in elements(listing)? {
            let device = devices.entry((hardware_address.clone(), mark)).or_insert_with(|| DeviceCounters {
                hardware_address,
                group: ids.get(&mark).map(|id| id.to_string()),
                ..DeviceCounters::default()
            });
            if sent {
                device.sent_bytes = bytes;
            } else {
                device.received_bytes = bytes;
            }
        }
    }
    Ok(devices.into_values().collect())
}

/// Each element of the set in `listing` (`nft -j list set`): its hardware address, mark and bytes.
fn elements(listing: &str) -> Result<Vec<(String, u32, u64)>, String> {
    let listed: Value = serde_json::from_str(listing).map_err(|e| format!("nft's listing of a set: {e}"))?;
    let set = listed["nftables"].as_array().into_iter().flatten().find_map(|o| o.get("set"));
    let set = set.ok_or("nft listed no set")?;
    let read = |element: &Value| {
        let element = element.get("elem")?;
        let key = element["val"]["concat"].as_array()?;
        let mark = u32::try_from(key.get(1)?.as_u64()?).ok()?;
        Some((key.first()?.as_str()?.to_ascii_lowercase(), mark, element["counter"]["bytes"].as_u64()?))
    };
    set["elem"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| read(e).ok_or_else(|| format!("an element nft lists as {e}")))
        .collect()
}
