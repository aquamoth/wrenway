//! The rate limits (pure): the rate limits area in; each throttled device's tc class, and the
//! nftables maps that sort its traffic into it, out.
//!
//! **One HTB class per limited device in each direction it is limited in**, with its rate equal to its ceiling and
//! an fq_codel leaf, so each device is held to its own limit whatever the others do:
//!
//! - **Download** is shaped on the LAN bridge, as the bridge sends it on: the `netdev` table's
//!   `throttle_down` chain, on the bridge's egress hook, sets the packet's `meta priority` to the
//!   device's class by its destination hardware address (`ether daddr map @throttled_down`), when it
//!   came in from the WAN port, as its mark says ([`FROM_THE_WAN`]): what the box itself or another
//!   group's device sends the device is no download from the internet.
//!   Neither the `inet` table's forward nor postrouting hook can: the hardware address isn't known
//!   there yet. Only what the bridge itself sends passes there, so traffic between served ports is
//!   never shaped.
//! - **Upload** is shaped on the WAN port, and on the line the box is leaving for as long as anything is
//!   still open there (#507), a class on each: the `inet` table's `throttle_up` chain marks each packet
//!   from the LAN with the device's mark by its source hardware address (`meta mark set ether saddr
//!   map @throttled_up`), and an `fw` filter per device sends that mark to its class. The mark
//!   survives NAT. While there are two lines, the chain `throttle_lines` drops what a device sends over
//!   its limit on both together ([`on_both_lines`]).
//!
//! The bare acknowledgements of a TCP download pass the upload's limit by, and an upload's the download's
//! ([`bare_ack`]): held to a low limit, they would slow the other direction too.
//!
//! A device in no map is in no class: HTB sends its packets straight on, unshaped. Who is
//! throttled is map elements and tc classes, so a promotion out of Untrusted deletes one element
//! from each map and one class from each HTB, and a new limit is a `tc class change`.
//!
//! A device's class is worked out from its hardware address ([`throttled`]), so it is the same in
//! every run and after a restart, and its mark is its class's id ([`class_mark`]).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;
use wrenway_hal::RateLimits;

use super::{
    BRIDGE,
    counters::FROM_THE_WAN,
    nftables::{
        Chain, Data, Element, Family, HARDWARE_ADDRESS, Hook, LanSide, Ruleset, Set, Table, hardware_address, is,
    },
};
use crate::drift::Area;

/// The HTB's handle on each interface it shapes, and so the major of each class: `1:`.
pub const MAJOR: u16 = 1;

/// The classes devices get: from `1:100` to `1:feff`. The leaf of class `1:N` is the qdisc `N:`,
/// so none is `1:`, the root, or `ffff:`, the ingress.
const FIRST_CLASS: u16 = 0x100;
const CLASSES: u16 = 0xfe00;

/// The `inet` chain and map that mark each throttled device's upload.
pub const UP_CHAIN: &str = "throttle_up";
pub const UP_MAP: &str = "throttled_up";

/// The `inet` chain that holds each device's upload to its limit over two lines together.
pub const LINES_CHAIN: &str = "throttle_lines";

/// The `netdev` chain and map that sort each throttled device's download into its class.
pub const DOWN_CHAIN: &str = "throttle_down";
pub const DOWN_MAP: &str = "throttled_down";

/// The devices that are throttled, by hardware address (lowercase).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Throttled {
    pub devices: BTreeMap<String, Throttle>,
}

/// How one device is throttled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Throttle {
    /// Its class's minor, the same in both directions: `0x1f3` for `1:1f3`.
    pub class: u16,
    /// The most it may receive, in kilobits per second; `None` when that isn't limited.
    pub download_kbps: Option<u32>,
    /// The most it may send, in kilobits per second; `None` when that isn't limited.
    pub upload_kbps: Option<u32>,
}

/// The HTB on each interface the HAL shapes, and the HAL's other interfaces, which carry none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shaping {
    /// Each shaped interface, by name: the LAN bridge, and the lines out when there are any.
    pub shapers: BTreeMap<String, Shaper>,
    /// The ports' other interfaces: an HTB the HAL left there (on a WAN port since moved) goes.
    pub unshaped: BTreeSet<String>,
}

/// One interface's HTB.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shaper {
    /// Each class's minor, with its rate (and ceiling) in kilobits per second.
    pub classes: BTreeMap<u16, u32>,
    /// Whether packets find their class by their mark, through an `fw` filter per class (the
    /// upload), rather than by their priority (the download).
    pub marked: bool,
}

