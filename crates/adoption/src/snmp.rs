//! Shared SNMP helpers for adoption drivers (and for the core's fallback reads of driverless
//! Reported switches and access points).
//!
//! Nothing in `wrenway-core` assumes SNMP for an adopted model: SNMP drivers call these helpers
//! themselves, while non-SNMP drivers (OpenWrt ubus, SSH-CLI access points, etc.) never touch them.

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use wrenway_snmp::{Answer, Client, Error, Oid, PUBLIC, Value, mib};

use crate::{
    Credentials, DriverCheckFailure, DriverCheckReason, Factory, FactorySigns, ReadAuth, Survey,
    reading::{ItemReading, Learned, Neighbour, Octets, Poe, PoePower, PortVlans, PortsReading, ReadPort, Station},
};

/// The most rows of one SNMP table read from one device.
const MOST_ROWS: usize = 4096;
/// The most rows of the interface table read during identity checks.
const MOST_INTERFACES: usize = 64;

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

/// Walks several columns together by bundling one `GETNEXT` per active column into each PDU,
/// falling back to walking each column on its own if the agent refuses a multi-OID `GETNEXT`.
/// Returns `None` when `require_first` is true and the agent doesn't answer the first column.
async fn walk_columns(
    client: &Client,
    columns: &[&'static [u32]],
    require_first: bool,
) -> Option<Vec<(&'static [u32], Vec<(Oid, Value)>)>> {
    let mut active: Vec<(usize, Oid, Oid)> = columns
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let root = Oid::new(col);
            (i, root.clone(), root)
        })
        .collect();
    let mut rows: Vec<Vec<(Oid, Value)>> = vec![Vec::new(); columns.len()];
    let mut first = true;
    while !active.is_empty() {
        let asked: Vec<Oid> = active.iter().map(|(_, _, at)| at.clone()).collect();
        let answers = match client.get_next(&asked).await {
            Ok(answers) => answers,
            Err(Error::Status(_)) if active.len() > 1 => {
                for (i, root, _) in active {
                    match client.walk(&root, MOST_ROWS).await {
                        Ok(found) => rows[i] = found,
                        Err(_) if require_first && first && i == 0 => return None,
                        Err(_) => {}
                    }
                }
                break;
            }
            Err(_) if require_first && first => return None,
            Err(_) => break,
        };
        first = false;
        let mut next_active = Vec::with_capacity(active.len());
        for ((i, root, at), answer) in active.into_iter().zip(answers) {
            if let Answer::Value(name, value) = answer
                && root.contains(&name)
                && name > at
            {
                rows[i].push((name.clone(), value));
                if rows[i].len() < MOST_ROWS {
                    next_active.push((i, root, name));
                }
            }
        }
        active = next_active;
    }
    Some(columns.iter().copied().zip(rows).collect())
}

/// The interface table's columns read first, together: what each port is, its link and speed, which
/// interface each bridge port is, and its byte counters (#340), both sizes, since which an agent
/// serves is only told by asking. Read at the start of every reading, so the counters are read at
/// the same moment of each.
const PORT_COLUMNS: &[&[u32]] = &[
    mib::IF_TYPE,
    mib::IF_OPER_STATUS,
    mib::IF_HIGH_SPEED,
    mib::DOT1D_BASE_PORT_IF_INDEX,
    mib::IF_HC_IN_OCTETS,
    mib::IF_HC_OUT_OCTETS,
    mib::IF_IN_OCTETS,
    mib::IF_OUT_OCTETS,
];

/// POWER-ETHERNET-MIB's port table's columns read (#237).
const POE_COLUMNS: &[&[u32]] =
    &[mib::PETH_PSE_PORT_ADMIN_ENABLE, mib::PETH_PSE_PORT_DETECTION_STATUS, mib::PETH_PSE_PORT_POWER_CLASSIFICATIONS];

/// Reads `table`'s ports and their counters into it, and gives when the walk began, which the
/// counters' rate goes by; `None` when the agent doesn't answer.
async fn read_ports_into(client: &Client, table: &mut Table) -> Option<tokio::time::Instant> {
    let began = tokio::time::Instant::now();
    for (column, rows) in walk_columns(client, PORT_COLUMNS, true).await? {
        table.add(column, rows);
    }
    Some(began)
}

/// Reads POWER-ETHERNET-MIB's port table into `table`, where the agent serves it.
async fn read_poe_into(client: &Client, table: &mut Table) {
    if let Some(poe) = walk_columns(client, POE_COLUMNS, false).await
        && poe.first().is_some_and(|(_, rows)| !rows.is_empty())
    {
        for (column, rows) in poe {
            table.add(column, rows);
        }
    }
}

