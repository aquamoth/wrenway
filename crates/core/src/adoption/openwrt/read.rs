//! Reading an OpenWrt switch over ubus (#214), signed in as root, into the same reading the SNMP
//! reader gives ([`crate::readings::ItemReading`]): it has no SNMP agent and no LLDP.
//!
//! - **Its ports**: each `lanN` device, as OpenWrt's DSA names a switch's front ports, is port N, its
//!   link and speed as `network.device status` tells them (`carrier`, and `speed` as `1000F`).
//! - **Its uplink** ([`uplink`]): root's LuCI session can't read the bridge's forwarding table, so the
//!   port the box is learned on can't be read. Its ports' received-packet counters can: they are read
//!   before and after a burst of [`BURST`] calls from the router, each a connection of its own, and
//!   again after a quiet window as long as the burst took. A port busy with its own traffic rises by
//!   as much in both; the one that rose by the burst more with it than without, with no other near
//!   that, is the one the router reaches it through. Once more if none stands out, and else none:
//!   the wiring then can't tell its way up.
//! - **Its VLAN settings**: from UCI's `bridge-vlan` sections on its bridge, as set (`lan4:u*`
//!   untagged and its PVID, `lan4:t` tagged; a port listed bare is untagged and its PVID on its one
//!   VLAN, tagged where it is on several, as netifd takes it).
//! - **Who is behind it**: no forwarding table to read, and neither LLDP neighbours nor Wi-Fi
//!   clients. The engine locates who is behind which port by bursts of its own toward each, watching
//!   these same counters ([`counters`], [`crate::locating`], #221), and puts that in as what it
//!   learned.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use serde_json::{Value, json};

use super::{INTERFACE, list, sections, text};
use crate::{
    adoption::{Failure, ubus::Ubus},
    readings::{ItemReading, PortVlans, ReadPort},
};

/// How many calls the burst that finds its uplink makes. Each is a connection of its own, a TLS
/// handshake and a request at least, so it brings the uplink's received count up by more than one
/// packet a call, well above what a quiet home sends a switch's port in the second it takes.
pub const BURST: u64 = crate::locating::BURST;

/// How far under the burst every other port's extra rise must stay: under half of it. A port whose
/// count rises by half the burst or more with it than without can't be told from the uplink, and
/// then none is.
pub const STANDS_OUT: u64 = crate::locating::STANDS_OUT;

/// How many times the burst is tried before the uplink is given up on.
const TRIES: usize = 2;

/// Reads the switch at `at` in `ubus`'s signed-in session.
pub async fn read(ubus: &mut Ubus, at: Ipv4Addr) -> Result<ItemReading, Failure> {
    let mut status = devices(ubus, at).await?;
    let ports = ports(&status);
    let mut uplink = None;
    for _ in 0..TRIES {
        let before = received(&status);
        let started = tokio::time::Instant::now();
        for _ in 0..BURST {
            // The answer doesn't matter: each call crosses its uplink, answered or not.
            let _ = ubus.call(at, "session", "access", json!({})).await;
        }
        let took = started.elapsed();
        status = devices(ubus, at).await?;
        let after = received(&status);
        // As long again without the burst: what each port's own traffic brings in meanwhile.
        tokio::time::sleep(took).await;
        status = devices(ubus, at).await?;
        uplink = self::uplink(&rises(&before, &after), &rises(&after, &received(&status)));
        if uplink.is_some() {
            break;
        }
    }
    if uplink.is_none() {
        tracing::info!("the OpenWrt at {at}: no port stood out under a burst of calls, so its uplink isn't known");
    }
    let vlans = vlans(ubus, at, &ports).await?;
    let stations = if status.contains_key("br-lan") { stations(ubus, at).await? } else { Vec::new() };
    Ok(ItemReading { ports, stations, vlans: Some(vlans), uplink, ..ItemReading::default() })
}

/// Linux moves an authorized station to the per-VLAN interface when hostapd
/// assigns it a group. The BSS itself still holds stations on basic firmware.
fn station_interfaces(radios: &Value) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    for bss in radios
        .as_object()
        .into_iter()
        .flat_map(|obj| obj.values())
        .flat_map(|radio| radio["interfaces"].as_array().into_iter().flatten())
    {
        if !bss["iwinfo"]["ssid"].is_string() {
            continue;
        }
        names.extend(text(bss, "ifname"));
        for vlan in bss["vlans"].as_array().into_iter().flatten() {
            names.extend(text(vlan, "ifname"));
        }
    }
    names
}

