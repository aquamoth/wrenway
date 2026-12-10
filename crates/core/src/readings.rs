//! What the appliance reads over SNMP from each switch and access point found, to work out the
//! wiring ([`crate::wiring`]): its ports with their speeds and states, its LLDP neighbours, and its
//! forwarding table. What is read is observed, never set: the engine keeps the latest reading of
//! each in memory ([`crate::observations::Readings`]), and reads each again every few minutes
//! ([`crate::engine::READ_EVERY`]).
//!
//! **Its ports are its bridge ports**, numbered as BRIDGE-MIB numbers them (`dot1dBasePort`), which
//! is the number LLDP-MIB names a port by too (`lldpRemLocalPortNum`) and, on small switches, the
//! number printed on it. `dot1dBasePortIfIndex` says which interface (`ifIndex`) each is, whose
//! `ifOperStatus` and `ifHighSpeed` say whether its link is up and what it runs at. One with no bridge
//! port table has its Ethernet and Wi-Fi interfaces as its ports, by their `ifIndex`. Only a
//! physical port or a radio is a port, by its interface's `ifType`: a link aggregation group
//! (`ieee8023adLag`), which many switches list as a bridge port of its own, a VLAN interface, the
//! CPU and the loopback are none (#190).
//!
//! **What a port and the far end both can do** comes from MAU-MIB, where the switch answers it: the
//! speeds the port advertised while negotiating its link (`ifMauAutoNegCapAdvertisedBits`) and those
//! it heard the far end advertise (`ifMauAutoNegCapReceivedBits`); the fastest in both is what the
//! cable could run at, so one slower is a slow cable ([`crate::plan`]). Many switches don't answer
//! it, and then nobody can tell.
//!
//! **Its forwarding table** is Q-BRIDGE-MIB's (`dot1qTpFdbTable`), as a VLAN-aware switch keeps it,
//! or BRIDGE-MIB's (`dot1dTpFdbTable`) when that one is empty; only `learned` entries count: an
//! address someone behind that port sent from. **Its LLDP neighbours** are `lldpRemTable`'s: the
//! neighbour's chassis id, when it is a hardware address, and its own port, when its port id names
//! one by number.
//!
//! **Its Wi-Fi clients and their signal** are read only from an access point (one with a Wi-Fi
//! radio, `ifType` 71), from the first of [`STATION_TABLES`] that lists any. No standard MIB has
//! them: IEEE 802.11's `dot11` tables have no signal per client and are rarely filled in, and each
//! make keeps its own table, or none (many stock access points answer no SNMP at all, and OpenWrt
//! tells it over ubus instead). The tables read are MikroTik's (MIKROTIK-MIB): RouterOS's wireless
//! registration table (`mtxrWlRtabTable`) and RouterOS 7's `wifi` package's
//! (`mtxrWifiRegistrationTable`), each a client's signal in dBm, indexed by its hardware address
//! and the radio's `ifIndex`. Another make's table is one more entry there. An access point that
//! answers none still has its Wi-Fi clients on its radio by its forwarding table, with no signal
//! ([`crate::wiring`]).
//!
//! **Its VLAN settings**, where it tells them (#153), are Q-BRIDGE-MIB's: each port's `dot1qPvid`,
//! and for each VLAN the ports set up to send it (`dot1qVlanStaticEgressPorts`) and those of them
//! that send it untagged (`dot1qVlanStaticUntaggedPorts`). The static table is what was set by hand,
//! not what MAC authentication put a port on since. Many switches don't answer these (the newer
//! IEEE8021-Q-BRIDGE-MIB isn't read), and one that doesn't is simply not checked against its
//! hand-setup steps ([`crate::plan`]).

use std::collections::{BTreeMap, BTreeSet};

use wrenway_snmp::{Client, Oid, Value, mib};

/// The most rows of one table read from one switch.
const MOST_ROWS: usize = 4096;

/// A make's table of an access point's Wi-Fi clients: the column that holds each one's signal, in
/// dBm, and where in each row's index its hardware address starts (six numbers, one per byte).
#[derive(Debug, Clone, Copy)]
pub struct StationTable {
    pub signal: &'static [u32],
    pub address_at: usize,
}