/// Reads only each port's link, PoE and byte counters over `client` (#340): what a page watching a
/// switch sees change every few seconds, and nothing else.
pub async fn read_ports(client: &Client) -> Option<PortsReading> {
    let mut table = Table::default();
    let octets_at = read_ports_into(client, &mut table).await?;
    read_poe_into(client, &mut table).await;
    let mut ports = table.ports();
    for port in &mut ports {
        port.both_can_mbps = None;
    }
    let octets = table.octets(&ports);
    Some(PortsReading { ports, poe: table.poe(), octets, octets_at: Some(octets_at) })
}

/// Reads ports, PoE and counters at `at:port` with the router's own community alone (#340), as
/// [`read_own`] reads the rest: `None` where it doesn't answer, or no community was given.
pub async fn read_ports_own(at: Ipv4Addr, port: u16, wait: Duration, creds: &Credentials) -> Option<PortsReading> {
    let own = creds.snmp_community.as_deref().filter(|_| creds.trusted && !creds.at_factory)?;
    let client = Client::connect(SocketAddr::from((at, port)), own, wait).await.ok()?;
    read_ports(&client).await
}

/// Reads ports, PoE and counters at `at:port` with the communities [`read`] reads the rest with
/// (#340): the router's own first when trusted, then `public`.
pub async fn read_ports_with(at: Ipv4Addr, port: u16, wait: Duration, creds: &Credentials) -> Option<PortsReading> {
    if creds.trusted
        && let Some(own) = creds.snmp_community.as_deref()
        && let Ok(client) = Client::connect(SocketAddr::from((at, port)), own, wait).await
        && let Some(reading) = read_ports(&client).await
    {
        return Some(reading);
    }
    let client = Client::connect(SocketAddr::from((at, port)), PUBLIC, wait).await.ok()?;
    read_ports(&client).await
}

/// Reads wiring, ports, VLANs, neighbours, forwarding table and Wi-Fi stations over `client`.
pub async fn read_wiring(client: &Client) -> Option<ItemReading> {
    let mut table = Table::default();
    let octets_at = read_ports_into(client, &mut table).await?;
    for group in [
        &[
            mib::DOT1Q_TP_FDB_PORT,
            mib::DOT1Q_TP_FDB_STATUS,
            mib::LLDP_REM_CHASSIS_ID_SUBTYPE,
            mib::LLDP_REM_CHASSIS_ID,
            mib::LLDP_REM_PORT_ID_SUBTYPE,
            mib::LLDP_REM_PORT_ID,
            mib::LLDP_REM_SYS_NAME,
            mib::IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS,
            mib::IF_MAU_AUTO_NEG_CAP_RECEIVED_BITS,
        ][..],
        &[mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS, mib::DOT1Q_PVID][..],
    ] {
        if let Some(found) = walk_columns(client, group, false).await {
            for (column, rows) in found {
                table.add(column, rows);
            }
        }
    }
    read_poe_into(client, &mut table).await;
    if table.rows(mib::DOT1Q_TP_FDB_PORT).is_empty()
        && let Some(fdb) = walk_columns(client, &[mib::DOT1D_TP_FDB_PORT, mib::DOT1D_TP_FDB_STATUS], false).await
    {
        for (column, rows) in fdb {
            table.add(column, rows);
        }
    }
    let mut reading = ItemReading { octets_at: Some(octets_at), ..table.reading() };
    if reading.ports.iter().any(|p| p.wifi) {
        for stations in STATION_TABLES {
            reading.stations =
                stations.read(&client.walk(&Oid::new(stations.signal), MOST_ROWS).await.unwrap_or_default());
            if !reading.stations.is_empty() {
                break;
            }
        }
    }
    Some(reading)
}

/// Reads wiring from `at:port` using `creds`: tries the router's own community first when trusted,
/// then `public`.
pub async fn read(at: Ipv4Addr, port: u16, wait: Duration, creds: &Credentials) -> (Option<ItemReading>, ReadAuth) {
    if creds.trusted
        && let Some(own) = creds.snmp_community.as_deref()
        && let Ok(client) = Client::connect(SocketAddr::from((at, port)), own, wait).await
        && let Some(reading) = read_wiring(&client).await
    {
        return (Some(reading), ReadAuth::Own);
    }
    if let Ok(client) = Client::connect(SocketAddr::from((at, port)), PUBLIC, wait).await
        && let Some(reading) = read_wiring(&client).await
    {
        return (Some(reading), ReadAuth::Factory);
    }
    (None, ReadAuth::NoAnswer(format!("nothing answers SNMP at {at}")))
}

