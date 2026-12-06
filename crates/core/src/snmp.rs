//! What answers at an address over SNMP, and what it is: the core asks each device once, as it is
//! first heard, or heard at a new address, and reads it again for its check.
//!
//! Switches and access points are not reached through the HAL: the core reads them itself. It sends
//! an address an SNMP `GET` of the system group (`sysDescr`, `sysName`, `sysServices`) and walks
//! the interface table (`ifType`, `ifPhysAddress`), with a short wait ([`Snmp`]). What answers is
//! told apart by [`classify`]:
//!
//! - one with a Wi-Fi radio among its interfaces (`ifType` 71, `ieee80211`) is an **access point**,
//!   whatever its `sysServices` says: Linux access point firmware answers with net-snmp's default,
//!   72, which says nothing of bridging;
//! - any other that **bridges** frames, as `sysServices` says with its layer-2 bit (2, RFC 3418),
//!   is a **switch**;
//! - anything else that answers, such as a printer or a NAS, is neither: a device.
//!
//! Its hardware address is the one it was heard by, whether its interface table lists it or not: a
//! switch may answer from a management address its table leaves out, and the address heard answering
//! is the one the appliance places it by (#189). Read with no address heard, it is the first real one
//! in its interface table. LLDP, which says outright whether a neighbour is a bridge or a Wi-Fi
//! access point, is layer 2 and waits for real hardware.

use std::{net::Ipv4Addr, sync::Arc, time::Duration};

use wrenway_snmp::{
    Answer, Client, Oid, Value,
    mib::{BRIDGES, IF_PHYS_ADDRESS, IF_TYPE, SYS_DESCR, SYS_NAME, SYS_SERVICES, WIFI},
};

use crate::{
    readings::{self, ItemReading},
    state::InfrastructureKind,
};

/// The most rows of the interface table read from one address.
const MOST_INTERFACES: usize = 64;

/// What something answered about itself over SNMP.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reading {
    /// `sysName`: the name it gives for itself.
    pub name: Option<String>,
    /// `sysDescr`: what it says it is, usually its make and model.
    pub description: Option<String>,
    /// `sysServices`: the layers it offers services at, one bit each.
    pub services: Option<i64>,
    /// The rows of its interface table, in its order.
    pub interfaces: Vec<Interface>,
}

/// One row of the interface table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Interface {
    /// `ifType`, by its IANA number: 6 for Ethernet, 71 for Wi-Fi.
    pub kind: Option<i64>,
    /// `ifPhysAddress`: its hardware address, empty for one that has none.
    pub hardware_address: Vec<u8>,
}

/// What answered at an address over SNMP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub ip_address: Ipv4Addr,
    /// Its hardware address, lowercase, as `02:00:00:00:00:21`.
    pub hardware_address: String,
    /// A switch or an access point; `None` for anything else, which is a device.
    pub kind: Option<InfrastructureKind>,
    /// The name it gives for itself.
    pub name: Option<String>,
    /// Its make and model, as it describes itself: the first line of `sysDescr`.
    pub model: Option<String>,
}

/// The real hardware addresses in a reading's interface table, in its order, lowercase: six bytes,
/// not all zero.
fn real_addresses(reading: &Reading) -> impl Iterator<Item = String> + '_ {
    reading
        .interfaces
        .iter()
        .map(|i| &i.hardware_address)
        .filter(|a| a.len() == 6 && a.iter().any(|b| *b != 0))
        .map(|a| a.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"))
}

/// Whether a reading's interface table lists `hardware_address` (any case).
pub fn lists(reading: &Reading, hardware_address: &str) -> bool {
    real_addresses(reading).any(|a| a.eq_ignore_ascii_case(hardware_address))
}

