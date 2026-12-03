//! The scan: finds the switches and access points on the network, and the devices with a fixed
//! address that never ask for one, by reading over SNMP whatever answers in a range of addresses.
//!
//! Discovery is the core's, not the HAL's: switches and access points are not reached through the
//! HAL. The scan sends each address of its [`Range`] an SNMP `GET` of the system group (`sysDescr`,
//! `sysName`, `sysServices`) and walks the interface table (`ifType`, `ifPhysAddress`), many
//! addresses at once, each with a short wait ([`Snmp`]). What answers is told apart by
//! [`classify`]:
//!
//! - one with a Wi-Fi radio among its interfaces (`ifType` 71, `ieee80211`) is an **access point**,
//!   whatever its `sysServices` says: Linux access point firmware answers with net-snmp's default,
//!   72, which says nothing of bridging;
//! - any other that **bridges** frames, as `sysServices` says with its layer-2 bit (2, RFC 3418),
//!   is a **switch**;
//! - anything else that answers, such as a printer or a NAS, is neither: a device.
//!
//! Its hardware address is the first real one in its interface table. LLDP, which says outright
//! whether a neighbour is a bridge or a Wi-Fi access point, is layer 2 and waits for real hardware.
//!
//! The range is the LAN subnet the appliance picked, so it follows the subnet when it moves. A
//! scanner may be given a range of its own instead (the core's `--scan-range`), for development,
//! where the hardware simulator's switches and access points answer on the computer's loopback.

use std::{fmt, net::Ipv4Addr, str::FromStr, sync::Arc, time::Duration};

use futures_util::{Stream, StreamExt, stream};
use wrenway_snmp::{
    Answer, Client, Oid, Value,
    mib::{BRIDGES, IF_PHYS_ADDRESS, IF_TYPE, SYS_DESCR, SYS_NAME, SYS_SERVICES, WIFI},
};

use crate::{
    readings::{self, ItemReading},
    state::{InfrastructureKind, LanSubnet},
};

/// How many addresses are read at once.
const AT_ONCE: usize = 64;

/// The most rows of the interface table read from one address.
const MOST_INTERFACES: usize = 64;

/// A range of IPv4 addresses, written as a network: `192.0.2.0/24`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    network: Ipv4Addr,
    prefix: u8,
}

impl Range {
    /// The widest range the scan sweeps: a `/16`, 65,534 addresses.
    pub const WIDEST: u8 = 16;

    /// The addresses of its hosts: every address in it but the network's own and its broadcast
    /// address, except in a `/31` or a `/32`, which have neither.
    pub fn hosts(&self) -> impl Iterator<Item = Ipv4Addr> + Send + use<> {
        let first = u32::from(self.network);
        let size = 1u64 << (32 - self.prefix);
        let (from, to) =
            if size > 2 { (first + 1, first + (size - 2) as u32) } else { (first, first + (size - 1) as u32) };
        (from..=to).map(Ipv4Addr::from)
    }

    /// How many hosts it has.
    pub fn len(&self) -> usize {
        let size = 1usize << (32 - self.prefix);
        if size > 2 { size - 2 } else { size }
    }

    pub fn is_empty(&self) -> bool {
        false
    }
}

impl FromStr for Range {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (address, prefix) = text.split_once('/').ok_or("a network, such as 192.0.2.0/24")?;
        let address: Ipv4Addr = address.parse().map_err(|_| format!("{address:?} isn't an IPv4 address"))?;
        let prefix: u8 = prefix.parse().ok().filter(|p| *p <= 32).ok_or(format!("{prefix:?} isn't a prefix length"))?;
        if prefix < Range::WIDEST {
            return Err(format!("/{prefix} is too wide to sweep: /{} at the widest", Range::WIDEST));
        }
        let mask = u32::MAX << (32 - prefix);
        if u32::from(address) & !mask != 0 {
            return Err(format!("{text} isn't a network: its host part isn't zero"));
        }
        Ok(Range { network: address, prefix })
    }
}

impl From<LanSubnet> for Range {
    /// The LAN subnet as a range to sweep; one wider than [`Range::WIDEST`] only up to that.
    fn from(lan: LanSubnet) -> Self {
        Range { network: lan.network, prefix: lan.prefix.max(Range::WIDEST) }
    }
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix)
    }
}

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

/// Something the scan found at an address.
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