/// The tables of Wi-Fi clients read, in order: the first that lists any is the access point's.
pub const STATION_TABLES: &[StationTable] = &[
    // RouterOS's wireless package: INDEX { mtxrWlRtabAddr, mtxrWlRtabIface }.
    StationTable { signal: mib::MTXR_WL_RTAB_STRENGTH, address_at: 0 },
    // RouterOS 7's wifi package: INDEX { mtxrWifiRegistrationMacAddress, mtxrWifiRegistrationInterface }.
    StationTable { signal: mib::MTXR_WIFI_REGISTRATION_SIGNAL, address_at: 0 },
];

/// What the appliance read from one reported switch or access point.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemReading {
    /// Its ports, in order.
    pub ports: Vec<ReadPort>,
    /// Each LLDP neighbour it hears, in the order of its ports.
    pub neighbours: Vec<Neighbour>,
    /// Each hardware address its forwarding table has learned, once, with the port.
    pub learned: Vec<Learned>,
    /// An access point's Wi-Fi clients with their signal, where it lists them (`STATION_TABLES`).
    pub stations: Vec<Station>,
    /// Each port's VLAN settings, by its number, where it tells them over Q-BRIDGE-MIB; `None` when
    /// it doesn't, so they can't be checked.
    pub vlans: Option<BTreeMap<u32, PortVlans>>,
    /// Its uplink, the port towards the box, where it tells it outright: an OpenWrt switch read over
    /// ubus, which has no forwarding table to read (#214). The wiring goes by it over what it learned.
    pub uplink: Option<u32>,
}

/// What one port of a switch is set to carry, as Q-BRIDGE-MIB tells of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortVlans {
    /// The VLAN an untagged frame that arrives on it is put in (`dot1qPvid`), where it tells.
    pub pvid: Option<u16>,
    /// The VLANs it is set to send tagged: in its VLANs' egress ports, not their untagged ports.
    pub tagged: BTreeSet<u16>,
    /// The VLANs it is set to send untagged.
    pub untagged: BTreeSet<u16>,
}

/// One port of a switch or an access point, as it tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadPort {
    /// Its bridge port number.
    pub port: u32,
    /// The speed its link runs at, in Mbit/s; `None` while its link is down, or it doesn't tell.
    pub speed_mbps: Option<u32>,
    /// The fastest speed it and the far end both advertise, in Mbit/s, where it tells (MAU-MIB);
    /// `None` where it doesn't, or either advertises none.
    pub both_can_mbps: Option<u32>,
    /// Whether it is a Wi-Fi radio (`ifType` 71): an access point's clients are behind it.
    pub wifi: bool,
}

/// An LLDP neighbour a switch hears on one of its ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    /// The port it is heard on.
    pub port: u32,
    /// Its chassis id, when it is a hardware address: lowercase, as `02:00:00:00:00:21`.
    pub chassis: Option<String>,
    /// Its own port, when its port id names one by number (the digits at the end of its text).
    pub far_port: Option<u32>,
    /// The name it gives for itself.
    pub name: Option<String>,
}

/// A hardware address a switch learned on one of its ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Learned {
    /// Lowercase, as `02:00:00:00:00:01`.
    pub hardware_address: String,
    pub port: u32,
}

/// A Wi-Fi client of an access point, as its table of clients lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Station {
    /// Lowercase, as `02:00:00:00:00:05`.
    pub hardware_address: String,
    /// The signal the access point hears it at, in dBm.
    pub signal_dbm: i32,
}

/// Reads one switch or access point with `client`; `None` when it doesn't answer.
pub async fn read(client: &Client) -> Option<ItemReading> {
    let walk = |column: &'static [u32]| async move { client.walk(&Oid::new(column), MOST_ROWS).await };
    // The first answers whether it answers at all.
    let kinds = walk(mib::IF_TYPE).await.ok()?;
    let mut table = Table::default();
    for column in [
        mib::IF_OPER_STATUS,
        mib::IF_HIGH_SPEED,
        mib::DOT1D_BASE_PORT_IF_INDEX,
        mib::DOT1Q_TP_FDB_PORT,
        mib::DOT1Q_TP_FDB_STATUS,
        mib::LLDP_REM_CHASSIS_ID_SUBTYPE,
        mib::LLDP_REM_CHASSIS_ID,
        mib::LLDP_REM_PORT_ID_SUBTYPE,
        mib::LLDP_REM_PORT_ID,
        mib::LLDP_REM_SYS_NAME,
        mib::IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS,
        mib::IF_MAU_AUTO_NEG_CAP_RECEIVED_BITS,
        mib::DOT1Q_PVID,
        mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS,
        mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS,
    ] {
        table.add(column, walk(column).await.unwrap_or_default());
    }
    table.add(mib::IF_TYPE, kinds);
    if table.rows(mib::DOT1Q_TP_FDB_PORT).is_empty() {
        for column in [mib::DOT1D_TP_FDB_PORT, mib::DOT1D_TP_FDB_STATUS] {
            table.add(column, walk(column).await.unwrap_or_default());
        }
    }
    let mut reading = table.reading();
    if reading.ports.iter().any(|p| p.wifi) {
        for stations in STATION_TABLES {
            reading.stations = stations.read(&walk(stations.signal).await.unwrap_or_default());
            if !reading.stations.is_empty() {
                break;
            }
        }
    }
    Some(reading)
}

