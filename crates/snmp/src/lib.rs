//! SNMP over UDP, as much as Wrenway needs, on SNMPv2c, with the community each client names:
//! [`PUBLIC`], as switches come, or the one the router picked for itself (#194).
//!
//! - [`Client`]: reads values from something on the network that answers SNMP, with `GET` and
//!   `GETNEXT`, and writes one with `SET`, which the router only does to learn whether a community
//!   may write: it writes back a value as it is. The core asks each device it hears what it is
//!   with it.
//! - [`Agent`] (feature `agent`): answers `GET`, `GETNEXT` and `SET` from a table of values, for
//!   the communities it is set up with ([`Access`]). The hardware simulator's switches and access
//!   points answer with it, and so do the core's tests. It is never in the core itself.
//!
//! The messages are encoded with `rasn-snmp`; this crate only says which of them are sent, and reads
//! the answers into [`Value`]s.

#[cfg(feature = "agent")]
mod agent;
mod client;
#[cfg(feature = "agent")]
mod switch_config;

use std::fmt;

use rasn::types::{Integer, ObjectIdentifier, OctetString};
use rasn_snmp::{
    v2::{ObjectSyntax, VarBind, VarBindValue},
    v2c::Message,
};

#[cfg(feature = "agent")]
pub use agent::{Access, Agent, Hook, Kind, Neighbour, Port, Vlans};
pub use client::{Client, Error};
#[cfg(feature = "agent")]
pub use switch_config::{Quirks, StaticVlan, SwitchConfig, in_list, port_list};

/// The community most switches and access points answer out of the box, often read-write. The
/// router reads one it hasn't been set up with by it, and its check fails while one still answers
/// it (#194).
pub const PUBLIC: &str = "public";

/// The port the hardware simulator's agents listen on unless told otherwise, and the core reads on
/// unless told otherwise: one anyone may bind. Real agents listen on 161, which needs privileges.
pub const DEVELOPMENT_PORT: u16 = 1161;