/// What a reading from `ip_address` is: an access point, a switch, or a device (see the module's
/// documentation). `None` when it gave no hardware address, since nothing is known by anything else.
pub fn classify(ip_address: Ipv4Addr, reading: &Reading) -> Option<Found> {
    let hardware_address =
        reading.interfaces.iter().map(|i| &i.hardware_address).find(|a| a.len() == 6 && a.iter().any(|b| *b != 0))?;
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
        hardware_address: hardware_address.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"),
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
    /// How long the scan waits for each answer: an agent on the LAN answers in milliseconds, and one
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

/// How a scan reads each address, and the range it reads when it has one of its own.
#[derive(Clone)]
pub struct Scanner {
    /// The range it reads instead of the LAN subnet; `None` to read the LAN subnet, as on the
    /// appliance.
    pub range: Option<Range>,
    pub reader: Arc<dyn Reader>,
}

impl Scanner {
    /// The scan over SNMP on `port`, of `range` when given, and of the LAN subnet otherwise.
    pub fn snmp(range: Option<Range>, port: u16) -> Scanner {
        Scanner { range, reader: Arc::new(Snmp { port, wait: Snmp::WAIT }) }
    }

    /// What the reported switch or access point at `address` tells of its wiring; `None` when nothing
    /// answers.
    pub async fn read_wiring(&self, address: Ipv4Addr) -> Option<ItemReading> {
        self.reader.read_wiring(address).await
    }

    /// What answers at `address`, read as the sweep reads each address; `None` when nothing does, or
    /// it gave no hardware address.
    pub async fn read(&self, address: Ipv4Addr) -> Option<Found> {
        self.reader.read(address).await.and_then(|reading| classify(address, &reading))
    }

    /// Every address of `range` read, [`AT_ONCE`] at a time, each as soon as it is done: what was
    /// found there, or `None`. There are as many as the range has hosts.
    pub fn sweep(&self, range: Range) -> impl Stream<Item = Option<Found>> + Send + use<> {
        let reader = self.reader.clone();
        stream::iter(range.hosts())
            .map(move |address| {
                let reader = reader.clone();
                async move { reader.read(address).await.and_then(|reading| classify(address, &reading)) }
            })
            .buffer_unordered(AT_ONCE)
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::UdpSocket;
    use wrenway_snmp::Agent;

    use super::*;

    #[test]
    fn a_range_is_a_network_and_its_hosts_leave_out_its_own_address_and_its_broadcast() {
        let range: Range = "192.0.2.0/29".parse().unwrap();

        let hosts: Vec<_> = range.hosts().map(|a| a.to_string()).collect();
        assert_eq!(hosts, ["192.0.2.1", "192.0.2.2", "192.0.2.3", "192.0.2.4", "192.0.2.5", "192.0.2.6"]);
        assert_eq!(range.len(), 6);
        assert_eq!(range.to_string(), "192.0.2.0/29");
        assert_eq!("192.0.2.7/32".parse::<Range>().unwrap().hosts().count(), 1);
        assert_eq!("127.0.3.0/24".parse::<Range>().unwrap().len(), 254);
    }

    #[test]
    fn the_lan_subnet_is_a_range_of_its_own_hosts() {
        let range = Range::from(LanSubnet::slash_24(192, 168, 37));

        assert_eq!(range.to_string(), "192.168.37.0/24");
        assert_eq!(range.hosts().next(), Some(Ipv4Addr::new(192, 168, 37, 1)));
        assert_eq!(range.len(), 254);
    }

    #[test]
    fn a_range_that_is_not_a_network_or_is_too_wide_is_refused() {
        assert!("192.0.2.1/24".parse::<Range>().is_err(), "a host part");
        assert!("192.0.2.0".parse::<Range>().is_err(), "no prefix");
        assert!("192.0.2.0/33".parse::<Range>().is_err());
        assert!("10.0.0.0/8".parse::<Range>().is_err(), "too wide");
        assert!("example.com/24".parse::<Range>().is_err());
    }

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
            classify(AT, &reading),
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

        assert_eq!(classify(AT, &reading).unwrap().kind, Some(InfrastructureKind::AccessPoint));
    }

    #[test]
    fn something_that_does_not_bridge_is_a_device() {
        // A printer: layers 4 and 7.
        let printer = Reading { services: Some(72), interfaces: vec![ethernet(ADDRESS)], ..Reading::default() };
        let silent = Reading { services: None, interfaces: vec![ethernet(ADDRESS)], ..Reading::default() };

        assert_eq!(classify(AT, &printer).unwrap().kind, None);
        assert_eq!(classify(AT, &silent).unwrap().kind, None, "without sysServices nothing says it bridges");
    }

    #[test]
    fn something_with_a_wifi_radio_is_an_access_point_even_when_it_says_it_does_not_bridge() {
        // As Linux access point firmware with net-snmp's default sysServices (72) says of itself.
        let reading =
            Reading { services: Some(72), interfaces: vec![ethernet(ADDRESS), wifi(ADDRESS)], ..Reading::default() };
        let silent = Reading { services: None, interfaces: vec![wifi(ADDRESS)], ..Reading::default() };

        assert_eq!(classify(AT, &reading).unwrap().kind, Some(InfrastructureKind::AccessPoint));
        assert_eq!(classify(AT, &silent).unwrap().kind, Some(InfrastructureKind::AccessPoint));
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

        assert_eq!(classify(AT, &reading).unwrap().hardware_address, "02:00:00:00:00:21");
        assert_eq!(
            classify(AT, &Reading { services: Some(2), interfaces: vec![empty, zero], ..Reading::default() }),
            None
        );
    }

    #[test]
    fn a_blank_name_or_description_is_none() {
        let reading = Reading {
            name: Some("  ".into()),
            description: Some("\n".into()),
            interfaces: vec![ethernet(ADDRESS)],
            ..Reading::default()
        };

        let found = classify(AT, &reading).unwrap();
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
    async fn the_sweep_reads_every_address_of_the_range_and_finds_what_answers() {
        // Its own block of the loopback, so tests running at once don't meet.
        let port = switch_at(Ipv4Addr::new(127, 0, 4, 2)).await;
        let scanner = Scanner::snmp(None, port);

        let swept: Vec<Option<Found>> = scanner.sweep("127.0.4.0/29".parse().unwrap()).collect().await;

        assert_eq!(swept.len(), 6, "one for each host of the range");
        let found: Vec<_> = swept.into_iter().flatten().collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].ip_address, Ipv4Addr::new(127, 0, 4, 2));
        assert_eq!(found[0].kind, Some(InfrastructureKind::Switch));
    }
}