/// What a reading from `ip_address` is: an access point, a switch, or a device (see the module's
/// documentation). Its hardware address is `heard_by` (the one the appliance heard answering at
/// `ip_address`), whether its interface table lists it or not (#189), and with none heard the first
/// real one there. `None` when there is neither, since nothing is known by anything else.
pub fn classify(ip_address: Ipv4Addr, reading: &Reading, heard_by: Option<&str>) -> Option<Found> {
    let hardware_address = match heard_by.map(str::to_ascii_lowercase) {
        Some(heard) => heard,
        None => real_addresses(reading).next()?,
    };
    let bridges = reading.services.is_some_and(|s| s & BRIDGES != 0);
    let wifi = reading.interfaces.iter().any(|i| i.kind == Some(WIFI));
    let kind = match (wifi, bridges) {
        (true, _) => Some(InfrastructureKind::AccessPoint),
        (false, true) => Some(InfrastructureKind::Switch),
        (false, false) => None,
    };
    let text = |t: &Option<String>| t.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let model = reading.description.as_deref().and_then(|d| d.lines().next()).map(|l| l.trim().to_string());
    Some(Found {
        ip_address,
        hardware_address,
        kind,
        name: text(&reading.name),
        model: model.filter(|m| !m.is_empty()),
    })
}

/// Reads what an address answers about itself. [`Snmp`] does it over the network; tests read from a
/// table.
#[async_trait::async_trait]
pub trait Reader: Send + Sync {
    /// What answers at `address`; `None` when nothing does.
    async fn read(&self, address: Ipv4Addr) -> Option<Reading>;

    /// What the reported switch or access point at `address` tells of its wiring (see
    /// [`crate::readings`]); `None` when nothing answers. One that reads no wiring reads none.
    async fn read_wiring(&self, _address: Ipv4Addr) -> Option<ItemReading> {
        None
    }
}

/// Reads over SNMP, on `port`, waiting at most `wait` for each answer.
pub struct Snmp {
    pub port: u16,
    pub wait: Duration,
}

impl Snmp {
    /// How long a read waits for each answer: an agent on the LAN answers in milliseconds, and one
    /// that doesn't within this isn't waited for.
    pub const WAIT: Duration = Duration::from_secs(1);
}

#[async_trait::async_trait]
impl Reader for Snmp {
    async fn read(&self, address: Ipv4Addr) -> Option<Reading> {
        let client = Client::connect((address, self.port).into(), self.wait).await.ok()?;
        let system = client.get(&[Oid::new(SYS_DESCR), Oid::new(SYS_NAME), Oid::new(SYS_SERVICES)]).await.ok()?;
        let text = |answer: &Answer| match answer {
            Answer::Value(_, Value::Bytes(bytes)) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        };
        let services = match &system[2] {
            Answer::Value(_, Value::Integer(n)) => Some(*n),
            _ => None,
        };
        Some(Reading {
            description: text(&system[0]),
            name: text(&system[1]),
            services,
            interfaces: interfaces(&client).await,
        })
    }

    async fn read_wiring(&self, address: Ipv4Addr) -> Option<ItemReading> {
        let client = Client::connect((address, self.port).into(), self.wait).await.ok()?;
        readings::read(&client).await
    }
}

/// The interface table, walked one row at a time, both columns together, until either ends.
async fn interfaces(client: &Client) -> Vec<Interface> {
    let (kinds, addresses) = (Oid::new(IF_TYPE), Oid::new(IF_PHYS_ADDRESS));
    let mut at = [kinds.clone(), addresses.clone()];
    let mut rows = Vec::new();
    while rows.len() < MOST_INTERFACES {
        let Ok(answers) = client.get_next(&at).await else { break };
        let (Answer::Value(kind_at, kind), Answer::Value(address_at, address)) = (&answers[0], &answers[1]) else {
            break;
        };
        if !kinds.contains(kind_at) || !addresses.contains(address_at) {
            break;
        }
        rows.push(Interface {
            kind: match kind {
                Value::Integer(n) => Some(*n),
                _ => None,
            },
            hardware_address: match address {
                Value::Bytes(bytes) => bytes.clone(),
                _ => Vec::new(),
            },
        });
        at = [kind_at.clone(), address_at.clone()];
    }
    rows
}

/// How the core reads an address over SNMP.
#[derive(Clone)]
pub struct SnmpReader {
    pub reader: Arc<dyn Reader>,
}

impl SnmpReader {
    /// Reads over SNMP on `port`.
    pub fn snmp(port: u16) -> SnmpReader {
        SnmpReader { reader: Arc::new(Snmp { port, wait: Snmp::WAIT }) }
    }

    /// What the reported switch or access point at `address` tells of its wiring; `None` when nothing
    /// answers.
    pub async fn read_wiring(&self, address: Ipv4Addr) -> Option<ItemReading> {
        self.reader.read_wiring(address).await
    }