/// The values Wrenway reads, by the MIBs that name them, and what some of them say.
pub mod mib {
    /// `sysDescr.0` (SNMPv2-MIB): what it says it is, usually its make and model.
    pub const SYS_DESCR: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 1, 0];
    /// `sysName.0`: the name it gives for itself.
    pub const SYS_NAME: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 5, 0];
    /// `sysServices.0`: the layers it offers services at, one bit each.
    pub const SYS_SERVICES: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 7, 0];
    /// `sysLocation.0`: where it is, as text, which a community that may write can set. The check
    /// writes it back as it is, which a read-only community must be refused (#194).
    pub const SYS_LOCATION: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 6, 0];
    /// `sysContact.0`: whom to ask about it, as text.
    pub const SYS_CONTACT: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 4, 0];
    /// The `ifAdminStatus` column (IF-MIB, read-write): whether each interface is turned on
    /// ([`UP`]) or off ([`DOWN`]) by its settings.
    pub const IF_ADMIN_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 7];
    /// The `ifType` column of the interface table (IF-MIB): what each interface is.
    pub const IF_TYPE: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 3];
    /// The `ifPhysAddress` column: each interface's hardware address.
    pub const IF_PHYS_ADDRESS: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 6];
    /// The `ifOperStatus` column: whether each interface's link is up ([`UP`]) or not.
    pub const IF_OPER_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 8];
    /// The `ifHighSpeed` column (IF-MIB's `ifXTable`, a `Gauge32`): the speed each interface runs at,
    /// in Mbit/s.
    pub const IF_HIGH_SPEED: &[u32] = &[1, 3, 6, 1, 2, 1, 31, 1, 1, 1, 15];
    /// The `ifInOctets` column (IF-MIB, a `Counter32`): the bytes each interface received, wrapping at
    /// 2^32, as every agent serves it (#340).
    pub const IF_IN_OCTETS: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 10];
    /// The `ifOutOctets` column (a `Counter32`): the bytes each interface sent.
    pub const IF_OUT_OCTETS: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 16];
    /// The `ifHCInOctets` column (IF-MIB's `ifXTable`, a `Counter64`): the bytes each interface
    /// received, where the agent serves the 64-bit counters (a GS1900 does, a GS108T doesn't).
    pub const IF_HC_IN_OCTETS: &[u32] = &[1, 3, 6, 1, 2, 1, 31, 1, 1, 1, 6];
    /// The `ifHCOutOctets` column (a `Counter64`): the bytes each interface sent.
    pub const IF_HC_OUT_OCTETS: &[u32] = &[1, 3, 6, 1, 2, 1, 31, 1, 1, 1, 10];

    /// The `dot1dBasePortIfIndex` column (BRIDGE-MIB): the interface (`ifIndex`) of each bridge port,
    /// by the bridge port's number.
    pub const DOT1D_BASE_PORT_IF_INDEX: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 1, 4, 1, 2];
    /// The `dot1dTpFdbPort` column (BRIDGE-MIB): the bridge port each hardware address was seen on,
    /// indexed by the address's six bytes.
    pub const DOT1D_TP_FDB_PORT: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 4, 3, 1, 2];
    /// The `dot1dTpFdbStatus` column: how each entry got there ([`LEARNED`], …).
    pub const DOT1D_TP_FDB_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 4, 3, 1, 3];
    /// The `dot1qTpFdbPort` column (Q-BRIDGE-MIB): the bridge port each hardware address was seen on,
    /// indexed by the forwarding database (`dot1qFdbId`) and the address's six bytes.
    pub const DOT1Q_TP_FDB_PORT: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 2, 2, 1, 2];
    /// The `dot1qTpFdbStatus` column: how each entry got there ([`LEARNED`], …).
    pub const DOT1Q_TP_FDB_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 2, 2, 1, 3];
    /// The `dot1qPvid` column (Q-BRIDGE-MIB's `dot1qPortVlanTable`, a `VlanIndex`, sent as a
    /// `Gauge32`): the VLAN a port puts an untagged frame that arrives on it in, by the bridge port's
    /// number.
    pub const DOT1Q_PVID: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 4, 5, 1, 1];
    /// The `dot1qVlanStaticEgressPorts` column (Q-BRIDGE-MIB's `dot1qVlanStaticTable`, a `PortList`):
    /// the ports set up to send each VLAN's frames, tagged or untagged, indexed by the VLAN's id. A
    /// `PortList` has one bit per bridge port: the first octet's highest bit is port 1.
    pub const DOT1Q_VLAN_STATIC_EGRESS_PORTS: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 4, 3, 1, 2];
    /// The `dot1qVlanStaticUntaggedPorts` column (a `PortList`): those of the ports that send each
    /// VLAN's frames untagged.
    pub const DOT1Q_VLAN_STATIC_UNTAGGED_PORTS: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 4, 3, 1, 4];
    /// The `dot1qVlanStaticName` column: each VLAN's name, as text.
    pub const DOT1Q_VLAN_STATIC_NAME: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 4, 3, 1, 1];
    /// The `dot1qVlanStaticRowStatus` column (a `RowStatus`, RFC 2579): [`ROW_ACTIVE`] once a VLAN
    /// is made; a write of [`CREATE_AND_GO`] makes one, [`DESTROY`] takes it away.
    pub const DOT1Q_VLAN_STATIC_ROW_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 4, 3, 1, 5];
    /// The whole of `dot1qVlanStaticTable`.
    pub const DOT1Q_VLAN_STATIC_TABLE: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 4, 3];
    /// `RowStatus` `active`.
    pub const ROW_ACTIVE: i64 = 1;
    /// `RowStatus` `createAndGo`: make the row and put it in use at once.
    pub const CREATE_AND_GO: i64 = 4;
    /// `RowStatus` `destroy`.
    pub const DESTROY: i64 = 6;

    /// The `snmpCommunityName` column (SNMP-COMMUNITY-MIB's `snmpCommunityTable`, RFC 3584): each
    /// community the agent answers, as text.
    pub const SNMP_COMMUNITY_NAME: &[u32] = &[1, 3, 6, 1, 6, 3, 18, 1, 1, 1, 2];

    /// The `pethPsePortAdminEnable` column (POWER-ETHERNET-MIB, RFC 3621, read-write): whether PoE is
    /// turned on for each port ([`TRUE`]) or off ([`FALSE`]), indexed by the PSE group and the port.
    pub const PETH_PSE_PORT_ADMIN_ENABLE: &[u32] = &[1, 3, 6, 1, 2, 1, 105, 1, 1, 1, 3];
    /// The `pethPsePortDetectionStatus` column: what each port's PoE is doing, one of the
    /// `PETH_*` values below.
    pub const PETH_PSE_PORT_DETECTION_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 105, 1, 1, 1, 6];
    /// The `pethPsePortPowerClassifications` column: the class of the device a port powers, `class0`
    /// (1) to `class4` (5).
    pub const PETH_PSE_PORT_POWER_CLASSIFICATIONS: &[u32] = &[1, 3, 6, 1, 2, 1, 105, 1, 1, 1, 10];
    /// `pethPsePortDetectionStatus` of a port whose PoE is turned off.
    pub const PETH_DISABLED: i64 = 1;
    /// `pethPsePortDetectionStatus` of a port looking for a device to power.
    pub const PETH_SEARCHING: i64 = 2;
    /// `pethPsePortDetectionStatus` of a port powering a device.
    pub const PETH_DELIVERING_POWER: i64 = 3;
    /// `pethPsePortDetectionStatus` of a port that found a fault (4, and `otherFault`, 6).
    pub const PETH_FAULT: i64 = 4;
    /// `pethPsePortDetectionStatus` of a port under test.
    pub const PETH_TEST: i64 = 5;
    /// A `TruthValue` (SNMPv2-TC) that is true.
    pub const TRUE: i64 = 1;
    /// A `TruthValue` that is false.
    pub const FALSE: i64 = 2;

    /// Zyxel's ES family (ZYXEL-ES-COMMON, `esSysInfo` under `.890.1.15.3.1`), which the GS1900
    /// answers: `sysSwVersionString.0`, its firmware, as `V2.90(AAZI.3) | 10/05/2026`.
    pub const ZYXEL_SYS_SW_VERSION_STRING: &[u32] = &[1, 3, 6, 1, 4, 1, 890, 1, 15, 3, 1, 6, 0];
    /// `sysProductModel.0`: its model, as `GS1900-10HP`.
    pub const ZYXEL_SYS_PRODUCT_MODEL: &[u32] = &[1, 3, 6, 1, 4, 1, 890, 1, 15, 3, 1, 11, 0];
    /// `sysMgmtReboot.0` (`esSysMgmt` under `.890.1.15.3.2`, read-write): 1 restarts it.
    pub const ZYXEL_SYS_MGMT_REBOOT: &[u32] = &[1, 3, 6, 1, 4, 1, 890, 1, 15, 3, 2, 1, 0];
    /// `sysMgmtConfigSave.0` (read-write): 1 saves its running configuration as its startup one.
    pub const ZYXEL_SYS_MGMT_CONFIG_SAVE: &[u32] = &[1, 3, 6, 1, 4, 1, 890, 1, 15, 3, 2, 2, 0];

    /// The `lldpRemChassisIdSubtype` column (LLDP-MIB's `lldpRemTable`): what each neighbour's chassis
    /// id is ([`CHASSIS_MAC`], …). The table is indexed by `lldpRemTimeMark`, `lldpRemLocalPortNum`
    /// (the bridge port the neighbour was heard on) and `lldpRemIndex`.
    pub const LLDP_REM_CHASSIS_ID_SUBTYPE: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, 4];
    /// The `lldpRemChassisId` column: each neighbour's chassis id.
    pub const LLDP_REM_CHASSIS_ID: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, 5];
    /// The `lldpRemPortIdSubtype` column: what each neighbour's port id is ([`PORT_LOCAL`], …).
    pub const LLDP_REM_PORT_ID_SUBTYPE: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, 6];
    /// The `lldpRemPortId` column: the neighbour's own port the frame left from.
    pub const LLDP_REM_PORT_ID: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, 7];
    /// The `lldpRemSysName` column: the name the neighbour gives for itself.
    pub const LLDP_REM_SYS_NAME: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1, 9];

    /// The `mtxrWlRtabStrength` column (MIKROTIK-MIB's `mtxrWlRtabTable`, RouterOS's wireless
    /// registration table): the signal each Wi-Fi client of an access point is heard at, in dBm
    /// (`Integer32`). The table is indexed by `mtxrWlRtabAddr`, the client's hardware address as six
    /// numbers, and `mtxrWlRtabIface`, the radio's `ifIndex`.
    pub const MTXR_WL_RTAB_STRENGTH: &[u32] = &[1, 3, 6, 1, 4, 1, 14988, 1, 1, 1, 2, 1, 3];
    /// The `mtxrWifiRegistrationSignal` column (MIKROTIK-MIB's `mtxrWifiRegistrationTable`, the
    /// registration table of RouterOS 7's `wifi` package): each Wi-Fi client's signal, in dBm, indexed
    /// as `mtxrWlRtabTable` is, by the client's hardware address and the radio's `ifIndex`.
    pub const MTXR_WIFI_REGISTRATION_SIGNAL: &[u32] = &[1, 3, 6, 1, 4, 1, 14988, 1, 1, 21, 4, 1, 6];

    /// The `ifMauAutoNegCapAdvertisedBits` column (MAU-MIB's `ifMauAutoNegTable`, RFC 4836): what each
    /// interface advertises while it negotiates its link, as IANA-MAU-MIB's `IANAifMauAutoNegCapBits`
    /// ([`AUTO_NEG_SPEEDS`]). The table is indexed by `ifMauIfIndex` (the interface's `ifIndex`) and
    /// `ifMauIndex` (its MAU, 1 on a plain port).
    pub const IF_MAU_AUTO_NEG_CAP_ADVERTISED_BITS: &[u32] = &[1, 3, 6, 1, 2, 1, 26, 5, 1, 1, 10];
    /// The `ifMauAutoNegCapReceivedBits` column: what the far end advertised, as the interface heard
    /// it while negotiating, in the same bits.
    pub const IF_MAU_AUTO_NEG_CAP_RECEIVED_BITS: &[u32] = &[1, 3, 6, 1, 2, 1, 26, 5, 1, 1, 11];
    /// The speeds `IANAifMauAutoNegCapBits` names, in Mbit/s, by bit (bit 0 is the first octet's
    /// highest), up to 10 Gbit/s: 10BASE-T (1, 2), 100BASE-T4, -TX and -T2 (3 to 7), 1000BASE-X, -T
    /// and -KX (12 to 15, 17), 1000BASE-T1 (23), 10GBASE-T, -KX4 and -KR (16, 18, 19), and 2.5 and 5
    /// Gbit/s (34 to 37). Pause bits, and faster speeds, read as none.
    pub const AUTO_NEG_SPEEDS: &[(usize, u32)] = &[
        (1, 10),
        (2, 10),
        (3, 100),
        (4, 100),
        (5, 100),
        (6, 100),
        (7, 100),
        (12, 1000),
        (13, 1000),
        (14, 1000),
        (15, 1000),
        (16, 10000),
        (17, 1000),
        (18, 10000),
        (19, 10000),
        (23, 1000),
        (34, 2500),
        (35, 5000),
        (36, 2500),
        (37, 5000),
    ];

    /// The speeds, in Mbit/s, that `IANAifMauAutoNegCapBits` `bits` name ([`AUTO_NEG_SPEEDS`]), each
    /// once, slowest first.
    pub fn auto_neg_speeds(bits: &[u8]) -> Vec<u32> {
        let set = |bit: usize| bits.get(bit / 8).is_some_and(|octet| octet & (0x80 >> (bit % 8)) != 0);
        let mut speeds: Vec<u32> = AUTO_NEG_SPEEDS.iter().filter(|(bit, _)| set(*bit)).map(|(_, s)| *s).collect();
        speeds.sort_unstable();
        speeds.dedup();
        speeds
    }

    /// The `IANAifMauAutoNegCapBits` of a port that advertises `speeds` (in Mbit/s), each at full
    /// duplex over twisted pair: 10BASE-T, 100BASE-TX, 1000BASE-T, 2.5GBASE-T, 5GBASE-T, 10GBASE-T.
    /// A speed it has no bit for is left out.
    pub fn auto_neg_bits(speeds: &[u32]) -> Vec<u8> {
        let full_duplex = |speed: u32| match speed {
            10 => Some(2),
            100 => Some(5),
            1000 => Some(15),
            2500 => Some(34),
            5000 => Some(35),
            10000 => Some(16),
            _ => None,
        };
        let mut bits = Vec::new();
        for bit in speeds.iter().filter_map(|s| full_duplex(*s)) {
            if bits.len() <= bit / 8 {
                bits.resize(bit / 8 + 1, 0);
            }
            bits[bit / 8] |= 0x80 >> (bit % 8);
        }
        bits
    }

    /// `sysServices`' bit for layer 2: it bridges frames, as a switch or an access point does.
    pub const BRIDGES: i64 = 2;
    /// `sysServices` of something that doesn't bridge: layers 4 and 7, as a printer or a NAS says.
    pub const END_TO_END: i64 = 72;
    /// `ifType` of an Ethernet interface (`ethernetCsmacd`).
    pub const ETHERNET: i64 = 6;
    /// `ifType` of a Wi-Fi radio (`ieee80211`).
    pub const WIFI: i64 = 71;
    /// `ifType` of a link aggregation group (`ieee8023adLag`): several ports bundled, no port of its
    /// own.
    pub const LAG: i64 = 161;
    /// The `ifType`s of a physical port a cable plugs into: `ethernetCsmacd` (6), and the older
    /// `iso88023Csmacd` (7), `fastEther` (62), `fastEtherFX` (69) and `gigabitEthernet` (117), which
    /// some switches still answer. A link aggregation group ([`LAG`]), a VLAN interface, the CPU and
    /// the loopback are none.
    pub const PHYSICAL_ETHERNET: &[i64] = &[ETHERNET, 7, 62, 69, 117];
    /// `ifOperStatus` of an interface whose link is up.
    pub const UP: i64 = 1;
    /// `ifOperStatus` of an interface whose link is down.
    pub const DOWN: i64 = 2;
    /// A forwarding table entry's status (`dot1dTpFdbStatus`, `dot1qTpFdbStatus`) for an address the
    /// switch learned from a frame that came in on the port: someone is behind it.
    pub const LEARNED: i64 = 3;
    /// A forwarding table entry's status for one of the switch's own addresses.
    pub const SELF: i64 = 4;
    /// `lldpRemChassisIdSubtype` of a chassis id that is a hardware address (`macAddress`).
    pub const CHASSIS_MAC: i64 = 4;
    /// `lldpRemPortIdSubtype` of a port id the neighbour names locally (`local`), as text: its number
    /// on most small switches.
    pub const PORT_LOCAL: i64 = 7;
}

