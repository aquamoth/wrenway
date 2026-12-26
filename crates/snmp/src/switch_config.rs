//! A switch's configuration that SNMP writes change, as an agent holds it (feature `agent`): its
//! static VLANs (Q-BRIDGE-MIB's `dot1qVlanStaticTable`), each port's PVID (`dot1qPvid`) and whether
//! each port is turned on (IF-MIB's `ifAdminStatus`). An [`crate::Agent`] given one answers those
//! values from it and takes writes to them, with the quirks a real switch's agent has ([`Quirks`]):
//! the GS1900's, as found on the bench (`research/gs1900-adoption`, section 2), unless told
//! otherwise.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use rasn_snmp::v2::Pdu;
use tokio::time::Instant;

use crate::{Oid, Value, mib};

/// A switch's configuration that SNMP writes change. Clone it to keep it, as a switch saves its
/// running configuration, and give it back to restore it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchConfig {
    /// Its static VLANs, by id.
    pub vlans: BTreeMap<u16, StaticVlan>,
    /// Each bridge port's PVID, by the bridge port's number: every port it has.
    pub pvids: BTreeMap<u32, u16>,
    /// The ports turned off (`ifAdminStatus` down), by number.
    pub down: BTreeSet<u32>,
    /// How many octets each of its port lists has: 128 on a GS1900, whatever its size.
    pub octets: usize,
}

/// A static VLAN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticVlan {
    pub name: String,
    /// The ports that send it (`dot1qVlanStaticEgressPorts`), a port list of `octets` octets.
    pub egress: Vec<u8>,
    /// Those of them that send it untagged.
    pub untagged: Vec<u8>,
    /// Whether it is made: a row being made reads `RowStatus` 0 until then, as a GS1900's does.
    pub active: bool,
}

/// How an agent's writes to its switch configuration behave. [`Quirks::gs1900`] is a GS1900's;
/// [`Quirks::none`] an agent that does as RFC 4363 says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quirks {
    /// How long after a `SET` its tables show it: 0.5 to 4 s on a GS1900.
    pub delay: Duration,
    /// Whether a PDU writes one row of `dot1qVlanStaticTable` alone, whatever rows it names: the
    /// first named, with the last value given for each column, and it answers success.
    pub one_row_per_pdu: bool,
    /// Whether a port added to a VLAN's egress ports becomes untagged in it too, unless the same PDU
    /// sets the untagged ports.
    pub egress_untags: bool,
    /// Whether two VLANs may not share a name: refused with `resourceUnavailable`.
    pub unique_names: bool,
}

impl Quirks {
    /// A GS1900's agent, with its writes applied after `delay`.
    pub fn gs1900(delay: Duration) -> Quirks {
        Quirks { delay, one_row_per_pdu: true, egress_untags: true, unique_names: true }
    }

    /// An agent with none.
    pub fn none() -> Quirks {
        Quirks { delay: Duration::ZERO, one_row_per_pdu: false, egress_untags: false, unique_names: false }
    }
}

/// The bit of port `port` in a port list: the first octet's highest bit is port 1.
pub fn port_bit(port: u32) -> (usize, u8) {
    let at = port.saturating_sub(1) as usize;
    (at / 8, 0x80 >> (at % 8))
}

/// Whether port `port` is in `list`.
pub fn in_list(list: &[u8], port: u32) -> bool {
    let (octet, bit) = port_bit(port);
    list.get(octet).is_some_and(|o| o & bit != 0)
}

/// A port list of `octets` octets with `ports` in it.
pub fn port_list(ports: impl IntoIterator<Item = u32>, octets: usize) -> Vec<u8> {
    let mut list = vec![0u8; octets];
    for port in ports {
        let (octet, bit) = port_bit(port);
        if let Some(o) = list.get_mut(octet) {
            *o |= bit;
        }
    }
    list
}

impl SwitchConfig {
    /// A switch as it comes from the factory: VLAN 1, `default`, sent untagged on every one of
    /// `ports`, each with the PVID 1, and every port on.
    pub fn factory(ports: &[u32], octets: usize) -> SwitchConfig {
        let all = port_list(ports.iter().copied(), octets);
        let default = StaticVlan { name: "default".into(), egress: all.clone(), untagged: all, active: true };
        SwitchConfig {
            vlans: BTreeMap::from([(1, default)]),
            pvids: ports.iter().map(|p| (*p, 1)).collect(),
            down: BTreeSet::new(),
            octets,
        }
    }