    /// What answers at `address`, heard by the hardware address `heard_by` (see [`classify`]);
    /// `None` when nothing does, or it gave no hardware address.
    pub async fn read(&self, address: Ipv4Addr, heard_by: Option<&str>) -> Option<Found> {
        self.reader.read(address).await.and_then(|reading| classify(address, &reading, heard_by))
    }

    /// Whether something answers at `address`, and whether its interface table lists
    /// `hardware_address`: `None` when nothing answers.
    pub async fn answers_listing(&self, address: Ipv4Addr, hardware_address: &str) -> Option<bool> {
        self.reader.read(address).await.map(|reading| lists(&reading, hardware_address))
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::UdpSocket;
    use wrenway_snmp::Agent;

    use super::*;

    fn ethernet(address: [u8; 6]) -> Interface {
        Interface { kind: Some(6), hardware_address: address.to_vec() }
    }

    fn wifi(address: [u8; 6]) -> Interface {
        Interface { kind: Some(71), hardware_address: address.to_vec() }
    }

    const AT: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 21);
    const ADDRESS: [u8; 6] = [2, 0, 0, 0, 0, 0x21];

    #[test]
    fn something_that_bridges_without_wifi_is_a_switch() {
        let reading = Reading {
            name: Some("hall-switch".into()),
            description: Some("Example GS-8 8-port switch\nfirmware 1.2".into()),
            services: Some(2),
            interfaces: vec![ethernet(ADDRESS), ethernet([2, 0, 0, 0, 0, 0x22])],
        };

        assert_eq!(
            classify(AT, &reading, None),
            Some(Found {
                ip_address: AT,
                hardware_address: "02:00:00:00:00:21".into(),
                kind: Some(InfrastructureKind::Switch),
                name: Some("hall-switch".into()),
                model: Some("Example GS-8 8-port switch".into()),
            })
        );
    }

    #[test]
    fn something_that_bridges_with_a_wifi_radio_is_an_access_point() {
        // Layers 2, 3 and 7, as many access points say of themselves.
        let reading = Reading {
            services: Some(78),
            interfaces: vec![ethernet(ADDRESS), wifi([2, 0, 0, 0, 0, 0x23])],
            ..Reading::default()
        };

        assert_eq!(classify(AT, &reading, None).unwrap().kind, Some(InfrastructureKind::AccessPoint));
    }

    #[test]
    fn something_that_does_not_bridge_is_a_device() {
        // A printer: layers 4 and 7.
        let printer = Reading { services: Some(72), interfaces: vec![ethernet(ADDRESS)], ..Reading::default() };
        let silent = Reading { services: None, interfaces: vec![ethernet(ADDRESS)], ..Reading::default() };

        assert_eq!(classify(AT, &printer, None).unwrap().kind, None);
        assert_eq!(classify(AT, &silent, None).unwrap().kind, None, "without sysServices nothing says it bridges");
    }

    #[test]
    fn something_with_a_wifi_radio_is_an_access_point_even_when_it_says_it_does_not_bridge() {
        // As Linux access point firmware with net-snmp's default sysServices (72) says of itself.
        let reading =
            Reading { services: Some(72), interfaces: vec![ethernet(ADDRESS), wifi(ADDRESS)], ..Reading::default() };
        let silent = Reading { services: None, interfaces: vec![wifi(ADDRESS)], ..Reading::default() };

        assert_eq!(classify(AT, &reading, None).unwrap().kind, Some(InfrastructureKind::AccessPoint));
        assert_eq!(classify(AT, &silent, None).unwrap().kind, Some(InfrastructureKind::AccessPoint));
    }

    #[test]
    fn the_hardware_address_is_the_first_real_one_and_without_one_nothing_is_found() {
        // A loopback interface first, with no hardware address, as on Linux.
        let empty = Interface { kind: Some(24), hardware_address: vec![] };
        let zero = ethernet([0; 6]);
        let reading = Reading {
            services: Some(2),
            interfaces: vec![empty.clone(), zero.clone(), ethernet(ADDRESS)],
            ..Reading::default()
        };

        assert_eq!(classify(AT, &reading, None).unwrap().hardware_address, "02:00:00:00:00:21");
        assert_eq!(
            classify(AT, &Reading { services: Some(2), interfaces: vec![empty, zero], ..Reading::default() }, None),
            None
        );
    }