/// An object identifier: the name of a value, such as `1.3.6.1.2.1.1.5.0` (`sysName.0`). They sort
/// as SNMP walks them, number by number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Oid(pub Vec<u32>);

impl Oid {
    pub fn new(numbers: &[u32]) -> Oid {
        Oid(numbers.to_vec())
    }

    /// This identifier with `numbers` after it: a column's `child(&[3])` is the value of row 3.
    pub fn child(&self, numbers: &[u32]) -> Oid {
        Oid([self.0.as_slice(), numbers].concat())
    }

    /// Whether `other` is this identifier or under it.
    pub fn contains(&self, other: &Oid) -> bool {
        other.0.starts_with(&self.0)
    }
}

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text: Vec<String> = self.0.iter().map(u32::to_string).collect();
        f.write_str(&text.join("."))
    }
}

/// A value as an agent holds it, of the kinds Wrenway reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// An `OCTET STRING`: text, such as `sysName`, or bytes, such as a hardware address.
    Bytes(Vec<u8>),
    /// An `INTEGER`, such as `sysServices`.
    Integer(i64),
    /// An `OBJECT IDENTIFIER`, such as `sysObjectID`.
    Oid(Oid),
    /// A `Gauge32` (`Unsigned32`), such as `ifHighSpeed`.
    Gauge(u32),
    /// A `Counter32`, such as `ifInOctets`: it only rises, and wraps at 2^32.
    Counter32(u32),
    /// A `Counter64`, such as `ifHCInOctets`.
    Counter64(u64),
}