/// Reads wiring from `at:port` using only the router's own community `own`.
pub async fn read_own(at: Ipv4Addr, port: u16, wait: Duration, own: &str) -> Option<ItemReading> {
    let client = Client::connect(SocketAddr::from((at, port)), own, wait).await.ok()?;
    read_wiring(&client).await
}

/// The text at `oid`, such as a vendor's own object with the firmware's version, read at `at:port`
/// with `community`: `None` where it gives none.
pub async fn text(at: Ipv4Addr, port: u16, wait: Duration, community: &str, oid: &[u32]) -> Option<String> {
    let client = Client::connect(SocketAddr::from((at, port)), community, wait).await.ok()?;
    match client.get(&[Oid::new(oid)]).await.ok()?.into_iter().next()? {
        Answer::Value(_, Value::Bytes(text)) => {
            Some(String::from_utf8_lossy(&text).trim().to_string()).filter(|t| !t.is_empty())
        }
        _ => None,
    }
}

/// Whether `at:port` answers SNMP with `community`.
pub async fn answers(at: Ipv4Addr, port: u16, wait: Duration, community: &str) -> bool {
    let Ok(client) = Client::connect(SocketAddr::from((at, port)), community, wait).await else {
        return false;
    };
    client.get(&[Oid::new(mib::SYS_DESCR), Oid::new(mib::SYS_NAME), Oid::new(mib::SYS_SERVICES)]).await.is_ok()
}

/// Whether `community` may write `sysLocation` as it is at `at:port` (changing nothing).
pub async fn writes(at: Ipv4Addr, port: u16, wait: Duration, community: &str) -> Option<bool> {
    let client = Client::connect(SocketAddr::from((at, port)), community, wait).await.ok()?;
    let location = Oid::new(mib::SYS_LOCATION);
    let Ok(answers) = client.get(std::slice::from_ref(&location)).await else { return None };
    let value = match answers.into_iter().next()? {
        Answer::Value(_, value) => value,
        Answer::Missing => return None,
    };
    match client.set(&[(location, value)]).await {
        Ok(_) => Some(true),
        Err(Error::Status(_)) | Err(Error::NoAnswer) => Some(false),
        Err(e) => {
            tracing::warn!("whether SNMP at {at} may write couldn't be told: {e}");
            None
        }
    }
}

/// Checks an SNMP-monitored device at `at:port`: passes only when the router's own community
/// answers (as this device), cannot write, and `public` is off.
pub async fn check(at: Ipv4Addr, port: u16, wait: Duration, creds: &Credentials) -> Result<(), DriverCheckFailure> {
    let own = creds.snmp_community.as_deref();
    let own_read = async {
        let own = own?;
        let client = Client::connect(SocketAddr::from((at, port)), own, wait).await.ok()?;
        let _ =
            client.get(&[Oid::new(mib::SYS_DESCR), Oid::new(mib::SYS_NAME), Oid::new(mib::SYS_SERVICES)]).await.ok()?;
        Some(lists_hardware_address(&client, &creds.hardware_address).await)
    };
    let public_read = answers(at, port, wait, PUBLIC);
    let (own_listed, public) = tokio::join!(own_read, public_read);
    let own_writes = match (own_listed, own) {
        (Some(_), Some(own)) => writes(at, port, wait, own).await,
        _ => None,
    };
    let public_writes = if public { writes(at, port, wait, PUBLIC).await } else { None };

    let fail = |reason, why: String| Err(DriverCheckFailure { reason, why });
    let public_writes_text = if public_writes == Some(true) { ", which can change its settings" } else { "" };
    let own_writes = own_writes == Some(true);
    match own_listed {
        None if !public => fail(DriverCheckReason::NoAnswer, format!("Nothing answers SNMP at {at}.")),
        None => fail(
            DriverCheckReason::Public,
            format!(
                "It answers the SNMP community public{public_writes_text}, not the router's. Set the router's community, read-only, as the steps say, and turn public off."
            ),
        ),
        Some(false) if creds.held_by_another => {
            fail(DriverCheckReason::SomethingElse, format!("Something else answers SNMP at {at}."))
        }
        Some(_) if public => {
            let too =
                if own_writes { " The router's community can change its settings too: make it read-only." } else { "" };
            fail(
                DriverCheckReason::Public,
                format!("It still answers the SNMP community public{public_writes_text}. Turn public off.{too}"),
            )
        }
        Some(_) if own_writes => fail(
            DriverCheckReason::Writes,
            "The router's SNMP community can change its settings. Make it read-only.".into(),
        ),
        Some(_) => Ok(()),
    }
}