/// The devices `rate_limits` throttles, each with its class. Refuses a hardware address that isn't
/// one, a device in two throttled groups, and a limit of 0, which HTB can't carry.
pub fn throttled(rate_limits: &RateLimits) -> Result<Throttled, String> {
    let mut limits: BTreeMap<String, (&str, Option<u32>, Option<u32>)> = BTreeMap::new();
    for group in &rate_limits.groups {
        if group.download_kbps == Some(0) || group.upload_kbps == Some(0) {
            return Err(format!("the group {:?} has a limit of 0 kbit/s", group.id));
        }
        for device in &group.devices {
            let address = hardware_address(device)?;
            let limit = (group.id.as_str(), group.download_kbps, group.upload_kbps);
            if let Some((other, ..)) = limits.insert(address.clone(), limit) {
                return Err(format!("{address} is throttled in both {other:?} and {:?}", group.id));
            }
        }
    }
    let mut taken = BTreeSet::new();
    let devices = limits
        .into_iter()
        .map(|(address, (_, download_kbps, upload_kbps))| {
            let mut class = FIRST_CLASS + (hash(&address) % u32::from(CLASSES)) as u16;
            while !taken.insert(class) {
                class = if class == FIRST_CLASS + CLASSES - 1 { FIRST_CLASS } else { class + 1 };
            }
            (address, Throttle { class, download_kbps, upload_kbps })
        })
        .collect();
    Ok(Throttled { devices })
}

/// A class's id as a packet mark, and so as its `fw` filter's handle: `0x101f3` for `1:1f3`.
pub fn class_mark(class: u16) -> u32 {
    u32::from(MAJOR) << 16 | u32::from(class)
}

/// A class's id as nft and tc write it: `1:1f3`.
pub fn class_id(class: u16) -> String {
    format!("{MAJOR:x}:{class:x}")
}

/// The HTB on the LAN bridge (download) and on each of `out`, the interfaces now of the WAN port and the
/// line the box is leaving (upload), for `throttled`; every other interface in `ports` (the ports'
/// interfaces now) carries none.
pub fn shaping(throttled: &Throttled, out: &[&str], ports: &[&str]) -> Shaping {
    let classes = |limit: fn(&Throttle) -> Option<u32>| {
        throttled.devices.values().filter_map(|t| Some((t.class, limit(t)?))).collect()
    };
    let mut shapers =
        BTreeMap::from([(BRIDGE.to_string(), Shaper { classes: classes(|t| t.download_kbps), marked: false })]);
    for line in out {
        shapers.insert(line.to_string(), Shaper { classes: classes(|t| t.upload_kbps), marked: true });
    }
    let unshaped = ports.iter().filter(|p| !out.contains(p)).map(|p| p.to_string()).collect();
    Shaping { shapers, unshaped }
}

/// Adds to `ruleset` the chains and maps that sort each of `throttled` into its class: in the
/// `inet` table for the upload, and in the `netdev` table (made when there is none yet) for the
/// download. They are the same whoever is throttled, so only their elements change. The upload is
/// sorted on the whole `lan` side, the group VLANs too; the download on the bridge, which all of
/// it goes out through.
pub fn firewall(ruleset: &mut Ruleset, throttled: &Throttled, lan: &LanSide) {
    // The devices limited in a direction, each with what sorts it into its class there.
    let elements = |limit: fn(&Throttle) -> Option<u32>, data: fn(&Throttle) -> Data| -> BTreeSet<Element> {
        let limited = throttled.devices.iter().filter(|(_, t)| limit(t).is_some());
        limited.map(|(address, t)| Element { address: address.clone(), data: Some(data(t)) }).collect()
    };

    let inet = table(ruleset, Family::Inet);
    inet.sets.push(Set {
        name: UP_MAP.into(),
        area: Area::RateLimits,
        key: HARDWARE_ADDRESS,
        map: Some("mark"),
        elements: elements(|t| t.upload_kbps, |t| Data::Mark(class_mark(t.class))),
    });
    inet.chains.push(Chain {
        name: UP_CHAIN.into(),
        hook: Some(Hook { kind: "filter", hook: "prerouting", priority: 0, policy: "accept", device: None }),
        rules: up_rules(lan),
    });

    let netdev = table(ruleset, Family::Netdev);
    netdev.sets.push(Set {
        name: DOWN_MAP.into(),
        area: Area::RateLimits,
        key: HARDWARE_ADDRESS,
        map: Some("classid"),
        elements: elements(|t| t.download_kbps, |t| Data::Class(class_id(t.class))),
    });
    netdev.chains.push(Chain {
        name: DOWN_CHAIN.into(),
        hook: Some(Hook { kind: "filter", hook: "egress", priority: 0, policy: "accept", device: Some(BRIDGE.into()) }),
        rules: down_rules(),
    });
}