impl Value {
    /// Text, for a value an agent holds as text.
    pub fn text(text: &str) -> Value {
        Value::Bytes(text.as_bytes().to_vec())
    }
}

/// What an agent answered for one identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The value, under the identifier it answered for: the one asked for after a `GET`, the next one
    /// after a `GETNEXT`.
    Value(Oid, Value),
    /// It has no such value (`noSuchObject`, `noSuchInstance`), or none after it (`endOfMibView`),
    /// or one of a kind Wrenway doesn't read.
    Missing,
}

/// A message as it goes on the wire: SNMPv2c (version 1 on the wire), with `community`.
fn message<T>(community: &[u8], data: T) -> Message<T> {
    Message { version: Integer::from(1), community: OctetString::from(community.to_vec()), data }
}

/// A value as it goes on the wire.
fn syntax(value: &Value) -> VarBindValue {
    use rasn_smi::v2::SimpleSyntax;
    let syntax = match value {
        Value::Bytes(bytes) => ObjectSyntax::Simple(SimpleSyntax::String(OctetString::from(bytes.clone()))),
        Value::Integer(n) => ObjectSyntax::Simple(SimpleSyntax::Integer(Integer::from(*n))),
        Value::Oid(oid) => ObjectSyntax::Simple(SimpleSyntax::ObjectId(object_identifier(oid))),
        Value::Gauge(n) => {
            ObjectSyntax::ApplicationWide(rasn_smi::v2::ApplicationSyntax::Unsigned(rasn_smi::v1::Gauge(*n)))
        }
        Value::Counter32(n) => {
            ObjectSyntax::ApplicationWide(rasn_smi::v2::ApplicationSyntax::Counter(rasn_smi::v1::Counter(*n)))
        }
        Value::Counter64(n) => {
            ObjectSyntax::ApplicationWide(rasn_smi::v2::ApplicationSyntax::BigCounter(rasn_smi::v2::Counter64(*n)))
        }
    };
    VarBindValue::Value(syntax)
}