/// Surveys an SNMP switch at `at:port` with `public` to read its firmware and verify factory signs.
pub async fn survey_factory(
    at: Ipv4Addr,
    port: u16,
    wait: Duration,
    factory: &Factory,
    firmware_oid: Option<&[u32]>,
) -> Option<Survey> {
    let client = Client::connect(SocketAddr::from((at, port)), PUBLIC, wait).await.ok()?;
    let mut asked = vec![Oid::new(mib::SYS_NAME), Oid::new(mib::SYS_LOCATION), Oid::new(mib::SYS_CONTACT)];
    if let Some(oid) = firmware_oid {
        asked.push(Oid::new(oid));
    }
    let answers = client.get(&asked).await.ok()?;
    let text = |n: usize| match answers.get(n) {
        Some(Answer::Value(_, Value::Bytes(b))) => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    };
    let mut signs = FactorySigns { name: text(0), location: text(1), contact: text(2), ..FactorySigns::default() };
    let firmware = firmware_oid.and_then(|_| text(3));
    signs.communities = client
        .walk(&Oid::new(mib::SNMP_COMMUNITY_NAME), MOST_ROWS)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, v)| match v {
            Value::Bytes(b) => Some(String::from_utf8_lossy(&b).into_owned()),
            _ => None,
        })
        .collect();
    signs.vlans = client
        .walk(&Oid::new(mib::DOT1Q_VLAN_STATIC_ROW_STATUS), MOST_ROWS)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(oid, _)| oid.0.last().and_then(|v| u16::try_from(*v).ok()))
        .collect();
    signs.pvids = client
        .walk(&Oid::new(mib::DOT1Q_PVID), MOST_ROWS)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(_, v)| number(&v).and_then(|n| u16::try_from(n).ok()))
        .collect();
    // Only write `sysLocation` back as it is when every other factory sign already matches.
    let others_fresh = FactorySigns { public_writes: Some(true), ..signs.clone() }.fresh(factory).is_ok();
    if others_fresh && let Some(location) = &signs.location {
        signs.public_writes = match client.set(&[(Oid::new(mib::SYS_LOCATION), Value::text(location))]).await {
            Ok(_) => Some(true),
            Err(Error::Status(_)) => Some(false),
            Err(_) => None,
        };
    }
    Some(Survey { firmware, deferred: false, fresh: signs.fresh(factory) })
}

async fn lists_hardware_address(client: &Client, expected: &str) -> bool {
    let addresses = Oid::new(mib::IF_PHYS_ADDRESS);
    let mut at = [addresses.clone()];
    for _ in 0..MOST_INTERFACES {
        let Ok(answers) = client.get_next(&at).await else { break };
        let Answer::Value(oid, Value::Bytes(bytes)) = &answers[0] else { break };
        if !addresses.contains(oid) {
            break;
        }
        if bytes.len() == 6 && bytes.iter().any(|b| *b != 0) && hex(bytes).eq_ignore_ascii_case(expected) {
            return true;
        }
        at = [oid.clone()];
    }
    false
}

fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Integer(n) => Some(*n),
        Value::Gauge(n) => Some(i64::from(*n)),
        _ => None,
    }
}