/// Adds to `ruleset` the chain that holds what each of `throttled` sends out of `lines` together to its
/// limit, for as long as the box is leaving one of them for the other (#507): a class on each line lets it send as
/// much on both. It sorts by the mark alone, after the chain that takes the leaving's bit off it.
pub fn on_both_lines(ruleset: &mut Ruleset, throttled: &Throttled, lines: &[String]) {
    let limited = throttled.devices.values().filter_map(|t| Some((t.class, t.upload_kbps?)));
    let rules = limited.map(|(class, kbps)| {
        let rate = u64::from(kbps) * 125;
        vec![
            is(json!({"meta": {"key": "oifname"}}), json!({"set": lines})),
            is(json!({"meta": {"key": "mark"}}), json!(class_mark(class))),
            json!({"limit": {
                "rate": rate, "rate_unit": "bytes", "per": "second", "inv": true,
                "burst": rate.max(LARGEST_PACKET), "burst_unit": "bytes",
            }}),
            json!({"drop": null}),
        ]
    });
    let rules = rules.collect();
    table(ruleset, Family::Inet).chains.push(Chain {
        name: LINES_CHAIN.into(),
        hook: Some(Hook { kind: "filter", hook: "postrouting", priority: 1, policy: "accept", device: None }),
        rules,
    });
}

/// The most the kernel handles as one packet, some 64 kB, which a limit has to have room for.
const LARGEST_PACKET: u64 = 65_536;

/// The largest IP packet that is taken for a bare acknowledgement: 40 bytes of headers, and as many of
/// TCP options.
const BARE_ACK: u32 = 80;

/// The Ethernet header, which a packet's length counts on the bridge's egress, but not in the `inet` table.
const ETHERNET_HEADER: u32 = 14;

/// Passes a bare TCP acknowledgement by, one with no other flag and no room for more than a few bytes
/// of data, where a packet's length counts `header` bytes before the IP packet. What is sent one way is
/// acknowledged with a packet for every few it brings, so a low limit the other way would hold it to
/// some forty times that limit.
fn bare_ack(header: u32) -> Vec<serde_json::Value> {
    let flags = json!({"&": [
        {"payload": {"protocol": "tcp", "field": "flags"}},
        {"|": ["fin", "syn", "rst", "psh", "ack"]},
    ]});
    vec![
        json!({"match": {"op": "<=", "left": {"meta": {"key": "length"}}, "right": BARE_ACK + header}}),
        json!({"match": {"op": "==", "left": flags, "right": "ack"}}),
        json!({"accept": null}),
    ]
}

/// What marks each limited device's upload: a packet from the LAN gets its device's mark.
fn up_rules(lan: &LanSide) -> Vec<Vec<serde_json::Value>> {
    vec![bare_ack(0), vec![lan.matches("iifname"), by_hardware_address("mark", "saddr", UP_MAP)]]
}

/// What sorts each limited device's download into its class: a packet that came in from the WAN port.
fn down_rules() -> Vec<Vec<serde_json::Value>> {
    let from_the_wan = is(json!({"meta": {"key": "mark"}}), json!(FROM_THE_WAN));
    vec![bare_ack(ETHERNET_HEADER), vec![from_the_wan, by_hardware_address("priority", "daddr", DOWN_MAP)]]
}

/// The statement that sets a packet's `key` to what `map` has for the hardware address in `field`.
fn by_hardware_address(key: &str, field: &str, map: &str) -> serde_json::Value {
    json!({"mangle": {
        "key": {"meta": {"key": key}},
        "value": {"map": {"key": {"payload": {"protocol": "ether", "field": field}}, "data": format!("@{map}")}},
    }})
}

/// The ruleset's table of `family`, added when it has none.
fn table(ruleset: &mut Ruleset, family: Family) -> &mut Table {
    let at = match ruleset.tables.iter().position(|t| t.family == family) {
        Some(at) => at,
        None => {
            ruleset.tables.push(Table { family, sets: vec![], filled: vec![], chains: vec![] });
            ruleset.tables.len() - 1
        }
    };
    &mut ruleset.tables[at]
}

