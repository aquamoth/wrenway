//! SNMP over UDP, as much as Wrenway needs, on SNMPv2c with the community [`COMMUNITY`].
//!
//! - [`Client`]: reads values from something on the network that answers SNMP, with `GET` and
//!   `GETNEXT`. The core's scan reads switches and access points with it.
//! - [`Agent`] (feature `agent`): answers `GET` and `GETNEXT` from a table of values. The hardware
//!   simulator's switches and access points answer with it, and so do the core's tests. It is never
//!   in the core itself.
//!
//! The messages are encoded with `rasn-snmp`; this crate only says which of them are sent, and reads
//! the answers into [`Value`]s.

#[cfg(feature = "agent")]
mod agent;
mod client;

use std::fmt;

use rasn::types::{Integer, ObjectIdentifier, OctetString};
use rasn_snmp::{
    v2::{ObjectSyntax, VarBind, VarBindValue},
    v2c::Message,
};

#[cfg(feature = "agent")]
pub use agent::{Agent, Kind};
pub use client::{Client, Error};

/// The community a read is made with: `public`, which most switches and access points read with
/// out of the box, and what the hand-setup steps ask the owner to turn on.
pub const COMMUNITY: &str = "public";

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
    /// The `ifType` column of the interface table (IF-MIB): what each interface is.
    pub const IF_TYPE: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 3];
    /// The `ifPhysAddress` column: each interface's hardware address.
    pub const IF_PHYS_ADDRESS: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1, 6];

    /// `sysServices`' bit for layer 2: it bridges frames, as a switch or an access point does.
    pub const BRIDGES: i64 = 2;
    /// `sysServices` of something that doesn't bridge: layers 4 and 7, as a printer or a NAS says.
    pub const END_TO_END: i64 = 72;
    /// `ifType` of an Ethernet interface (`ethernetCsmacd`).
    pub const ETHERNET: i64 = 6;
    /// `ifType` of a Wi-Fi radio (`ieee80211`).
    pub const WIFI: i64 = 71;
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

/// A message as it goes on the wire: SNMPv2c (version 1 on the wire), with [`COMMUNITY`].
fn message<T>(data: T) -> Message<T> {
    Message { version: Integer::from(1), community: OctetString::from(COMMUNITY.as_bytes()), data }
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
        _ => Answer::Missing,
    }
}