    /// The values it answers, for those of `oids` it holds.
    pub(crate) fn values(&self) -> Vec<(Oid, Value)> {
        let row = |column: &[u32], index: u32| Oid::new(column).child(&[index]);
        let mut values = Vec::new();
        for (vid, vlan) in &self.vlans {
            let vid = u32::from(*vid);
            let status = if vlan.active { mib::ROW_ACTIVE } else { 0 };
            values.push((row(mib::DOT1Q_VLAN_STATIC_NAME, vid), Value::text(&vlan.name)));
            values.push((row(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, vid), Value::Bytes(vlan.egress.clone())));
            values.push((row(mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS, vid), Value::Bytes(vlan.untagged.clone())));
            values.push((row(mib::DOT1Q_VLAN_STATIC_ROW_STATUS, vid), Value::Integer(status)));
        }
        for (port, pvid) in &self.pvids {
            values.push((row(mib::DOT1Q_PVID, *port), Value::Gauge(u32::from(*pvid))));
            if *port < 1000 {
                let admin = if self.down.contains(port) { mib::DOWN } else { mib::UP };
                values.push((row(mib::IF_ADMIN_STATUS, *port), Value::Integer(admin)));
            }
        }
        values
    }

    /// Whether `oid` is a value this configuration holds, rather than the agent's table.
    pub(crate) fn holds(oid: &Oid) -> bool {
        [mib::DOT1Q_VLAN_STATIC_TABLE, mib::DOT1Q_PVID, mib::IF_ADMIN_STATUS].iter().any(|c| Oid::new(c).contains(oid))
    }
}

/// A change written, which shows once it applies.
#[derive(Debug, Clone)]
pub(crate) enum Change {
    Vlan { vid: u16, name: Option<String>, egress: Option<Vec<u8>>, untagged: Option<Vec<u8>> },
    Destroy(u16),
    Pvid(u32, u16),
    Admin(u32, bool),
}

/// A configuration with its quirks and the changes written that haven't applied yet.
#[derive(Debug, Clone)]
pub(crate) struct Writable {
    pub config: SwitchConfig,
    pub quirks: Quirks,
    pub pending: Vec<(Instant, Change)>,
}

