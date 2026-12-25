//! Reading an OpenWrt switch over ubus (#214), signed in as root, into the same reading the SNMP
//! reader gives ([`ItemReading`]): it has no SNMP agent and no LLDP.
//!
//! - **Its ports**: each `lanN` device, as OpenWrt's DSA names a switch's front ports, is port N, its
//!   link and speed as `network.device status` tells them (`carrier`, and `speed` as `1000F`).
//! - **Its uplink** ([`uplink`]): its ports' received-packet counters, read before and after a
//!   burst of [`BURST`] calls from the router, each a connection of its own, and again after a quiet
//!   window as long as the burst took. Its forwarding table ([`crate::table`]) can't tell it for sure:
//!   the router is one address there, and one device talking only to its neighbours is as many.
//! - **Its VLAN settings**: from UCI's `bridge-vlan` sections on its bridge.
//! - **Who is behind it**: its forwarding table where the router installed its reader
//!   ([`crate::table`], #214), else none, and bursts locate them (#221); no LLDP neighbours. Access
//!   points report Wi-Fi clients via `iwinfo`, and whether their Wi-Fi puts each on its group's VLAN
//!   ([`crate::wifi::by_group`], #434).

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use serde_json::{Value, json};
use wrenway_adoption::{
    BURST as BASE_BURST, Counters, Failure, ItemReading, Learned, Octets, PortVlans, PortsReading, ReadPort,
    STANDS_OUT as BASE_STANDS_OUT, Station, StoodOut, rises, stands_out,
};

use crate::{INTERFACE, list, sections, text, ubus::Ubus};

/// How many calls the burst that finds its uplink makes.
pub const BURST: u64 = BASE_BURST;

/// How far under the burst every other port's extra rise must stay: under half of it.
pub const STANDS_OUT: u64 = BASE_STANDS_OUT;

/// How many times the burst is tried before the uplink is given up on.
const TRIES: usize = 2;

/// Reads the switch or access point at `at` in `ubus`'s signed-in session, with its forwarding
/// table where it was read (`table`, #214).
pub async fn read(ubus: &mut Ubus, at: Ipv4Addr, table: Option<Vec<Learned>>) -> Result<ItemReading, Failure> {
    let names = front_ports(ubus, at).await?;
    let octets_at = tokio::time::Instant::now();
    let mut status = devices(ubus, at, &names).await?;
    let ports = ports(&status);
    // Before the burst, at the start of every reading, as the SNMP reader reads them (#340).
    let octets = octets(&status);
    let mut uplink = None;
    for _ in 0..TRIES {
        let before = received(&status);
        let started = tokio::time::Instant::now();
        for _ in 0..BURST {
            // The answer doesn't matter: each call crosses its uplink, answered or not.
            let _ = ubus.call(at, "session", "access", json!({})).await;
        }
        let took = started.elapsed();
        status = devices(ubus, at, &names).await?;
        let after = received(&status);
        // As long again without the burst: what each port's own traffic brings in meanwhile.
        tokio::time::sleep(took).await;
        status = devices(ubus, at, &names).await?;
        uplink = self::uplink(&rises(&before, &after), &rises(&after, &received(&status)));
        if uplink.is_some() {
            break;
        }
    }
    if uplink.is_none() {
        tracing::info!("the OpenWrt at {at}: no port stood out under a burst of calls, so its uplink isn't known");
    }
    let vlans = vlans(ubus, at, &ports, &names).await?;
    // Not known counts as not by group: its clients show weak separation then.
    let (stations, wifi_by_group) = match status.contains_key("br-lan") {
        true => {
            (stations(ubus, at).await.unwrap_or_default(), crate::wifi::by_group(ubus, at).await.unwrap_or_default())
        }
        false => Default::default(),
    };
    let forwarding_table = table.is_some();
    let learned = table.unwrap_or_default();
    let octets_at = Some(octets_at);
    let firmware = ubus.call(at, "system", "board", json!({})).await.ok().as_ref().and_then(crate::firmware_of);
    Ok(ItemReading {
        firmware,
        ports,
        learned,
        forwarding_table,
        stations,
        wifi_by_group,
        vlans: Some(vlans),
        uplink,
        octets,
        octets_at,
        ..ItemReading::default()
    })
}

/// Reads only its ports' links and byte counters (#340), in `ubus`'s signed-in session at `at`.
pub async fn read_ports(ubus: &mut Ubus, at: Ipv4Addr) -> Result<PortsReading, Failure> {
    let names = front_ports(ubus, at).await?;
    let octets_at = Some(tokio::time::Instant::now());
    let status = devices(ubus, at, &names).await?;
    Ok(PortsReading { ports: ports(&status), octets: octets(&status), octets_at, ..PortsReading::default() })
}