    #[test]
    fn the_hardware_address_it_was_heard_by_is_its_own_whether_its_interface_table_has_it_or_not() {
        // A switch whose ports come first, and the address it talks from on a VLAN interface last.
        let reading = Reading {
            services: Some(2),
            interfaces: vec![
                ethernet(ADDRESS),
                Interface { kind: Some(53), hardware_address: vec![2, 0, 0, 0, 0, 0x2f] },
            ],
            ..Reading::default()
        };

        assert_eq!(classify(AT, &reading, Some("02:00:00:00:00:2F")).unwrap().hardware_address, "02:00:00:00:00:2f");
        // One whose table leaves out the management address it answers from, as a switch did on the
        // box (#189), and one with no interface table at all.
        assert_eq!(classify(AT, &reading, Some("02:00:00:00:00:99")).unwrap().hardware_address, "02:00:00:00:00:99");
        let no_table = Reading { services: Some(2), ..Reading::default() };
        assert_eq!(classify(AT, &no_table, Some("02:00:00:00:00:99")).unwrap().hardware_address, "02:00:00:00:00:99");
        assert!(lists(&reading, "02:00:00:00:00:2F") && !lists(&reading, "02:00:00:00:00:99"));
    }

    #[test]
    fn a_blank_name_or_description_is_none() {
        let reading = Reading {
            name: Some("  ".into()),
            description: Some("\n".into()),
            interfaces: vec![ethernet(ADDRESS)],
            ..Reading::default()
        };

        let found = classify(AT, &reading, None).unwrap();
        assert_eq!((found.name, found.model), (None, None));
    }

    /// An agent answering as a small switch does, on a free port of `address`.
    async fn switch_at(address: Ipv4Addr) -> u16 {
        let column = |c: &[u32], row: u32| Oid::new(c).child(&[row]);
        let agent = Agent::new([
            (Oid::new(SYS_DESCR), Value::text("Example GS-8")),
            (Oid::new(SYS_NAME), Value::text("hall-switch")),
            (Oid::new(SYS_SERVICES), Value::Integer(2)),
            (column(IF_TYPE, 1), Value::Integer(24)),
            (column(IF_TYPE, 2), Value::Integer(6)),
            (column(IF_PHYS_ADDRESS, 1), Value::Bytes(vec![])),
            (column(IF_PHYS_ADDRESS, 2), Value::Bytes(ADDRESS.to_vec())),
            // The next column, which the walk must not run into.
            (column(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 7], 1), Value::Integer(1)),
        ]);
        let socket = UdpSocket::bind((address, 0)).await.unwrap();
        let port = socket.local_addr().unwrap().port();
        tokio::spawn(agent.serve(socket));
        port
    }

    #[tokio::test]
    async fn snmp_reads_the_system_group_and_the_interface_table() {
        let port = switch_at(Ipv4Addr::LOCALHOST).await;

        let reading = Snmp { port, wait: Duration::from_secs(2) }.read(Ipv4Addr::LOCALHOST).await;

        assert_eq!(
            reading,
            Some(Reading {
                name: Some("hall-switch".into()),
                description: Some("Example GS-8".into()),
                services: Some(2),
                interfaces: vec![Interface { kind: Some(24), hardware_address: vec![] }, ethernet(ADDRESS)],
            })
        );
    }

    #[tokio::test]
    async fn the_reader_reads_an_address_and_tells_what_answers_there() {
        // Its own block of the loopback, so tests running at once don't meet.
        let port = switch_at(Ipv4Addr::new(127, 0, 4, 2)).await;
        let snmp = SnmpReader::snmp(port);

        let found = snmp.read(Ipv4Addr::new(127, 0, 4, 2), None).await;
        let nothing = snmp.read(Ipv4Addr::new(127, 0, 4, 3), None).await;

        assert_eq!(
            found.as_ref().map(|f| (f.ip_address, f.kind)),
            Some((Ipv4Addr::new(127, 0, 4, 2), Some(InfrastructureKind::Switch)))
        );
        assert_eq!(nothing, None);
    }
}