impl StationTable {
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
        number(self.rows(column).get(index)?)
    }

    fn bytes(&self, column: &'static [u32], index: &[u32]) -> Option<&[u8]> {
        match self.rows(column).get(index)? {
            Value::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    fn both_can(&self, interface: u32) -> Option<u32> {
        let mau = self.rows(mib::IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS).keys().find(|i| i.first() == Some(&interface))?;
        let speeds = |column| self.bytes(column, mau).map(mib::auto_neg_speeds).unwrap_or_default();
        let partner = speeds(mib::IF_MAU_AUTO_NEG_CAP_RECEIVED_BITS);
        speeds(mib::IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS).into_iter().filter(|s| partner.contains(s)).max()
    }

    fn reading(&self) -> ItemReading {
        let ports = self.ports();
        let octets = self.octets(&ports);
        ItemReading {
            firmware: None,
            vlans: self.vlans(&ports),
            ports,
            neighbours: self.neighbours(),
            learned: self.learned(),
            forwarding_table: true,
            stations: Vec::new(),
            wifi_by_group: false,
            uplink: None,
            guard: Default::default(),
            poe: self.poe(),
            octets,
            octets_at: None,
        }
    }

    /// Each of `ports`' byte counters (#340), by its interface: the 64-bit ones where the agent
    /// serves them, else the 32-bit ones, which wrap; none for a port it tells neither of.
    fn octets(&self, ports: &[ReadPort]) -> BTreeMap<u32, Octets> {
        let counter = |column: &'static [u32], interface: u32| match self.rows(column).get(&[interface][..])? {
            Value::Counter64(n) => Some(*n),
            Value::Counter32(n) => Some(u64::from(*n)),
            _ => None,
        };
        ports
            .iter()
            .filter_map(|p| {
                let interface = self.interface_of(p.port);
                let high = counter(mib::IF_HC_IN_OCTETS, interface).zip(counter(mib::IF_HC_OUT_OCTETS, interface));
                let (received, sent, wraps) = match high {
                    Some((received, sent)) => (received, sent, false),
                    None => {
                        let (received, sent) =
                            counter(mib::IF_IN_OCTETS, interface).zip(counter(mib::IF_OUT_OCTETS, interface))?;
                        (received, sent, true)
                    }
                };
                Some((p.port, Octets { received, sent, wraps }))
            })
            .collect()
    }

    /// The interface (`ifIndex`) bridge port `port` is, by `dot1dBasePortIfIndex`; the same number
    /// where it has no bridge port table.
    fn interface_of(&self, port: u32) -> u32 {
        match self.rows(mib::DOT1D_BASE_PORT_IF_INDEX).get(&[port][..]) {
            Some(Value::Integer(interface)) => u32::try_from(*interface).unwrap_or(port),
            _ => port,
        }
    }

    /// Each port's PoE (#237), from POWER-ETHERNET-MIB's `pethPsePortTable`, indexed by the PSE group
    /// and the port in it. Which port of the switch that is the MIB doesn't say: with one group, as a
    /// small switch has, its index is the port's number (on every GS1900, as the bench walk showed).
    /// With several, none is told.
    fn poe(&self) -> BTreeMap<u32, Poe> {
        let admin = self.rows(mib::PETH_PSE_PORT_ADMIN_ENABLE);
        let groups: std::collections::BTreeSet<u32> = admin.keys().filter_map(|i| i.first().copied()).collect();
        if groups.len() != 1 {
            return BTreeMap::new();
        }
        admin
            .iter()
            .filter_map(|(index, value)| {
                let [_, port] = index.as_slice() else { return None };
                let on = number(value)? == mib::TRUE;
                let power = match self.integer(mib::PETH_PSE_PORT_DETECTION_STATUS, index) {
                    Some(mib::PETH_DELIVERING_POWER) => PoePower::Delivering,
                    Some(mib::PETH_SEARCHING) => PoePower::Searching,
                    Some(mib::PETH_DISABLED) => PoePower::Off,
                    Some(_) => PoePower::Fault,
                    None if on => PoePower::Searching,
                    None => PoePower::Off,
                };
                // class0 (1) to class4 (5), told only while it powers a device.
                let class = self
                    .integer(mib::PETH_PSE_PORT_POWER_CLASSIFICATIONS, index)
                    .and_then(|c| u8::try_from(c - 1).ok())
                    .filter(|c| *c <= 4 && power == PoePower::Delivering);
                Some((*port, Poe { on, power, class }))
            })
            .collect()
    }

    fn vlans(&self, ports: &[ReadPort]) -> Option<BTreeMap<u32, PortVlans>> {
        let egress = self.rows(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS);
        if egress.is_empty() || self.rows(mib::DOT1Q_PVID).is_empty() {
            return None;
        }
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
                    let Some(vlan) = index.first().and_then(|v| u16::try_from(*v).ok()) else { continue };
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

    fn physical(&self, interface: u32) -> bool {
        match self.integer(mib::IF_TYPE, &[interface]) {
            Some(kind) => kind == mib::WIFI || mib::PHYSICAL_ETHERNET.contains(&kind),
            None => true,
        }
    }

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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// The number at the end of a port id: `3` of `3`, `gi3`, `Port 3` or `1/0/3`.
pub fn trailing_number(text: &[u8]) -> Option<u32> {
    let text = String::from_utf8_lossy(text);
    let text = text.trim();
    let digits = text.len() - text.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    text[text.len() - digits..].parse().ok()
}
