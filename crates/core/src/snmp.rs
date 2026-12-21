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
    Answer, Client, Error, Oid, PUBLIC, Value,
    mib::{BRIDGES, IF_PHYS_ADDRESS, IF_TYPE, SYS_DESCR, SYS_LOCATION, SYS_NAME, SYS_SERVICES, WIFI},
};

use crate::{
    readings::{self, ItemReading, PortsReading, ReadPort},
    resources::{CheckFailure, CheckReason},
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

/// Reads what an address answers about itself, with a community. [`Snmp`] does it over the
/// network; tests read from a table.
#[async_trait::async_trait]
pub trait Reader: Send + Sync {
    /// What answers at `address` with `community`; `None` when nothing does.
    async fn read(&self, address: Ipv4Addr, community: &str) -> Option<Reading>;

    /// What the reported switch or access point at `address` tells of its wiring, with `community`
    /// (see [`crate::readings`]); `None` when nothing answers. One that reads no wiring reads none.
    async fn read_wiring(&self, _address: Ipv4Addr, _community: &str) -> Option<ItemReading> {
        None
    }

    /// Only each port's link, PoE and byte counters at `address`, with `community` (#340): a light
    /// read, for every few seconds while a page watches it. By default, what [`Reader::read_wiring`]
    /// tells of them.
    async fn read_ports(&self, address: Ipv4Addr, community: &str) -> Option<PortsReading> {
        let reading = self.read_wiring(address, community).await?;
        let ports = reading.ports.into_iter().map(|p| ReadPort { both_can_mbps: None, ..p }).collect();
        Some(PortsReading { ports, poe: reading.poe, octets: reading.octets, octets_at: reading.octets_at })
    }

    /// Whether `community` may write at `address`: a `SET` of `sysLocation` to the value it has, so
    /// nothing changes either way, which a read-only community must be refused. `None` when it can't
    /// tell: nothing answers, or it has no `sysLocation` to write back.
    async fn writes(&self, _address: Ipv4Addr, _community: &str) -> Option<bool> {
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

    async fn client(&self, address: Ipv4Addr, community: &str) -> Option<Client> {
        Client::connect((address, self.port).into(), community, self.wait).await.ok()
    }
}

#[async_trait::async_trait]
impl Reader for Snmp {
    async fn read(&self, address: Ipv4Addr, community: &str) -> Option<Reading> {
        let client = self.client(address, community).await?;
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

    async fn read_wiring(&self, address: Ipv4Addr, community: &str) -> Option<ItemReading> {
        let client = self.client(address, community).await?;
        readings::read(&client).await
    }

    async fn read_ports(&self, address: Ipv4Addr, community: &str) -> Option<PortsReading> {
        let client = self.client(address, community).await?;
        readings::read_ports(&client).await
    }

    async fn writes(&self, address: Ipv4Addr, community: &str) -> Option<bool> {
        let client = self.client(address, community).await?;
        let location = Oid::new(SYS_LOCATION);
        let Ok(answers) = client.get(std::slice::from_ref(&location)).await else { return None };
        let Some(Answer::Value(_, value)) = answers.into_iter().next() else { return None };
        match client.set(&[(location, value)]).await {
            Ok(_) => Some(true),
            // Refused, as a read-only community's write is (`noAccess`, `readOnly`, `notWritable`, …).
            Err(Error::Status(_)) => Some(false),
            // Dropped without a word, as some agents drop a read-only community's write.
            Err(Error::NoAnswer) => Some(false),
            Err(e) => {
                tracing::warn!("whether SNMP at {address} may write couldn't be told: {e}");
                None
            }
        }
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

/// Which community something answered SNMP with (#194).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Community {
    /// `public`, as switches come.
    Public,
    /// The router's own ([`crate::community`]), as the hand-setup steps ask.
    Own,
}

/// The communities an address is read with, in order (#194): a switch or an access point the owner
/// trusted with the router's community first, then `public`, which it answers until it is set up by
/// its steps; anything else with `public` alone, so that the router's community, which SNMP v2c
/// sends as it is, never goes to anything the owner didn't trust.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Communities {
    trusted: bool,
    own: Option<String>,
    /// The one it answered last, tried first, so a switch not set up yet costs no wait for the
    /// router's community at every reading.
    first: Option<Community>,
}

impl Communities {
    /// `public` alone: for anything the owner didn't trust.
    pub fn public() -> Communities {
        Communities { trusted: false, own: None, first: None }
    }

    /// The router's community `own` (while it has one), then `public`: for a switch or an access
    /// point the owner trusted.
    pub fn of_trusted(own: Option<&str>) -> Communities {
        Communities { trusted: true, own: own.map(Into::into), first: None }
    }

    /// Whether these are a trusted one's, which the router's community goes to.
    pub fn trusted(&self) -> bool {
        self.trusted
    }

    /// These, with `last`, the one it answered last, tried first.
    pub fn answered_last(self, last: Option<Community>) -> Communities {
        Communities { first: last, ..self }
    }

    fn in_order(&self) -> Vec<(Community, &str)> {
        let own = self.own.as_deref().map(|own| (Community::Own, own));
        let mut order: Vec<(Community, &str)> = own.into_iter().chain([(Community::Public, PUBLIC)]).collect();
        // Stable: the router's own first, unless it last answered public.
        order.sort_by_key(|(which, _)| Some(*which) != self.first);
        order
    }
}

/// What a check read at a switch's or an access point's address (see [`verdict`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    /// Whether it answered the router's community, and whether its interface table lists the
    /// hardware address it was found by: `None` when nothing answered it.
    pub own: Option<bool>,
    /// Whether the router's community may write there; `None` when it can't be told.
    pub own_writes: Option<bool>,
    /// Whether it answered `public`.
    pub public: bool,
    /// Whether `public` may write there; `None` when it can't be told.
    pub public_writes: Option<bool>,
}

/// How a check went, from what it read at `ip_address` (#194), or that it has none to read at (#207): it passes when the router's community
/// is answered, by the item and not something else that took its address (`held_by_another`, for
/// one whose interface table leaves out the address it was found by, #189), `public` isn't, and
/// the router's community can't write. Otherwise it fails, saying why, the first reason first.
pub fn verdict(checked: &Checked, ip_address: Option<&str>, held_by_another: bool) -> Result<(), CheckFailure> {
    let fail = |reason, why: String| Err(CheckFailure::new(reason, why));
    let Some(ip_address) = ip_address else { return fail(CheckReason::NoAnswer, "It has no address.".into()) };
    let public_writes = if checked.public_writes == Some(true) { ", which can change its settings" } else { "" };
    let own_writes = checked.own_writes == Some(true);
    match checked.own {
        None if !checked.public => fail(CheckReason::NoAnswer, format!("Nothing answers SNMP at {ip_address}.")),
        None => fail(
            CheckReason::Public,
            format!(
                "It answers the SNMP community public{public_writes}, not the router's. Set the router's community, read-only, as the steps say, and turn public off."
            ),
        ),
        Some(false) if held_by_another => {
            fail(CheckReason::SomethingElse, format!("Something else answers SNMP at {ip_address}."))
        }
        Some(_) if checked.public => {
            let too =
                if own_writes { " The router's community can change its settings too: make it read-only." } else { "" };
            fail(
                CheckReason::Public,
                format!("It still answers the SNMP community public{public_writes}. Turn public off.{too}"),
            )
        }
        Some(_) if own_writes => {
            fail(CheckReason::Writes, "The router's SNMP community can change its settings. Make it read-only.".into())
        }
        Some(_) => Ok(()),
    }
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

    /// What the switch or access point at `address` tells of its wiring, read with the first of
    /// `communities` it answers, and which that was; `None` when it answers none.
    pub async fn read_wiring(&self, address: Ipv4Addr, communities: &Communities) -> Option<(ItemReading, Community)> {
        for (which, community) in communities.in_order() {
            if let Some(reading) = self.reader.read_wiring(address, community).await {
                return Some((reading, which));
            }
        }
        None
    }

    /// Each port's link, PoE and byte counters at `address` (#340), read with the first of
    /// `communities` it answers; `None` when it answers none.
    pub async fn read_ports(&self, address: Ipv4Addr, communities: &Communities) -> Option<PortsReading> {
        for (_, community) in communities.in_order() {
            if let Some(reading) = self.reader.read_ports(address, community).await {
                return Some(reading);
            }
        }
        None
    }

    /// What answers at `address` with the first of `communities` it answers, heard by the hardware
    /// address `heard_by` (see [`classify`]), and which community that was; `None` when nothing
    /// does, or it gave no hardware address.
    pub async fn read(
        &self,
        address: Ipv4Addr,
        heard_by: Option<&str>,
        communities: &Communities,
    ) -> Option<(Found, Community)> {
        for (which, community) in communities.in_order() {
            if let Some(reading) = self.reader.read(address, community).await {
                return classify(address, &reading, heard_by).map(|found| (found, which));
            }
        }
        None
    }

    /// Reads the switch or access point at `address`, found by `hardware_address`, for its check
    /// (#194): with the router's community `own` (none while it has none), whether its interface
    /// table lists `hardware_address`, and whether that community may write; and whether it still
    /// answers `public`, and whether that may write.
    pub async fn check(&self, address: Ipv4Addr, hardware_address: &str, own: Option<&str>) -> Checked {
        let own_read = async {
            match own {
                Some(own) => self.reader.read(address, own).await,
                None => None,
            }
        };
        let (own_read, public_read) = tokio::join!(own_read, self.reader.read(address, PUBLIC));
        let own_writes = match (&own_read, own) {
            (Some(_), Some(own)) => self.reader.writes(address, own).await,
            _ => None,
        };
        let public_writes = match public_read {
            Some(_) => self.reader.writes(address, PUBLIC).await,
            None => None,
        };
        Checked {
            own: own_read.map(|reading| lists(&reading, hardware_address)),
            own_writes,
            public: public_read.is_some(),
            public_writes,
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::UdpSocket;
    use wrenway_snmp::{Access, Agent};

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

    /// An agent answering as a small switch does, `public` read-write as it came, on a free port of
    /// `address`, and that port.
    async fn switch_at(address: Ipv4Addr) -> (Agent, u16) {
        let column = |c: &[u32], row: u32| Oid::new(c).child(&[row]);
        let agent = Agent::new([
            (Oid::new(SYS_DESCR), Value::text("Example GS-8")),
            (Oid::new(SYS_NAME), Value::text("hall-switch")),
            (Oid::new(SYS_SERVICES), Value::Integer(2)),
            (Oid::new(SYS_LOCATION), Value::text("")),
            (column(IF_TYPE, 1), Value::Integer(24)),
            (column(IF_TYPE, 2), Value::Integer(6)),
            (column(IF_PHYS_ADDRESS, 1), Value::Bytes(vec![])),
            (column(IF_PHYS_ADDRESS, 2), Value::Bytes(ADDRESS.to_vec())),
            // The next column, which the walk must not run into.
            (column(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 7], 1), Value::Integer(1)),
        ]);
        let socket = UdpSocket::bind((address, 0)).await.unwrap();
        let port = socket.local_addr().unwrap().port();
        tokio::spawn(agent.clone().serve(socket));
        (agent, port)
    }

    #[tokio::test]
    async fn snmp_reads_the_system_group_and_the_interface_table() {
        let port = switch_at(Ipv4Addr::LOCALHOST).await.1;

        let reading = Snmp { port, wait: Duration::from_secs(2) }.read(Ipv4Addr::LOCALHOST, PUBLIC).await;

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
        let port = switch_at(Ipv4Addr::new(127, 0, 4, 2)).await.1;
        let snmp = SnmpReader::snmp(port);

        let found = snmp.read(Ipv4Addr::new(127, 0, 4, 2), None, &Communities::public()).await;
        let nothing = snmp.read(Ipv4Addr::new(127, 0, 4, 3), None, &Communities::public()).await;

        assert_eq!(
            found.as_ref().map(|(f, community)| (f.ip_address, f.kind, *community)),
            Some((Ipv4Addr::new(127, 0, 4, 2), Some(InfrastructureKind::Switch), Community::Public))
        );
        assert_eq!(nothing, None);
    }

    const OWN: &str = "kx7mq2r9tw4hb8np";

    #[tokio::test]
    async fn a_trusted_one_is_read_with_the_routers_community_first_and_anything_else_with_public_alone() {
        let at = Ipv4Addr::new(127, 0, 4, 4);
        let (agent, port) = switch_at(at).await;
        let snmp = SnmpReader::snmp(port);
        let read = |communities: Communities| {
            let snmp = snmp.clone();
            async move { snmp.read(at, None, &communities).await.map(|(_, community)| community) }
        };
        assert_eq!(read(Communities::of_trusted(Some(OWN))).await, Some(Community::Public), "as it came");

        agent.communities([(OWN, Access::ReadOnly)]);

        assert_eq!(read(Communities::of_trusted(Some(OWN))).await, Some(Community::Own), "set up by its steps");
        assert_eq!(read(Communities::public()).await, None, "the router's community goes only to a trusted one");
        assert_eq!(read(Communities::of_trusted(None)).await, None, "while the router has none");
    }

    #[tokio::test]
    async fn gs1900_profile_checks_the_community_the_switch_calls_read_only() {
        use wrenway_fakes::gs1900::{configured_agent, hand_setup_access};
        let agent = configured_agent(ADDRESS);
        agent.communities([(OWN, hand_setup_access())]);
        let at = Ipv4Addr::LOCALHOST;
        let socket = UdpSocket::bind((at, 0)).await.unwrap();
        let reader = SnmpReader::snmp(socket.local_addr().unwrap().port());
        tokio::spawn(agent.serve(socket));
        let checked = reader.check(at, "02:00:00:00:00:21", Some(OWN)).await;
        assert_eq!(verdict(&checked, Some("127.0.0.1"), false).unwrap_err().reason, CheckReason::Writes);
    }

    #[tokio::test]
    async fn a_check_reads_with_the_routers_community_and_public_and_tries_a_write_of_each() {
        let at = Ipv4Addr::new(127, 0, 4, 5);
        let (agent, port) = switch_at(at).await;
        let snmp = SnmpReader::snmp(port);
        let check = || snmp.check(at, "02:00:00:00:00:21", Some(OWN));

        let factory = Checked { own: None, own_writes: None, public: true, public_writes: Some(true) };
        assert_eq!(check().await, factory, "as switches come: public, read-write");

        agent.communities([(OWN, Access::ReadWrite), (PUBLIC, Access::ReadOnly)]);
        let both = Checked { own: Some(true), own_writes: Some(true), public: true, public_writes: Some(false) };
        assert_eq!(check().await, both);

        agent.communities([(OWN, Access::ReadOnly)]);
        let set_up = Checked { own: Some(true), own_writes: Some(false), public: false, public_writes: None };
        assert_eq!(check().await, set_up, "as the steps say");
        assert_eq!(agent.value(&Oid::new(SYS_LOCATION)), Some(Value::text("")), "nothing was changed");
    }

    #[test]
    fn a_check_passes_only_with_the_routers_community_read_only_and_public_off() {
        let at = "192.0.2.21";
        let checked = |own, own_writes, public, public_writes| Checked { own, own_writes, public, public_writes };
        let why = |c: Checked, held: bool| verdict(&c, Some(at), held).map_err(|f| (f.reason, f.why));

        assert_eq!(why(checked(Some(true), Some(false), false, None), false), Ok(()));
        assert_eq!(why(checked(Some(false), Some(false), false, None), false), Ok(()), "its table may leave it out");
        assert_eq!(
            why(checked(None, None, false, None), false),
            Err((CheckReason::NoAnswer, "Nothing answers SNMP at 192.0.2.21.".into()))
        );
        assert_eq!(
            why(checked(None, None, true, Some(true)), false),
            Err((
                CheckReason::Public,
                "It answers the SNMP community public, which can change its settings, not the router's. Set the router's community, read-only, as the steps say, and turn public off.".into()
            ))
        );
        assert_eq!(
            why(checked(Some(false), Some(false), false, None), true),
            Err((CheckReason::SomethingElse, "Something else answers SNMP at 192.0.2.21.".into()))
        );
        assert_eq!(
            why(checked(Some(true), Some(false), true, Some(false)), false),
            Err((CheckReason::Public, "It still answers the SNMP community public. Turn public off.".into()))
        );
        assert_eq!(
            why(checked(Some(true), Some(true), true, Some(true)), false),
            Err((
                CheckReason::Public,
                "It still answers the SNMP community public, which can change its settings. Turn public off. The router's community can change its settings too: make it read-only.".into()
            ))
        );
        assert_eq!(
            why(checked(Some(true), Some(true), false, None), false),
            Err((
                CheckReason::Writes,
                "The router's SNMP community can change its settings. Make it read-only.".into()
            ))
        );
        assert_eq!(
            why(checked(Some(true), None, false, None), false),
            Ok(()),
            "a write it can't tell isn't held against it"
        );
    }
}