/// FNV-1a, 32 bits, of a hardware address.
fn hash(address: &str) -> u32 {
    address.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

#[cfg(test)]
pub(crate) mod tests {
    use wrenway_hal::GroupRateLimit;

    use super::*;
    use crate::render::nftables::{ruleset, tests::reachability};

    pub fn untrusted(devices: &[&str], download_kbps: u32, upload_kbps: u32) -> GroupRateLimit {
        GroupRateLimit {
            id: "untrusted".into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
            download_kbps: Some(download_kbps),
            upload_kbps: Some(upload_kbps),
        }
    }

    /// Untrusted, with two devices, at 2000 kbit/s down and 1000 up.
    pub fn rate_limits() -> RateLimits {
        RateLimits { groups: vec![untrusted(&["02:00:00:00:00:21", "02:00:00:00:00:22"], 2000, 1000)] }
    }

    #[test]
    fn each_device_has_a_class_of_its_own_worked_out_from_its_hardware_address() {
        let throttled = throttled(&rate_limits()).unwrap();
        let again = throttled.clone();
        let fewer = super::throttled(&RateLimits { groups: vec![untrusted(&["02:00:00:00:00:22"], 2000, 1000)] });

        let classes: BTreeSet<u16> = throttled.devices.values().map(|t| t.class).collect();
        assert_eq!(classes.len(), 2);
        assert!(classes.iter().all(|c| (0x100..=0xfeff).contains(c)), "{classes:x?}");
        assert_eq!(throttled, again);
        assert_eq!(
            fewer.unwrap().devices["02:00:00:00:00:22"],
            throttled.devices["02:00:00:00:00:22"],
            "a promotion changes no other device's class"
        );
    }

    #[test]
    fn two_devices_whose_addresses_share_a_class_get_the_next_free_one() {
        // Many devices: some of them collide, and each still gets a class of its own.
        let devices: Vec<String> = (0..2000).map(|n| format!("02:00:00:00:{:02x}:{:02x}", n / 256, n % 256)).collect();
        let many = RateLimits {
            groups: vec![GroupRateLimit {
                id: "untrusted".into(),
                devices,
                download_kbps: Some(1),
                upload_kbps: Some(1),
            }],
        };

        let throttled = throttled(&many).unwrap();

        let classes: BTreeSet<u16> = throttled.devices.values().map(|t| t.class).collect();
        assert_eq!(classes.len(), 2000);
    }

    #[test]
    fn a_bad_address_a_device_throttled_twice_or_a_limit_of_0_is_refused() {
        let twice = RateLimits {
            groups: vec![
                untrusted(&["02:00:00:00:00:21"], 1, 1),
                GroupRateLimit { id: "visitors".into(), ..untrusted(&["02:00:00:00:00:21"], 1, 1) },
            ],
        };

        assert_eq!(
            throttled(&RateLimits { groups: vec![untrusted(&["tablet"], 1, 1)] }),
            Err("\"tablet\" isn't a hardware address".into())
        );
        assert_eq!(
            throttled(&twice),
            Err("02:00:00:00:00:21 is throttled in both \"untrusted\" and \"visitors\"".into())
        );
        assert_eq!(
            throttled(&RateLimits { groups: vec![untrusted(&[], 0, 1)] }),
            Err("the group \"untrusted\" has a limit of 0 kbit/s".into())
        );
    }

    #[test]
    fn addresses_are_lowercased() {
        let upper = RateLimits { groups: vec![untrusted(&["02:00:00:00:00:AB"], 1, 1)] };

        assert_eq!(throttled(&upper).unwrap().devices.keys().collect::<Vec<_>>(), ["02:00:00:00:00:ab"]);
    }

    #[test]
    fn a_class_is_its_id_as_a_mark_and_in_hexadecimal_as_nft_and_tc_write_it() {
        assert_eq!(class_mark(0x1f3), 0x101f3);
        assert_eq!(class_id(0x1f3), "1:1f3");
    }

    #[test]
    fn the_bridge_shapes_the_download_and_each_line_out_the_upload_by_mark_and_no_other_port_anything() {
        let throttled = throttled(&rate_limits()).unwrap();
        let class = |address: &str| throttled.devices[address].class;

        let shaping = shaping(&throttled, &["wp1", "usb0"], &["wp1", "wp2", "wp3", "usb0"]);

        let both = |rate| BTreeMap::from([(class("02:00:00:00:00:21"), rate), (class("02:00:00:00:00:22"), rate)]);
        assert_eq!(shaping.shapers["lan"], Shaper { classes: both(2000), marked: false });
        assert_eq!(shaping.shapers["wp1"], Shaper { classes: both(1000), marked: true });
        assert_eq!(shaping.shapers["usb0"], shaping.shapers["wp1"], "the line being left, as the one in use");
        assert_eq!(shaping.unshaped, ["wp2".to_string(), "wp3".to_string()].into());
    }

    #[test]
    fn a_device_whose_uploads_alone_are_limited_has_a_class_and_an_element_for_them_alone() {
        let things =
            GroupRateLimit { id: "1".into(), download_kbps: None, ..untrusted(&["02:00:00:00:00:31"], 1, 300) };
        let throttled = throttled(&RateLimits { groups: vec![untrusted(&["02:00:00:00:00:21"], 2000, 1000), things] });
        let throttled = throttled.unwrap();
        let class = |address: &str| throttled.devices[address].class;
        let (both, up_alone) = (class("02:00:00:00:00:21"), class("02:00:00:00:00:31"));

        let shaping = shaping(&throttled, &["wp1"], &["wp1"]);
        let mut rules = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        firewall(&mut rules, &throttled, &LanSide::default());

        assert_eq!(shaping.shapers["lan"].classes, [(both, 2000)].into());
        assert_eq!(shaping.shapers["wp1"].classes, [(both, 1000), (up_alone, 300)].into());
        let addresses = |name: &str| -> Vec<&str> {
            let set = rules.tables.iter().flat_map(|t| &t.sets).find(|s| s.name == name).unwrap();
            set.elements.iter().map(|e| e.address.as_str()).collect()
        };
        assert_eq!(addresses(UP_MAP), ["02:00:00:00:00:21", "02:00:00:00:00:31"]);
        assert_eq!(addresses(DOWN_MAP), ["02:00:00:00:00:21"]);
    }

    #[test]
    fn over_two_lines_a_devices_uploads_share_one_limit() {
        let throttled = throttled(&RateLimits { groups: vec![untrusted(&["02:00:00:00:00:21"], 2000, 1000)] }).unwrap();
        let mut rules = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();

        on_both_lines(&mut rules, &throttled, &["wp1".into(), "usb0".into()]);

        let inet = rules.tables.iter().find(|t| t.family == Family::Inet).unwrap();
        let chain = inet.chains.iter().find(|c| c.name == LINES_CHAIN).unwrap();
        let mark = class_mark(throttled.devices["02:00:00:00:00:21"].class);
        assert_eq!(
            chain.rules,
            [vec![
                is(json!({"meta": {"key": "oifname"}}), json!({"set": ["wp1", "usb0"]})),
                is(json!({"meta": {"key": "mark"}}), json!(mark)),
                json!({"limit": {
                    "rate": 125_000, "rate_unit": "bytes", "per": "second", "inv": true,
                    "burst": 125_000, "burst_unit": "bytes",
                }}),
                json!({"drop": null}),
            ]]
        );
    }

    #[test]
    fn with_no_wan_only_the_download_is_shaped_and_with_nobody_throttled_no_class_is_left() {
        let shaping = shaping(&Throttled::default(), &[], &["wp1", "wp2"]);

        assert_eq!(shaping.shapers.keys().collect::<Vec<_>>(), ["lan"]);
        assert!(shaping.shapers["lan"].classes.is_empty());
        assert_eq!(shaping.unshaped.len(), 2);
    }

    #[test]
    fn the_maps_send_each_device_to_its_class_and_the_netdev_table_is_made_once() {
        let throttled = throttled(&rate_limits()).unwrap();
        let class = throttled.devices["02:00:00:00:00:21"].class;
        let mut rules = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();

        firewall(&mut rules, &throttled, &LanSide::default());

        let inet = rules.tables.iter().find(|t| t.family == Family::Inet).unwrap();
        let up = inet.sets.iter().find(|s| s.name == UP_MAP).unwrap();
        assert_eq!(up.map, Some("mark"));
        assert!(up.elements.contains(&Element {
            address: "02:00:00:00:00:21".into(),
            data: Some(Data::Mark(0x10000 | u32::from(class)))
        }));
        let netdev: Vec<&Table> = rules.tables.iter().filter(|t| t.family == Family::Netdev).collect();
        assert_eq!(netdev.len(), 1);
        let down = netdev[0].sets.iter().find(|s| s.name == DOWN_MAP).unwrap();
        assert_eq!(down.elements.len(), 2);
        assert_eq!(
            netdev[0].chains.iter().find(|c| c.name == DOWN_CHAIN).unwrap().hook.as_ref().unwrap().device.as_deref(),
            Some("lan")
        );
    }

    #[test]
    fn whoever_is_throttled_the_chains_are_the_same_so_only_elements_change() {
        let mut few = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let mut none = few.clone();

        firewall(&mut few, &throttled(&rate_limits()).unwrap(), &LanSide::default());
        firewall(&mut none, &Throttled::default(), &LanSide::default());

        assert_eq!(few.structure(), none.structure());
        assert_ne!(few.elements(), none.elements());
    }
}