/// Each front port's byte counters (#340), as `network.device status` tells them (`rx_bytes` and
/// `tx_bytes`: 64-bit, from the kernel).
pub fn octets(status: &BTreeMap<String, Value>) -> BTreeMap<u32, Octets> {
    status
        .iter()
        .filter_map(|(name, device)| {
            let port = port_number(name)?;
            let count = |name: &str| device.pointer(&format!("/statistics/{name}")).and_then(Value::as_u64);
            Some((port, Octets { received: count("rx_bytes")?, sent: count("tx_bytes")?, wraps: false }))
        })
        .collect()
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

async fn stations(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Vec<Station>, Failure> {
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
    Ok(found.into_iter().map(|(hardware_address, signal_dbm)| Station { hardware_address, signal_dbm }).collect())
}

async fn front_ports(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Vec<String>, Failure> {
    let Some((_, mut names)) = crate::ap_ports(ubus, at).await? else { return Ok(Vec::new()) };
    if let Some(socket) = crate::factory_socket(ubus, at, &names).await? {
        names.push(socket);
    }
    Ok(names)
}

/// `network.device status`: every device by name.
async fn devices(ubus: &mut Ubus, at: Ipv4Addr, names: &[String]) -> Result<BTreeMap<String, Value>, Failure> {
    let all = ubus
        .call(at, "network.device", "status", json!({}))
        .await
        .map_err(|e| e.failure("its devices couldn't be read"))?;
    let mut status: BTreeMap<String, Value> =
        all.as_object().map(|all| all.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    if !names.is_empty() {
        let mut raw = std::mem::take(&mut status);
        if let Some(bridge) = raw.remove("br-lan") {
            status.insert("br-lan".into(), bridge);
        }
        for name in names {
            if let Some(n) = crate::number(names, name) {
                status.insert(crate::port_name(n), raw.remove(name).unwrap_or_default());
            }
        }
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

/// The port the burst came in on, from how much each port's count rose in the window `with` it and
/// in a quiet one as long `without` it.
pub fn uplink(with: &BTreeMap<u32, u64>, without: &BTreeMap<u32, u64>) -> Option<u32> {
    match stands_out(with, without, None) {
        StoodOut::Port(port) => Some(port),
        _ => None,
    }
}

/// Its front ports' counters (#221): which have carrier, and how many packets each received and
/// sent.
pub fn counters(status: &BTreeMap<String, Value>) -> Counters {
    let mut counters = Counters::default();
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
pub async fn read_counters(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Counters, Failure> {
    let names = front_ports(ubus, at).await?;
    Ok(counters(&devices(ubus, at, &names).await?))
}

/// Each of `ports`' VLAN settings, from the `bridge-vlan` sections on the bridge its interface `lan`
/// is on, as staged in the session (what runs, in a session that staged nothing).
async fn vlans(
    ubus: &mut Ubus,
    at: Ipv4Addr,
    ports: &[ReadPort],
    names: &[String],
) -> Result<BTreeMap<u32, PortVlans>, Failure> {
    let lan = crate::section(ubus, at, "network", INTERFACE).await?.unwrap_or(Value::Null);
    let bridge = text(&lan, "device").and_then(|d| d.rsplit_once('.')).map(|(bridge, _)| bridge.to_string());
    let sections = sections(ubus, at, "network", "bridge-vlan").await?;
    let mut on_bridge: Vec<(u16, Vec<String>)> = sections
        .values()
        .filter(|s| bridge.is_none() || text(s, "device") == bridge.as_deref())
        .filter_map(|s| Some((text(s, "vlan")?.parse().ok()?, list(s, "ports"))))
        .collect();
    if bridge.as_deref() == Some("br-lan") {
        for (_, members) in &mut on_bridge {
            for name in members {
                let device = name.split(':').next().unwrap_or_default();
                if let Some(n) = crate::number(names, device) {
                    name.replace_range(..device.len(), &crate::port_name(n));
                }
            }
        }
    }
    Ok(port_vlans(&on_bridge, ports.iter().map(|p| p.port)))
}

/// Each port's VLAN settings from each VLAN's `ports` as `bridge-vlan` lists them.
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
    use super::*;

    #[test]
    fn stations_can_be_on_the_main_bss_or_on_a_dynamic_vlan() {
        let radios = serde_json::json!({"radio0":{"interfaces":[
            {"ifname":"ap","iwinfo":{"ssid":"Home"},"vlans":[{"ifname":"ap-home"},{"ifname":"ap-visitors"}]},
            {"ifname":"down"}
        ]},"radio1":{"interfaces":[{"ifname":"basic","iwinfo":{"ssid":"Home"}}]}});
        assert_eq!(station_interfaces(&radios), ["ap", "ap-home", "ap-visitors", "basic"].into());
    }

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
