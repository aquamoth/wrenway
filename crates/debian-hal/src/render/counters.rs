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
//! The upload is counted before the WAN port's rate limit, whose drops count too (no hook after it
//! knows the hardware address), the download after its own.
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
///
/// A set that is there already can't change its key, its flags or its size: nft refuses the whole
/// ruleset then ("File exists"). A HAL that needs another key gives its sets other names.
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
/// set; `groups` are the ids of the groups there are, by which a mark is read. What a group that is
/// gone used stays in the sets but isn't told: two such groups would look the same.
pub fn devices<'a>(
    up: &str,
    down: &str,
    groups: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<DeviceCounters>, String> {
    let ids: BTreeMap<u32, &str> = groups.into_iter().map(|id| (mark(id), id)).collect();
    let mut devices: BTreeMap<(String, u32), DeviceCounters> = BTreeMap::new();
    for (listing, sent) in [(up, true), (down, false)] {
        for (hardware_address, mark, bytes) in elements(listing)? {
            let Some(group) = ids.get(&mark) else { continue };
            let device = devices.entry((hardware_address.clone(), mark)).or_insert_with(|| DeviceCounters {
                hardware_address,
                group: group.to_string(),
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
    if set["elem"].as_array().is_some_and(|e| e.len() >= MOST_COUNTED as usize) {
        // Once for each run of the HAL, however often the counts are read.
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!("{} is full: a new device's traffic isn't counted until the box restarts", set["name"]);
        });
    }
    let read = |element: &Value| {
        let element = element.get("elem")?;
        let key = element["val"]["concat"].as_array()?;
        // One put there by hand, without a counter, counts nothing.
        let bytes = element.get("counter").map_or(Some(0), |c| c["bytes"].as_u64())?;
        let mark = u32::try_from(key.get(1)?.as_u64()?).ok()?;
        Some((key.first()?.as_str()?.to_ascii_lowercase(), mark, bytes))
    };
    set["elem"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| read(e).ok_or_else(|| format!("an element nft lists as {e}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        converge::nftables::{Loaded, must_load, plan},
        readback::nftables::{firewall, listing},
        render::nftables::{Table, ruleset, tests::reachability},
    };

    /// `nft -j list set` of 1.1.3, on a set with a device of Home's and one of a group that is gone.
    const COUNTED_UP: &str = r#"{"nftables": [{"metainfo": {"version": "1.1.3", "json_schema_version": 1}}, {"set": {"family": "inet", "name": "counted_up", "table": "wrenway", "type": ["ether_addr", "mark"], "handle": 1, "size": 4096, "flags": ["dynamic"], "elem": [{"elem": {"val": {"concat": ["02:00:00:00:00:09", 7]}, "counter": {"packets": 1, "bytes": 46}}}, {"elem": {"val": {"concat": ["02:00:00:00:00:01", MARK]}, "counter": {"packets": 24016, "bytes": 1105184}}}]}}]}"#;

    /// The same, of a set with nothing in it.
    const EMPTY: &str = r#"{"nftables": [{"metainfo": {"version": "1.1.3", "json_schema_version": 1}}, {"set": {"family": "bridge", "name": "counted_down", "table": "wrenway", "type": ["ether_addr", "mark"], "handle": 1, "size": 4096, "flags": ["dynamic"]}}]}"#;

    fn counted_up() -> String {
        COUNTED_UP.replace("MARK", &mark("home").to_string())
    }

    fn rendered(wan: Option<&str>) -> Ruleset {
        let lan = LanSide { vlans: vec![(10, "home".into())] };
        let mut ruleset = ruleset(wan, &lan, &reachability()).unwrap();
        add(&mut ruleset, wan, &lan);
        ruleset
    }

    fn chain<'a>(ruleset: &'a Ruleset, family: Family, name: &str) -> (&'a Table, &'a Chain) {
        let table = ruleset.tables.iter().find(|t| t.family == family).unwrap();
        (table, table.chains.iter().find(|c| c.name == name).unwrap())
    }

    #[test]
    fn only_what_the_firewall_let_through_is_counted_and_the_counting_chains_drop_nothing() {
        let ruleset = rendered(Some("wp1"));

        for (family, name, on) in [(Family::Inet, UP, "forward"), (Family::Bridge, DOWN, "output")] {
            let (table, counting) = chain(&ruleset, family, name);
            let decided = chain(&ruleset, family, on).1.hook.as_ref().unwrap();
            let hook = counting.hook.as_ref().unwrap();
            assert_eq!((hook.hook, hook.policy), (on, "accept"));
            assert!(hook.priority > decided.priority);
            assert!(!counting.rules.iter().flatten().any(|e| e.get("drop").is_some() || e.get("accept").is_some()));
            assert_eq!(table.counted, [name]);
        }
    }

    #[test]
    fn the_upload_is_from_the_whole_lan_side_out_of_the_wan_and_the_download_is_marked_as_it_comes_in() {
        let ruleset = rendered(Some("wp1"));

        let up = &chain(&ruleset, Family::Inet, UP).1.rules;
        assert_eq!(up[0][0], is(json!({"meta": {"key": "iifname"}}), json!({"set": ["lan", "lan.10"]})));
        assert_eq!(up[0][1], is(json!({"meta": {"key": "oifname"}}), json!("wp1")));
        assert_eq!(up[1][0], is(json!({"meta": {"key": "iifname"}}), json!("wp1")));
        let down = &chain(&ruleset, Family::Bridge, DOWN).1.rules;
        assert_eq!(down[0][0], is(json!({"meta": {"key": "mark"}}), json!(FROM_THE_WAN)));
        assert_eq!(FROM_THE_WAN & crate::render::rate_limits::class_mark(0), 0, "no rate limit's class");
    }

    #[test]
    fn a_set_is_declared_dynamic_as_a_list_as_nft_takes_it_with_no_rule_filling_it_yet() {
        let set = &declaration(Family::Inet, UP)["set"];
        assert_eq!(set["flags"], json!(["dynamic"]), "a bare string is refused");
        assert_eq!(set["size"], json!(MOST_COUNTED));
    }

    #[test]
    fn with_no_wan_the_sets_stay_and_nothing_goes_to_the_internet_to_be_counted() {
        let ruleset = rendered(None);

        assert!(chain(&ruleset, Family::Inet, UP).1.rules.is_empty());
        assert_eq!(ruleset.counted(), rendered(Some("wp1")).counted());
    }

    #[test]
    fn each_device_is_told_once_a_group_with_both_ways_and_not_in_a_group_that_is_gone() {
        let down = counted_up().replace("1105184", "99").replace("counted_up", "counted_down");

        let devices = devices(&counted_up(), &down, ["home", "iot"]).unwrap();

        let device = |hardware_address: &str, group: &str, sent_bytes, received_bytes| DeviceCounters {
            hardware_address: hardware_address.into(),
            group: group.into(),
            sent_bytes,
            received_bytes,
        };
        assert_eq!(devices, [device("02:00:00:00:00:01", "home", 1105184, 99)]);
    }

    #[test]
    fn a_device_that_only_sent_received_nothing_and_an_empty_set_counts_nobody() {
        let sent = devices(&counted_up(), EMPTY, ["home"]).unwrap();

        assert!(sent.iter().all(|d| d.sent_bytes > 0 && d.received_bytes == 0), "{sent:?}");
        assert_eq!(devices(EMPTY, EMPTY, ["home"]), Ok(vec![]));
        assert!(devices("{\"nftables\": []}", EMPTY, ["home"]).is_err(), "a set that isn't there");
        let by_hand = counted_up().replace(r#", "counter": {"packets": 24016, "bytes": 1105184}"#, "");
        assert_eq!(devices(&by_hand, EMPTY, ["home"]).unwrap()[0].sent_bytes, 0, "one with no counter");
    }

    /// What the packets add is neither a difference nor deleted, and a set is only declared.
    #[test]
    fn what_the_packets_add_is_no_drift_and_the_converger_leaves_it() {
        let rendered = rendered(Some("wp1"));
        let set = |elem: &str| {
            let mut listed: Value = serde_json::from_str(include_str!("../../testdata/nft-ruleset.json")).unwrap();
            let mut counted: Value = serde_json::from_str(elem).unwrap();
            listed["nftables"].as_array_mut().unwrap().push(counted["nftables"][1].take());
            listing(&listed.to_string()).unwrap()
        };
        let empty = EMPTY.replace("bridge", "inet").replace("counted_down", "counted_up");
        let (before, after) = (set(&empty), set(&counted_up()));
        let loaded = Loaded { rendered: rendered.structure(), baseline: before.structure.clone() };

        assert_eq!(before, after);
        assert!(!must_load(&rendered, Some(&loaded), &after));
        assert_eq!(plan(&rendered, false, &after), Vec::<Value>::new());
        let differences = |seen| firewall(&rendered, Some(&before.structure), seen);
        assert_eq!(differences(&before), differences(&after));
        let deleted = |c: &Value| c.get("delete").is_some_and(|d| d.get("set").is_some());
        assert!(!plan(&rendered, true, &after).iter().any(deleted), "loading the rules again keeps the set");
    }
}