async fn stations(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Vec<crate::readings::Station>, Failure> {
    let radios = ubus
        .call(at, "luci-rpc", "getWirelessDevices", json!({}))
        .await
        .map_err(|e| e.failure("couldn't read its radios"))?;
    let mut found = BTreeMap::new();
    for name in station_interfaces(&radios) {
        let clients = ubus
            .call(at, "iwinfo", "assoclist", json!({"device":name}))
            .await
            .map_err(|e| e.failure("couldn't read its stations"))?;
        for station in clients["results"].as_array().into_iter().flatten() {
            if let Some(mac) = text(station, "mac")
                && station["authorized"] != false
                && let Some(signal) = station["signal"].as_i64().and_then(|v| i32::try_from(v).ok())
            {
                found.insert(mac.to_ascii_lowercase(), signal);
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|(hardware_address, signal_dbm)| crate::readings::Station { hardware_address, signal_dbm })
        .collect())
}

/// `network.device status`: every device by name.
async fn devices(ubus: &mut Ubus, at: Ipv4Addr) -> Result<BTreeMap<String, Value>, Failure> {
    let all = ubus
        .call(at, "network.device", "status", json!({}))
        .await
        .map_err(|e| e.failure("its devices couldn't be read"))?;
    let mut status: BTreeMap<String, Value> =
        all.as_object().map(|all| all.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    if status.contains_key("br-lan")
        && !status.keys().any(|name| port_number(name).is_some())
        && let Some(lan) = status.remove("eth0")
    {
        status.insert("lan1".into(), lan);
    }
    Ok(status)
}

/// The number of front port `name`: 4 for `lan4`.
pub fn port_number(name: &str) -> Option<u32> {
    name.strip_prefix("lan").filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
}

/// Its front ports, in order, each with its link's speed while its carrier is up.
pub fn ports(status: &BTreeMap<String, Value>) -> Vec<ReadPort> {
    let mut ports: Vec<ReadPort> = status
        .iter()
        .filter_map(|(name, device)| {
            let port = port_number(name)?;
            let up = device.get("carrier").and_then(Value::as_bool) == Some(true);
            // `1000F`: the speed, then H or F for its duplex; `-1F` or none while it doesn't tell.
            let speed = device.get("speed").and_then(Value::as_str).and_then(|s| {
                let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u32>().ok().filter(|mbps| *mbps > 0)
            });
            Some(ReadPort { port, speed_mbps: speed.filter(|_| up), both_can_mbps: None, wifi: false })
        })
        .collect();
    ports.sort_by_key(|p| p.port);
    ports
}

/// Each front port's received-packet count.
pub fn received(status: &BTreeMap<String, Value>) -> BTreeMap<u32, u64> {
    status
        .iter()
        .filter_map(|(name, device)| {
            let count = device.pointer("/statistics/rx_packets").and_then(Value::as_u64)?;
            Some((port_number(name)?, count))
        })
        .collect()
}

pub use crate::locating::rises;

/// The port the burst came in on, from how much each port's count rose in the window `with` it and
/// in a quiet one as long `without` it: the one whose extra rise (with less without) is [`BURST`] at
/// least, while every other's stays under 1/[`STANDS_OUT`] of it ([`crate::locating::stands_out`]);
/// `None` when no port does.
pub fn uplink(with: &BTreeMap<u32, u64>, without: &BTreeMap<u32, u64>) -> Option<u32> {
    match crate::locating::stands_out(with, without, None) {
        crate::locating::StoodOut::Port(port) => Some(port),
        _ => None,
    }
}

/// Its front ports' counters (#221): which have carrier, and how many packets each received and
/// sent.
pub fn counters(status: &BTreeMap<String, Value>) -> crate::locating::Counters {
    let mut counters = crate::locating::Counters::default();
    for (name, device) in status {
        let Some(port) = port_number(name) else { continue };
        if device.get("carrier").and_then(Value::as_bool) == Some(true) {
            counters.carrier.insert(port);
        }
        if let Some(count) = device.pointer("/statistics/rx_packets").and_then(Value::as_u64) {
            counters.received.insert(port, count);
        }
        if let Some(count) = device.pointer("/statistics/tx_packets").and_then(Value::as_u64) {
            counters.sent.insert(port, count);
        }
    }
    counters
}

/// Its front ports' counters, read now in `ubus`'s signed-in session at `at`.
pub async fn read_counters(ubus: &mut Ubus, at: Ipv4Addr) -> Result<crate::locating::Counters, Failure> {
    Ok(counters(&devices(ubus, at).await?))
}

/// Each of `ports`' VLAN settings, from the `bridge-vlan` sections on the bridge its interface `lan`
/// is on, as staged in the session (what runs, in a session that staged nothing).
async fn vlans(ubus: &mut Ubus, at: Ipv4Addr, ports: &[ReadPort]) -> Result<BTreeMap<u32, PortVlans>, Failure> {
    let lan = super::section(ubus, at, "network", INTERFACE).await?.unwrap_or(Value::Null);
    let bridge = text(&lan, "device").and_then(|d| d.rsplit_once('.')).map(|(bridge, _)| bridge.to_string());
    let sections = sections(ubus, at, "network", "bridge-vlan").await?;
    let on_bridge: Vec<(u16, Vec<String>)> = sections
        .values()
        .filter(|s| bridge.is_none() || text(s, "device") == bridge.as_deref())
        .filter_map(|s| Some((text(s, "vlan")?.parse().ok()?, list(s, "ports"))))
        .collect();
    let mut on_bridge = on_bridge;
    if bridge.as_deref() == Some("br-lan") {
        for (_, members) in &mut on_bridge {
            for name in members {
                *name = name.replacen("eth0:", "lan1:", 1);
            }
        }
    }
    Ok(port_vlans(&on_bridge, ports.iter().map(|p| p.port)))
}

/// Each port's VLAN settings from each VLAN's `ports` as `bridge-vlan` lists them: `lan4:u*` untagged
/// and its PVID, `lan4:t` tagged; a port listed bare is untagged and its PVID where it is on one VLAN
/// alone, and tagged where it is on several. Every port of `ports` has settings, none for one on no
/// VLAN.
pub fn port_vlans(vlans: &[(u16, Vec<String>)], ports: impl Iterator<Item = u32>) -> BTreeMap<u32, PortVlans> {
    let mut set: BTreeMap<u32, PortVlans> = ports.map(|p| (p, PortVlans::default())).collect();
    let mut on: BTreeMap<u32, BTreeSet<u16>> = BTreeMap::new();
    for (vlan, members) in vlans {
        for member in members {
            if let Some(port) = port_number(member.split(':').next().unwrap_or_default()) {
                on.entry(port).or_default().insert(*vlan);
            }
        }
    }
    for (vlan, members) in vlans {
        for member in members {
            let (name, flags) = member.split_once(':').unwrap_or((member, ""));
            let Some(port) = port_number(name) else { continue };
            let settings = set.entry(port).or_default();
            let alone = on.get(&port).is_some_and(|v| v.len() == 1);
            let (untagged, pvid) = match flags {
                "" => (alone, alone),
                flags => (flags.contains('u'), flags.contains('*')),
            };
            if untagged {
                settings.untagged.insert(*vlan);
            } else {
                settings.tagged.insert(*vlan);
            }
            if pvid {
                settings.pvid = Some(*vlan);
            }
        }
    }
    set
}

#[cfg(test)]
mod tests {
    #[test]
    fn stations_can_be_on_the_main_bss_or_on_a_dynamic_vlan() {
        let radios = serde_json::json!({"radio0":{"interfaces":[
            {"ifname":"ap","iwinfo":{"ssid":"Home"},"vlans":[{"ifname":"ap-home"},{"ifname":"ap-visitors"}]},
            {"ifname":"down"}
        ]},"radio1":{"interfaces":[{"ifname":"basic","iwinfo":{"ssid":"Home"}}]}});
        assert_eq!(super::station_interfaces(&radios), ["ap", "ap-home", "ap-visitors", "basic"].into());
    }

    use super::*;

    fn counts(of: &[(u32, u64)]) -> BTreeMap<u32, u64> {
        of.iter().copied().collect()
    }

    #[test]
    fn the_uplink_is_the_one_port_that_rose_by_the_burst_more_with_it_than_without() {
        let quiet = counts(&[(1, 10), (2, 0), (3, 2), (4, 3)]);
        assert_eq!(uplink(&counts(&[(1, 10), (2, 0), (3, 2), (4, 400)]), &quiet), Some(4));
        assert_eq!(uplink(&counts(&[(1, 10), (2, 0), (3, 2), (4, 3 + BURST)]), &quiet), Some(4), "the least");
        assert_eq!(uplink(&counts(&[(1, 10), (2, 0), (3, 2), (4, 2 + BURST)]), &quiet), None, "too few");
        let half = BURST / STANDS_OUT;
        assert_eq!(uplink(&counts(&[(1, 10 + half - 1), (2, 0), (3, 2), (4, 400)]), &quiet), Some(4), "under half");
        assert_eq!(uplink(&counts(&[(1, 10 + half), (2, 0), (3, 2), (4, 400)]), &quiet), None, "another at half");
        assert_eq!(uplink(&counts(&[(1, 400), (2, 0), (3, 2), (4, 400)]), &quiet), None, "two");
        assert_eq!(uplink(&counts(&[]), &counts(&[])), None, "no ports");
    }

    #[test]
    fn a_port_busy_with_its_own_traffic_rises_as_much_without_the_burst_and_isnt_the_uplink() {
        let with = counts(&[(1, 5000), (2, 0), (3, 1), (4, 260)]);
        let without = counts(&[(1, 4990), (2, 0), (3, 0), (4, 8)]);
        assert_eq!(uplink(&with, &without), Some(4));
        assert_eq!(uplink(&with, &counts(&[(1, 4000), (4, 8)])), None, "busier with the burst: can't be told");
    }

    #[test]
    fn a_count_that_went_back_rose_by_nothing() {
        assert_eq!(rises(&counts(&[(1, 1000), (4, 10)]), &counts(&[(1, 3), (4, 200)])), counts(&[(1, 0), (4, 190)]));
    }

    #[test]
    fn a_port_is_a_lan_device_by_its_number_and_its_speed_counts_while_its_carrier_is_up() {
        let status: BTreeMap<String, Value> = [
            ("lan2", json!({ "carrier": false, "speed": "-1F", "statistics": { "rx_packets": 0 } })),
            ("lan10", json!({ "carrier": true, "speed": "1000F", "statistics": { "rx_packets": 5 } })),
            ("lan1", json!({ "carrier": true, "speed": "100H", "statistics": { "rx_packets": 9 } })),
            ("switch", json!({ "carrier": true, "speed": "1000F", "statistics": { "rx_packets": 99 } })),
            ("switch.1", json!({ "carrier": true })),
            ("lanx", json!({ "carrier": true })),
        ]
        .into_iter()
        .map(|(n, v)| (n.to_string(), v))
        .collect();
        let port = |port, speed| ReadPort { port, speed_mbps: speed, both_can_mbps: None, wifi: false };
        assert_eq!(ports(&status), [port(1, Some(100)), port(2, None), port(10, Some(1000))]);
        assert_eq!(received(&status), counts(&[(1, 9), (2, 0), (10, 5)]));
    }

    #[test]
    fn its_counters_are_each_front_ports_carrier_and_received_and_sent_packets() {
        let status: BTreeMap<String, Value> = [
            ("lan1", json!({ "carrier": true, "statistics": { "rx_packets": 9, "tx_packets": 12 } })),
            ("lan2", json!({ "carrier": false, "statistics": { "rx_packets": 0, "tx_packets": 0 } })),
            ("switch", json!({ "carrier": true, "statistics": { "rx_packets": 99, "tx_packets": 98 } })),
        ]
        .into_iter()
        .map(|(n, v)| (n.to_string(), v))
        .collect();
        let read = counters(&status);
        assert_eq!(read.carrier, BTreeSet::from([1]));
        assert_eq!(read.received, counts(&[(1, 9), (2, 0)]));
        assert_eq!(read.sent, counts(&[(1, 12), (2, 0)]));
    }

    #[test]
    fn each_ports_vlans_are_as_its_bridge_vlans_list_it() {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let vlans = [(1, list(&["lan1:u*", "lan2:u*", "lan4:u*"])), (10, list(&["lan4:t"])), (99, list(&["lan4:t"]))];
        let set = port_vlans(&vlans, 1..=4);
        let vlans_of = |pvid, tagged: &[u16], untagged: &[u16]| PortVlans {
            pvid,
            tagged: tagged.iter().copied().collect(),
            untagged: untagged.iter().copied().collect(),
        };
        assert_eq!(set[&1], vlans_of(Some(1), &[], &[1]));
        assert_eq!(set[&3], vlans_of(None, &[], &[]), "on no VLAN: disabled");
        assert_eq!(set[&4], vlans_of(Some(1), &[10, 99], &[1]));

        let first_boot = port_vlans(&[(1, list(&["lan1", "lan2"]))], 1..=2);
        assert_eq!(first_boot[&1], vlans_of(Some(1), &[], &[1]), "bare on its one VLAN");
        let several = port_vlans(&[(1, list(&["lan1"])), (10, list(&["lan1"]))], 1..=1);
        assert_eq!(several[&1], vlans_of(None, &[1, 10], &[]), "bare on several");
    }
}