impl Writable {
    /// Applies every change whose time came.
    pub fn settle(&mut self) {
        let now = Instant::now();
        let (due, later): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.pending).into_iter().partition(|(at, _)| *at <= now);
        self.pending = later;
        for (_, change) in due {
            self.apply(change);
        }
    }

    fn apply(&mut self, change: Change) {
        let octets = self.config.octets;
        let padded = |mut list: Vec<u8>| {
            // A short port list zeroes the rest, as a GS1900's agent takes one.
            list.resize(octets, 0);
            list
        };
        match change {
            Change::Vlan { vid, name, egress, untagged } => {
                let Some(vlan) = self.config.vlans.get_mut(&vid) else { return };
                if let Some(name) = name {
                    vlan.name = name;
                }
                let before = vlan.egress.clone();
                if let Some(egress) = egress {
                    vlan.egress = padded(egress);
                    if self.quirks.egress_untags && untagged.is_none() {
                        let added: Vec<u8> = vlan.egress.iter().zip(&before).map(|(now, was)| now & !was).collect();
                        vlan.untagged = vlan.untagged.iter().zip(&added).map(|(u, a)| u | a).collect();
                    }
                }
                if let Some(untagged) = untagged {
                    vlan.untagged = padded(untagged);
                }
                vlan.active = true;
            }
            Change::Destroy(vid) => {
                self.config.vlans.remove(&vid);
            }
            Change::Pvid(port, vid) => {
                self.config.pvids.insert(port, vid);
            }
            Change::Admin(port, up) => {
                match up {
                    true => self.config.down.remove(&port),
                    false => self.config.down.insert(port),
                };
            }
        }
    }

    /// Takes a `SET` of `binds`, all of them values this configuration holds: `Err` with an
    /// error-status and the index of the bind it is for, or the changes, which apply after the
    /// quirks' delay.
    pub fn write(&mut self, binds: &[(usize, Oid, Value)]) -> Result<(), (u32, usize)> {
        let column_of = |oid: &Oid| -> Option<(&'static [u32], u32)> {
            [
                mib::DOT1Q_VLAN_STATIC_NAME,
                mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS,
                mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS,
                mib::DOT1Q_VLAN_STATIC_ROW_STATUS,
                mib::DOT1Q_PVID,
                mib::IF_ADMIN_STATUS,
            ]
            .into_iter()
            .find(|c| Oid::new(c).contains(oid) && oid.0.len() == c.len() + 1)
            .map(|c| (c, oid.0[c.len()]))
        };
        let mut row: Option<u16> = None;
        let (mut name, mut egress, mut untagged, mut status) = (None, None, None, None);
        let mut others = Vec::new();
        for (at, oid, value) in binds {
            let Some((column, index)) = column_of(oid) else { return Err((Pdu::ERROR_STATUS_NOT_WRITABLE, *at)) };
            let bytes = || match value {
                Value::Bytes(b) => Ok(b.clone()),
                _ => Err((Pdu::ERROR_STATUS_WRONG_TYPE, *at)),
            };
            let number = || match value {
                Value::Integer(n) => Ok(*n),
                Value::Gauge(n) => Ok(i64::from(*n)),
                _ => Err((Pdu::ERROR_STATUS_WRONG_TYPE, *at)),
            };
            if column == mib::DOT1Q_PVID {
                let vid = u16::try_from(number()?).map_err(|_| (Pdu::ERROR_STATUS_WRONG_VALUE, *at))?;
                if !self.config.pvids.contains_key(&index) {
                    return Err((Pdu::ERROR_STATUS_NO_CREATION, *at));
                }
                others.push(Change::Pvid(index, vid));
                continue;
            }
            if column == mib::IF_ADMIN_STATUS {
                let up = match number()? {
                    n if n == mib::UP => true,
                    n if n == mib::DOWN => false,
                    _ => return Err((Pdu::ERROR_STATUS_WRONG_VALUE, *at)),
                };
                others.push(Change::Admin(index, up));
                continue;
            }
            let vid = u16::try_from(index).map_err(|_| (Pdu::ERROR_STATUS_NO_CREATION, *at))?;
            match row {
                None => row = Some(vid),
                // Another row in the same PDU: a GS1900 writes the first row named with it.
                Some(first) if first != vid && !self.quirks.one_row_per_pdu => {
                    return Err((Pdu::ERROR_STATUS_INCONSISTENT_NAME, *at));
                }
                Some(_) => {}
            }
            match column {
                c if c == mib::DOT1Q_VLAN_STATIC_NAME => {
                    name = Some((String::from_utf8_lossy(&bytes()?).into_owned(), *at))
                }
                c if c == mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS => egress = Some(bytes()?),
                c if c == mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS => untagged = Some(bytes()?),
                _ => status = Some((number()?, *at)),
            }
        }
        let mut changes = Vec::new();
        if let Some(vid) = row {
            let exists = self.config.vlans.contains_key(&vid);
            match status {
                Some((s, at)) if s == mib::CREATE_AND_GO || s == 5 => {
                    if exists {
                        return Err((Pdu::ERROR_STATUS_INCONSISTENT_VALUE, at));
                    }
                }
                Some((s, _)) if s == mib::DESTROY => {
                    if exists && vid != 1 {
                        changes.push(Change::Destroy(vid));
                    }
                    others.splice(0..0, changes);
                    return self.later(others);
                }
                Some((s, at)) if s != mib::ROW_ACTIVE => return Err((Pdu::ERROR_STATUS_WRONG_VALUE, at)),
                Some(_) | None if !exists => return Err((Pdu::ERROR_STATUS_NO_CREATION, 0)),
                _ => {}
            }
            if let Some((name, at)) = &name
                && self.quirks.unique_names
                && self.config.vlans.iter().any(|(v, vlan)| *v != vid && vlan.name == *name)
            {
                return Err((Pdu::ERROR_STATUS_RESOURCE_UNAVAILABLE, *at));
            }
            if !exists {
                // Made at once, but read as being made (RowStatus 0) until it applies.
                let empty = vec![0; self.config.octets];
                let vlan = StaticVlan {
                    name: String::new(),
                    egress: empty.clone(),
                    untagged: empty,
                    active: self.quirks.delay.is_zero(),
                };
                self.config.vlans.insert(vid, vlan);
            }
            changes.push(Change::Vlan { vid, name: name.map(|(n, _)| n), egress, untagged });
        }
        changes.extend(others);
        self.later(changes)
    }

    fn later(&mut self, changes: Vec<Change>) -> Result<(), (u32, usize)> {
        let at = Instant::now() + self.quirks.delay;
        self.pending.extend(changes.into_iter().map(|c| (at, c)));
        self.settle();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, sync::Arc};

    use tokio::net::UdpSocket;

    use super::*;
    use crate::{Agent, Answer, Client, Error, PUBLIC};

    /// A ten-port switch with its link aggregation groups as ports 1000 to 1007, as a GS1900 comes,
    /// answering `public` read-write, with its writes applied after `delay`.
    async fn gs1900(delay: Duration) -> (Agent, Client) {
        let ports: Vec<u32> = (1..=10).chain(1000..=1007).collect();
        let agent = Agent::default();
        agent.switch_config(Some(SwitchConfig::factory(&ports, 128)), Quirks::gs1900(delay));
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = socket.local_addr().unwrap();
        tokio::spawn(agent.clone().serve(socket));
        (agent, Client::connect(at, PUBLIC, Duration::from_secs(2)).await.unwrap())
    }

    fn column(c: &[u32], index: u32) -> Oid {
        Oid::new(c).child(&[index])
    }

    async fn get(client: &Client, oid: Oid) -> Option<Value> {
        match client.get(&[oid]).await.unwrap().remove(0) {
            Answer::Value(_, value) => Some(value),
            Answer::Missing => None,
        }
    }

    #[tokio::test]
    async fn a_factory_switch_has_vlan_1_alone_untagged_on_every_port_with_every_pvid_1() {
        let (_, client) = gs1900(Duration::ZERO).await;

        let names = client.walk(&Oid::new(mib::DOT1Q_VLAN_STATIC_NAME), 64).await.unwrap();
        assert_eq!(names, vec![(column(mib::DOT1Q_VLAN_STATIC_NAME, 1), Value::text("default"))]);
        let Some(Value::Bytes(egress)) = get(&client, column(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, 1)).await else {
            panic!("a port list")
        };
        assert_eq!(egress.len(), 128);
        assert_eq!(&egress[..2], &[0xff, 0xc0], "ports 1 to 10");
        assert_eq!(&egress[124..126], &[0x01, 0xfe], "the aggregation groups, ports 1000 to 1007: octets 125 and 126");
        let pvids = client.walk(&Oid::new(mib::DOT1Q_PVID), 64).await.unwrap();
        assert!(pvids.iter().all(|(_, v)| *v == Value::Gauge(1)) && pvids.len() == 18);
    }

    #[tokio::test]
    async fn a_vlan_made_and_named_in_one_pdu_reads_as_being_made_until_its_write_applies() {
        let (agent, client) = gs1900(Duration::from_millis(300)).await;

        let make = [
            (column(mib::DOT1Q_VLAN_STATIC_ROW_STATUS, 10), Value::Integer(mib::CREATE_AND_GO)),
            (column(mib::DOT1Q_VLAN_STATIC_NAME, 10), Value::text("home")),
        ];
        client.set(&make).await.unwrap();

        assert_eq!(get(&client, column(mib::DOT1Q_VLAN_STATIC_ROW_STATUS, 10)).await, Some(Value::Integer(0)));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(get(&client, column(mib::DOT1Q_VLAN_STATIC_ROW_STATUS, 10)).await, Some(Value::Integer(1)));
        assert_eq!(agent.config().unwrap().vlans[&10].name, "home");
    }

    #[tokio::test]
    async fn a_pdu_naming_two_rows_writes_the_first_with_the_last_value_and_answers_success() {
        let (agent, client) = gs1900(Duration::ZERO).await;
        for vid in [10, 20] {
            client
                .set(&[(column(mib::DOT1Q_VLAN_STATIC_ROW_STATUS, vid), Value::Integer(mib::CREATE_AND_GO))])
                .await
                .unwrap();
        }

        let both = [
            (column(mib::DOT1Q_VLAN_STATIC_NAME, 10), Value::text("home")),
            (column(mib::DOT1Q_VLAN_STATIC_NAME, 20), Value::text("visitors")),
        ];
        client.set(&both).await.unwrap();

        let vlans = agent.config().unwrap().vlans;
        assert_eq!((vlans[&10].name.as_str(), vlans[&20].name.as_str()), ("visitors", ""));
    }

    #[tokio::test]
    async fn a_port_added_to_the_egress_alone_becomes_untagged_and_a_short_list_zeroes_the_rest() {
        let (agent, client) = gs1900(Duration::ZERO).await;
        client
            .set(&[(column(mib::DOT1Q_VLAN_STATIC_ROW_STATUS, 10), Value::Integer(mib::CREATE_AND_GO))])
            .await
            .unwrap();

        // Port 10 into VLAN 10's egress alone.
        client
            .set(&[(column(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, 10), Value::Bytes(port_list([10], 128)))])
            .await
            .unwrap();
        assert!(in_list(&agent.config().unwrap().vlans[&10].untagged, 10), "untagged too");

        // With the untagged list in the same PDU, it is tagged.
        let tagged = [
            (column(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, 10), Value::Bytes(port_list([10], 128))),
            (column(mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS, 10), Value::Bytes(port_list([], 128))),
        ];
        client.set(&tagged).await.unwrap();
        assert!(!in_list(&agent.config().unwrap().vlans[&10].untagged, 10));

        // VLAN 1's egress written as two octets drops the aggregation groups.
        client.set(&[(column(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, 1), Value::Bytes(vec![0xf7, 0xc0]))]).await.unwrap();
        let egress = agent.config().unwrap().vlans[&1].egress.clone();
        assert_eq!((egress.len(), egress[124], egress[125]), (128, 0, 0));
    }

    #[tokio::test]
    async fn a_duplicate_name_is_refused_and_a_read_only_community_writes_nothing() {
        let (agent, client) = gs1900(Duration::ZERO).await;
        let make = [
            (column(mib::DOT1Q_VLAN_STATIC_ROW_STATUS, 10), Value::Integer(mib::CREATE_AND_GO)),
            (column(mib::DOT1Q_VLAN_STATIC_NAME, 10), Value::text("default")),
        ];

        assert!(matches!(client.set(&make).await, Err(Error::Status(13))), "resourceUnavailable");

        agent.communities([(PUBLIC, crate::Access::ReadOnly)]);
        assert!(matches!(client.set(&[(column(mib::DOT1Q_PVID, 3), Value::Gauge(20))]).await, Err(Error::Status(6))));
        assert_eq!(agent.config().unwrap().pvids[&3], 1);
    }

    #[tokio::test]
    async fn a_hook_takes_over_a_write_and_kept_values_survive_a_replace() {
        let (agent, client) = gs1900(Duration::ZERO).await;
        let saved = Arc::new(std::sync::Mutex::new(0));
        let count = saved.clone();
        agent.on_write(
            Oid::new(mib::ZYXEL_SYS_MGMT_CONFIG_SAVE),
            Some(Arc::new(move |_| {
                *count.lock().unwrap() += 1;
                Ok(())
            })),
        );
        agent.set_value(Oid::new(mib::SYS_NAME), Value::text("GS1900"));
        agent.keep(Oid::new(mib::SYS_NAME));
        agent.community_table(true);

        client.set(&[(Oid::new(mib::ZYXEL_SYS_MGMT_CONFIG_SAVE), Value::Integer(1))]).await.unwrap();
        agent.replace(&Agent::new([
            (Oid::new(mib::SYS_NAME), Value::text("other")),
            (Oid::new(mib::SYS_DESCR), Value::text("GS1900-10HP")),
        ]));

        assert_eq!(*saved.lock().unwrap(), 1);
        assert_eq!(get(&client, Oid::new(mib::SYS_NAME)).await, Some(Value::text("GS1900")));
        assert_eq!(get(&client, Oid::new(mib::SYS_DESCR)).await, Some(Value::text("GS1900-10HP")));
        let communities = client.walk(&Oid::new(mib::SNMP_COMMUNITY_NAME), 8).await.unwrap();
        assert_eq!(communities.into_iter().map(|(_, v)| v).collect::<Vec<_>>(), [Value::text(PUBLIC)]);
    }
}