fn object_identifier(oid: &Oid) -> ObjectIdentifier {
    // Every identifier Wrenway names starts 1.3, which is valid; one that isn't is sent as it is and
    // the agent refuses it.
    ObjectIdentifier::new_unchecked(oid.0.clone().into())
}

fn answer_of(bind: VarBind) -> Answer {
    use rasn_smi::v2::SimpleSyntax;
    let name = Oid(bind.name.to_vec());
    match bind.value {
        VarBindValue::Value(ObjectSyntax::Simple(SimpleSyntax::String(bytes))) => {
            Answer::Value(name, Value::Bytes(bytes.to_vec()))
        }
        VarBindValue::Value(ObjectSyntax::Simple(SimpleSyntax::Integer(n))) => match i64::try_from(&n) {
            Ok(n) => Answer::Value(name, Value::Integer(n)),
            Err(_) => Answer::Missing,
        },
        VarBindValue::Value(ObjectSyntax::Simple(SimpleSyntax::ObjectId(oid))) => {
            Answer::Value(name, Value::Oid(Oid(oid.to_vec())))
        }
        VarBindValue::Value(ObjectSyntax::ApplicationWide(rasn_smi::v2::ApplicationSyntax::Unsigned(gauge))) => {
            Answer::Value(name, Value::Gauge(gauge.0))
        }
        VarBindValue::Value(ObjectSyntax::ApplicationWide(rasn_smi::v2::ApplicationSyntax::Counter(counter))) => {
            Answer::Value(name, Value::Counter32(counter.0))
        }
        VarBindValue::Value(ObjectSyntax::ApplicationWide(rasn_smi::v2::ApplicationSyntax::BigCounter(counter))) => {
            Answer::Value(name, Value::Counter64(counter.0))
        }
        _ => Answer::Missing,
    }
}

#[cfg(test)]
mod tests {
    use super::mib::{auto_neg_bits, auto_neg_speeds};

    #[test]
    fn auto_negotiation_bits_name_the_speeds_a_port_advertises() {
        // 10BASE-T half and full duplex, 100BASE-TX full duplex, the pause bits, 1000BASE-T full duplex.
        assert_eq!(auto_neg_speeds(&[0b0110_0100, 0b1000_0001]), [10, 100, 1000]);
        // 2.5GBASE-T, in the fifth octet.
        assert_eq!(auto_neg_speeds(&[0, 0, 0, 0, 0b0010_0000]), [2500]);
        assert_eq!(auto_neg_speeds(&[]), Vec::<u32>::new());
    }

    #[test]
    fn the_bits_of_what_a_port_advertises_read_back_as_its_speeds() {
        let speeds = [10, 100, 1000, 2500, 5000, 10000];

        assert_eq!(auto_neg_bits(&[1000]), [0, 0b0000_0001]);
        assert_eq!(auto_neg_speeds(&auto_neg_bits(&speeds)), speeds);
    }
}