impl StationTable {
    /// The clients in the rows of its signal column, each once.
    fn read(&self, rows: &[(Oid, Value)]) -> Vec<Station> {
        let mut stations: Vec<Station> = Vec::new();
        for (oid, value) in rows {
            let index = &oid.0[self.signal.len().min(oid.0.len())..];
            let Some(address) = index.get(self.address_at..self.address_at + 6) else { continue };
            let Ok(bytes) = address.iter().map(|b| u8::try_from(*b)).collect::<Result<Vec<u8>, _>>() else { continue };
            let signal = match value {
                Value::Integer(n) => i32::try_from(*n).ok(),
                _ => None,
            };
            let (hardware_address, Some(signal_dbm)) = (hex(&bytes), signal) else { continue };
            if !stations.iter().any(|s| s.hardware_address == hardware_address) {
                stations.push(Station { hardware_address, signal_dbm });
            }
        }
        stations
    }
}

/// The values a switch answered, by column, each by the index after the column.
#[derive(Debug, Default)]
struct Table(BTreeMap<&'static [u32], BTreeMap<Vec<u32>, Value>>);

impl Table {
    fn add(&mut self, column: &'static [u32], rows: Vec<(Oid, Value)>) {
        let rows = rows.into_iter().map(|(oid, value)| (oid.0[column.len()..].to_vec(), value));
        self.0.entry(column).or_default().extend(rows);
    }

    fn rows(&self, column: &'static [u32]) -> &BTreeMap<Vec<u32>, Value> {
        static NONE: BTreeMap<Vec<u32>, Value> = BTreeMap::new();
        self.0.get(column).unwrap_or(&NONE)
    }

    fn integer(&self, column: &'static [u32], index: &[u32]) -> Option<i64> {
        match self.rows(column).get(index)? {
            Value::Integer(n) => Some(*n),
            Value::Gauge(n) => Some(i64::from(*n)),
            _ => None,
        }
    }

    fn bytes(&self, column: &'static [u32], index: &[u32]) -> Option<&[u8]> {
        match self.rows(column).get(index)? {
            Value::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// The fastest speed `interface` and the far end both advertise, from its first MAU's
    /// auto-negotiation (MAU-MIB); `None` where it tells none, or they share none.
    fn both_can(&self, interface: u32) -> Option<u32> {
        let mau = self.rows(mib::IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS).keys().find(|i| i.first() == Some(&interface))?;
        let speeds = |column| self.bytes(column, mau).map(mib::auto_neg_speeds).unwrap_or_default();
        let partner = speeds(mib::IF_MAU_AUTO_NEG_CAP_RECEIVED_BITS);
        speeds(mib::IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS).into_iter().filter(|s| partner.contains(s)).max()
    }

    fn reading(&self) -> ItemReading {
        let ports = self.ports();
        ItemReading {
            vlans: self.vlans(&ports),
            ports,
            neighbours: self.neighbours(),
            learned: self.learned(),
            stations: Vec::new(),
            uplink: None,
        }
    }

    /// Each of `ports`' VLAN settings: its `dot1qPvid`, and the VLANs whose static egress port list
    /// has it, untagged where their untagged port list has it too. `None` unless the switch answers
    /// both `dot1qPvid` and `dot1qVlanStaticEgressPorts`, which is how it tells it has VLAN settings
    /// to read.
    fn vlans(&self, ports: &[ReadPort]) -> Option<BTreeMap<u32, PortVlans>> {
        let egress = self.rows(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS);
        if egress.is_empty() || self.rows(mib::DOT1Q_PVID).is_empty() {
            return None;
        }
        // A port list's bit for `port`: the first octet's highest bit is port 1.
        let has = |list: Option<&[u8]>, port: u32| {
            let at = usize::try_from(port.checked_sub(1)?).ok()?;
            Some(list?.get(at / 8)? & (0x80 >> (at % 8)) != 0)
        };
        let vlans = ports
            .iter()
            .map(|p| {
                let mut vlans = PortVlans {
                    pvid: self.integer(mib::DOT1Q_PVID, &[p.port]).and_then(|v| u16::try_from(v).ok()),
                    ..PortVlans::default()
                };
                for index in egress.keys() {
                    let Some(vlan) = index.as_slice().first().and_then(|v| u16::try_from(*v).ok()) else { continue };
                    if has(self.bytes(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, index), p.port) != Some(true) {
                        continue;
                    }
                    match has(self.bytes(mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS, index), p.port) {
                        Some(true) => vlans.untagged.insert(vlan),
                        _ => vlans.tagged.insert(vlan),
                    };
                }
                (p.port, vlans)
            })
            .collect();
        Some(vlans)
    }

    /// Whether `interface` is a port a cable plugs into, or a Wi-Fi radio, as its `ifType` says: a
    /// link aggregation group, a VLAN interface, the CPU or the loopback is none (#190). One whose
    /// `ifType` it doesn't tell is taken as a port.
    fn physical(&self, interface: u32) -> bool {
        match self.integer(mib::IF_TYPE, &[interface]) {
            Some(kind) => kind == mib::WIFI || mib::PHYSICAL_ETHERNET.contains(&kind),
            None => true,
        }
    }

    /// Each bridge port with its interface, or each Ethernet and Wi-Fi interface where there is no
    /// bridge port table; only physical ports and radios, so a switch's link aggregation groups,
    /// which many list as bridge ports of their own (a GS1900 as 1000 to 1007), are none (#190).
    fn ports(&self) -> Vec<ReadPort> {
        let bridge: Vec<(u32, u32)> = self
            .rows(mib::DOT1D_BASE_PORT_IF_INDEX)
            .iter()
            .filter_map(|(index, value)| match (index.as_slice(), value) {
                ([port], Value::Integer(interface)) => Some((*port, u32::try_from(*interface).ok()?)),
                _ => None,
            })
            .collect();
        let ports: Vec<(u32, u32)> = match bridge.is_empty() {
            false => bridge,
            true => self
                .rows(mib::IF_TYPE)
                .keys()
                .filter_map(|index| match index.as_slice() {
                    [n] => Some((*n, *n)),
                    _ => None,
                })
                .collect(),
        };
        let ports = ports.into_iter().filter(|(_, interface)| self.physical(*interface));
        ports
            .map(|(port, interface)| {
                let up = self.integer(mib::IF_OPER_STATUS, &[interface]) == Some(mib::UP);
                let speed = self.integer(mib::IF_HIGH_SPEED, &[interface]).and_then(|s| u32::try_from(s).ok());
                ReadPort {
                    port,
                    speed_mbps: speed.filter(|s| up && *s > 0),
                    both_can_mbps: self.both_can(interface),
                    wifi: self.integer(mib::IF_TYPE, &[interface]) == Some(mib::WIFI),
                }
            })
            .collect()
    }

    /// Every `learned` entry of the forwarding table, Q-BRIDGE-MIB's (indexed by the forwarding
    /// database and the address) or else BRIDGE-MIB's (by the address alone), each address once.
    fn learned(&self) -> Vec<Learned> {
        let (port, status) = match self.rows(mib::DOT1Q_TP_FDB_PORT).is_empty() {
            false => (mib::DOT1Q_TP_FDB_PORT, mib::DOT1Q_TP_FDB_STATUS),
            true => (mib::DOT1D_TP_FDB_PORT, mib::DOT1D_TP_FDB_STATUS),
        };
        let mut learned: Vec<Learned> = Vec::new();
        for (index, value) in self.rows(port) {
            let (Value::Integer(on), Some(address)) = (value, index.len().checked_sub(6).map(|at| &index[at..])) else {
                continue;
            };
            let Ok(on) = u32::try_from(*on) else { continue };
            let Ok(bytes) = address.iter().map(|b| u8::try_from(*b)).collect::<Result<Vec<u8>, _>>() else { continue };
            if self.integer(status, index) != Some(mib::LEARNED) {
                continue;
            }
            let hardware_address = hex(&bytes);
            if !learned.iter().any(|l| l.hardware_address == hardware_address) {
                learned.push(Learned { hardware_address, port: on });
            }
        }
        learned
    }

    /// Every row of `lldpRemTable`, indexed by its time mark, the port it was heard on and its own
    /// number.
    fn neighbours(&self) -> Vec<Neighbour> {
        let mut neighbours: Vec<(Vec<u32>, Neighbour)> = self
            .rows(mib::LLDP_REM_CHASSIS_ID)
            .keys()
            .filter_map(|index| {
                let [_, port, _] = index.as_slice() else { return None };
                let chassis = match self.integer(mib::LLDP_REM_CHASSIS_ID_SUBTYPE, index) {
                    Some(mib::CHASSIS_MAC) => self.bytes(mib::LLDP_REM_CHASSIS_ID, index).filter(|b| b.len() == 6),
                    _ => None,
                };
                let far_port = match self.integer(mib::LLDP_REM_PORT_ID_SUBTYPE, index) {
                    // A MAC address or a network address names no port by number.
                    Some(3 | 4) => None,
                    _ => self.bytes(mib::LLDP_REM_PORT_ID, index).and_then(trailing_number),
                };
                let name = self.bytes(mib::LLDP_REM_SYS_NAME, index).map(|b| String::from_utf8_lossy(b).into_owned());
                let neighbour = Neighbour {
                    port: *port,
                    chassis: chassis.map(hex),
                    far_port,
                    name: name.filter(|n| !n.trim().is_empty()),
                };
                Some((index.clone(), neighbour))
            })
            .collect();
        neighbours.sort_by_key(|(index, _)| (index[1], index[2]));
        neighbours.into_iter().map(|(_, n)| n).collect()
    }
}

/// A hardware address, lowercase, as `02:00:00:00:00:21`.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// The number at the end of a port id: `3` of `3`, `gi3`, `Port 3` or `1/0/3`.
fn trailing_number(text: &[u8]) -> Option<u32> {
    let text = String::from_utf8_lossy(text);
    let text = text.trim();
    let digits = text.len() - text.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    text[text.len() - digits..].parse().ok()
}

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, time::Duration};

    use tokio::net::UdpSocket;
    use wrenway_snmp::{Agent, Kind, Neighbour as Heard, Port, Vlans};

    use super::*;

    const HALL: [u8; 6] = [2, 0, 0, 0, 0, 0x21];
    const DESK: [u8; 6] = [2, 0, 0, 0, 0, 0x22];
    const TABLET: [u8; 6] = [2, 0, 0, 0, 0, 0x01];
    const APPLIANCE: [u8; 6] = [2, 0, 0, 0, 0, 0xfe];

    /// A client of `agent`, answering on a free port of 127.0.0.1.
    async fn serving(agent: Agent) -> Client {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = socket.local_addr().unwrap();
        tokio::spawn(agent.serve(socket));
        Client::connect(at, wrenway_snmp::PUBLIC, Duration::from_secs(2)).await.unwrap()
    }

    fn port(speed: Option<u32>, learned: &[[u8; 6]], neighbour: Option<Heard>) -> Port {
        Port { speed_mbps: speed, learned: learned.to_vec(), neighbour, ..Port::default() }
    }

    fn vlans(pvid: u16, tagged: &[u16], untagged: &[u16]) -> Option<Vlans> {
        Some(Vlans { pvid, tagged: tagged.to_vec(), untagged: untagged.to_vec() })
    }

    #[tokio::test]
    async fn a_switch_that_tells_its_vlan_settings_reads_with_each_ports_pvid_and_vlans() {
        // The hall switch with nine ports, so its port lists take two octets: its port 9 a trunk (the
        // LAN untagged, VLANs 10 and 20 tagged); port 1 put on VLAN 20 by hand; the rest as it came.
        let mut ports: Vec<Port> = (1..=9).map(|_| Port { vlans: Some(Vlans::default()), ..Port::default() }).collect();
        ports[8].vlans = vlans(1, &[10, 20], &[1]);
        ports[0].vlans = vlans(20, &[], &[20]);
        let client = serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-9", &ports)).await;

        let reading = read(&client).await.unwrap();

        let vlans = reading.vlans.expect("it tells them");
        let set = |pvid: u16, tagged: &[u16], untagged: &[u16]| PortVlans {
            pvid: Some(pvid),
            tagged: tagged.iter().copied().collect(),
            untagged: untagged.iter().copied().collect(),
        };
        assert_eq!(vlans[&9], set(1, &[10, 20], &[1]), "the trunk, in the second octet");
        assert_eq!(vlans[&1], set(20, &[], &[20]));
        assert_eq!(vlans[&2], set(1, &[], &[1]));
        assert_eq!(vlans.len(), 9);
    }

    #[tokio::test]
    async fn a_switch_that_doesnt_tell_its_vlan_settings_has_none_to_check() {
        let client =
            serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-4", &[port(None, &[], None)])).await;

        assert_eq!(read(&client).await.unwrap().vlans, None);
    }

    #[tokio::test]
    async fn the_simulators_switch_reads_as_its_ports_speeds_neighbours_and_learned_addresses() {
        // The hall switch, as the hardware simulator answers for it: the appliance on port 1, its
        // uplink; the desk switch on port 2, heard by LLDP; the tablet on port 3; nothing on port 4.
        let desk = Heard { chassis: DESK, port: 1, name: "desk-switch".into() };
        let ports = [
            port(Some(1000), &[APPLIANCE], None),
            port(Some(100), &[DESK], Some(desk)),
            port(Some(1000), &[TABLET], None),
            port(None, &[], None),
        ];
        let client = serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-4", &ports)).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(
            reading.ports,
            vec![
                ReadPort { port: 1, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
                ReadPort { port: 2, speed_mbps: Some(100), both_can_mbps: None, wifi: false },
                ReadPort { port: 3, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
                ReadPort { port: 4, speed_mbps: None, both_can_mbps: None, wifi: false },
            ]
        );
        assert_eq!(
            reading.neighbours,
            vec![Neighbour {
                port: 2,
                chassis: Some("02:00:00:00:00:22".into()),
                far_port: Some(1),
                name: Some("desk-switch".into()),
            }]
        );
        let mut learned: Vec<(String, u32)> =
            reading.learned.into_iter().map(|l| (l.hardware_address, l.port)).collect();
        learned.sort();
        assert_eq!(
            learned,
            [("02:00:00:00:00:01".into(), 3), ("02:00:00:00:00:22".into(), 2), ("02:00:00:00:00:fe".into(), 1)],
            "learned entries only: not its own address"
        );
    }

    #[tokio::test]
    async fn a_switch_that_answers_mau_mib_tells_the_fastest_speed_it_and_the_far_end_both_advertise() {
        // The hall switch: the desk switch on port 2 at 100 Mbit/s, although both advertise up to 1
        // Gbit/s; the tablet on port 3, whose NIC advertises up to 100 Mbit/s; port 1 tells nothing of
        // what it advertises, and port 4 heard nothing from a far end.
        let advertising = |speed, can: &[u32], partner: &[u32]| Port {
            advertised_mbps: can.into(),
            partner_mbps: partner.into(),
            ..port(Some(speed), &[], None)
        };
        let ports = [
            port(Some(1000), &[APPLIANCE], None),
            advertising(100, &[10, 100, 1000], &[10, 100, 1000]),
            advertising(100, &[10, 100, 1000], &[10, 100]),
            advertising(1000, &[10, 100, 1000], &[]),
        ];
        let client = serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-4", &ports)).await;

        let reading = read(&client).await.unwrap();

        let both_can: Vec<Option<u32>> = reading.ports.iter().map(|p| p.both_can_mbps).collect();
        assert_eq!(both_can, [None, Some(1000), Some(100), None]);
    }

    #[tokio::test]
    async fn an_access_points_radio_is_a_port_of_its_own() {
        let ports = [port(Some(1000), &[APPLIANCE], None), Port { wifi: true, ..port(Some(866), &[TABLET], None) }];
        let client = serving(Agent::wired(Kind::AccessPoint, DESK, "attic-ap", "Example AP-2", &ports)).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(reading.ports[1], ReadPort { port: 2, speed_mbps: Some(866), both_can_mbps: None, wifi: true });
        assert!(reading.learned.contains(&Learned { hardware_address: "02:00:00:00:00:01".into(), port: 2 }));
        assert_eq!(reading.stations, vec![], "it lists no Wi-Fi clients of its own");
    }

    #[tokio::test]
    async fn an_access_point_that_lists_its_wifi_clients_as_routeros_does_reads_with_their_signal() {
        // The attic access point, a RouterOS one: the tablet close by on its radio, the phone far off.
        const PHONE: [u8; 6] = [2, 0, 0, 0, 0, 0x05];
        let radio =
            Port { wifi: true, stations: vec![(TABLET, -48), (PHONE, -77)], ..port(Some(866), &[TABLET, PHONE], None) };
        let ports = [port(Some(1000), &[APPLIANCE], None), radio];
        let client = serving(Agent::wired(Kind::AccessPoint, DESK, "attic-ap", "Example AP-2", &ports)).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(
            reading.stations,
            vec![
                Station { hardware_address: "02:00:00:00:00:01".into(), signal_dbm: -48 },
                Station { hardware_address: "02:00:00:00:00:05".into(), signal_dbm: -77 },
            ]
        );
    }

    #[tokio::test]
    async fn routeros_7s_wifi_package_lists_its_clients_in_a_table_of_its_own() {
        let phone: Vec<u32> = [2, 0, 0, 0, 0, 5].into();
        let agent = Agent::new([
            (Oid::new(mib::IF_TYPE).child(&[1]), Value::Integer(mib::ETHERNET)),
            (Oid::new(mib::IF_TYPE).child(&[2]), Value::Integer(mib::WIFI)),
            (Oid::new(mib::MTXR_WIFI_REGISTRATION_SIGNAL).child(&[&phone[..], &[2]].concat()), Value::Integer(-61)),
        ]);
        let client = serving(agent).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(reading.stations, vec![Station { hardware_address: "02:00:00:00:00:05".into(), signal_dbm: -61 }]);
    }

    #[tokio::test]
    async fn a_switch_is_never_asked_for_wifi_clients() {
        // A switch with no radio that answers a registration table all the same.
        let tablet: Vec<u32> = TABLET.iter().map(|b| u32::from(*b)).collect();
        let agent = Agent::new([
            (Oid::new(mib::IF_TYPE).child(&[1]), Value::Integer(mib::ETHERNET)),
            (Oid::new(mib::MTXR_WL_RTAB_STRENGTH).child(&[&tablet[..], &[1]].concat()), Value::Integer(-40)),
        ]);
        let client = serving(agent).await;

        assert_eq!(read(&client).await.unwrap().stations, vec![]);
    }

    #[tokio::test]
    async fn a_switch_without_q_bridge_mib_or_a_bridge_port_table_reads_from_bridge_mib_and_its_interfaces() {
        // An older switch: BRIDGE-MIB's forwarding table, indexed by the address alone, and no bridge
        // port table, so its interfaces are its ports; its LLDP names ports by name.
        let row = |column: &[u32], index: &[u32]| Oid::new(column).child(index);
        let tablet: Vec<u32> = TABLET.iter().map(|b| u32::from(*b)).collect();
        let own: Vec<u32> = HALL.iter().map(|b| u32::from(*b)).collect();
        let agent = Agent::new([
            (row(mib::IF_TYPE, &[1]), Value::Integer(mib::ETHERNET)),
            (row(mib::IF_TYPE, &[2]), Value::Integer(mib::ETHERNET)),
            (row(mib::IF_TYPE, &[24]), Value::Integer(24)),
            (row(mib::IF_OPER_STATUS, &[1]), Value::Integer(mib::UP)),
            (row(mib::IF_OPER_STATUS, &[2]), Value::Integer(mib::DOWN)),
            (row(mib::IF_HIGH_SPEED, &[1]), Value::Gauge(1000)),
            (row(mib::IF_HIGH_SPEED, &[2]), Value::Gauge(1000)),
            (row(mib::DOT1D_TP_FDB_PORT, &tablet), Value::Integer(1)),
            (row(mib::DOT1D_TP_FDB_STATUS, &tablet), Value::Integer(mib::LEARNED)),
            (row(mib::DOT1D_TP_FDB_PORT, &own), Value::Integer(0)),
            (row(mib::DOT1D_TP_FDB_STATUS, &own), Value::Integer(mib::SELF)),
            (row(mib::LLDP_REM_CHASSIS_ID_SUBTYPE, &[7, 1, 3]), Value::Integer(mib::CHASSIS_MAC)),
            (row(mib::LLDP_REM_CHASSIS_ID, &[7, 1, 3]), Value::Bytes(DESK.to_vec())),
            (row(mib::LLDP_REM_PORT_ID_SUBTYPE, &[7, 1, 3]), Value::Integer(5)),
            (row(mib::LLDP_REM_PORT_ID, &[7, 1, 3]), Value::text("gi8")),
        ]);
        let client = serving(agent).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(
            reading.ports,
            vec![
                ReadPort { port: 1, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
                ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: false },
            ],
            "a port whose link is down runs at no speed, whatever it says"
        );
        assert_eq!(reading.learned, vec![Learned { hardware_address: "02:00:00:00:00:01".into(), port: 1 }]);
        assert_eq!(reading.neighbours[0].far_port, Some(8));
        assert_eq!(reading.neighbours[0].name, None);
    }

    #[tokio::test]
    async fn a_switchs_link_aggregation_groups_are_no_ports() {
        // As a GS1900-class switch answered on the box (#190): ten Gigabit Ethernet ports, interfaces
        // 1 to 10, each a bridge port of the same number; and eight link aggregation groups,
        // interfaces 1000 to 1007, bridge ports too, not present, with no hardware address.
        let row = |column: &[u32], index: u32| Oid::new(column).child(&[index]);
        let mut values = Vec::new();
        for n in 1..=10 {
            values.push((row(mib::IF_TYPE, n), Value::Integer(mib::ETHERNET)));
            values.push((row(mib::IF_PHYS_ADDRESS, n), Value::Bytes(vec![2, 0, 0, 0, 0, 0x30 + n as u8])));
            values.push((row(mib::IF_OPER_STATUS, n), Value::Integer(if n == 10 { mib::UP } else { mib::DOWN })));
            values.push((row(mib::IF_HIGH_SPEED, n), Value::Gauge(1000)));
            values.push((row(mib::DOT1D_BASE_PORT_IF_INDEX, n), Value::Integer(i64::from(n))));
        }
        for n in 1000..=1007 {
            values.push((row(mib::IF_TYPE, n), Value::Integer(mib::LAG)));
            values.push((row(mib::IF_PHYS_ADDRESS, n), Value::Bytes(vec![0; 6])));
            // notPresent.
            values.push((row(mib::IF_OPER_STATUS, n), Value::Integer(6)));
            values.push((row(mib::IF_HIGH_SPEED, n), Value::Gauge(0)));
            values.push((row(mib::DOT1D_BASE_PORT_IF_INDEX, n), Value::Integer(i64::from(n))));
        }
        let client = serving(Agent::new(values)).await;

        let reading = read(&client).await.unwrap();

        let ports: Vec<u32> = reading.ports.iter().map(|p| p.port).collect();
        assert_eq!(ports, (1..=10).collect::<Vec<_>>(), "its physical ports only");
        assert_eq!(reading.ports[9].speed_mbps, Some(1000));
    }

    #[tokio::test]
    async fn without_a_bridge_port_table_a_vlan_interface_the_cpu_and_a_link_aggregation_group_are_no_ports() {
        let agent = Agent::new([
            (Oid::new(mib::IF_TYPE).child(&[1]), Value::Integer(mib::ETHERNET)),
            // gigabitEthernet, as some older switches answer.
            (Oid::new(mib::IF_TYPE).child(&[2]), Value::Integer(117)),
            (Oid::new(mib::IF_TYPE).child(&[3]), Value::Integer(mib::LAG)),
            // l3ipvlan, propVirtual (the CPU), softwareLoopback.
            (Oid::new(mib::IF_TYPE).child(&[4]), Value::Integer(136)),
            (Oid::new(mib::IF_TYPE).child(&[5]), Value::Integer(53)),
            (Oid::new(mib::IF_TYPE).child(&[6]), Value::Integer(24)),
        ]);
        let client = serving(agent).await;

        let ports: Vec<u32> = read(&client).await.unwrap().ports.iter().map(|p| p.port).collect();

        assert_eq!(ports, [1, 2]);
    }

    #[tokio::test]
    async fn nothing_answering_is_no_reading() {
        let free = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap().local_addr().unwrap();
        let client = Client::connect(free, wrenway_snmp::PUBLIC, Duration::from_millis(200)).await.unwrap();

        assert_eq!(read(&client).await, None);
    }

    #[test]
    fn a_port_id_names_a_port_by_the_number_at_its_end() {
        let number = |text: &str| trailing_number(text.as_bytes());
        assert_eq!(
            (number("3"), number("gi3"), number("Port 12"), number("1/0/3")),
            (Some(3), Some(3), Some(12), Some(3))
        );
        assert_eq!((number("uplink"), number("")), (None, None));
    }
}
