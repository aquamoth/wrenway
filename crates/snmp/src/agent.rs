//! The agent: answers `GET` and `GETNEXT` from a table of values, as a switch's or an access
//! point's SNMP agent does. For the hardware simulator and tests; never in the core.

use std::{collections::BTreeMap, ops::Bound};

use rasn::types::{Integer, OctetString};
use rasn_smi::v2::SimpleSyntax;
use rasn_snmp::v2::{ObjectSyntax, Pdu, Pdus, Response, VarBind, VarBindValue};
use tokio::net::UdpSocket;

use crate::{COMMUNITY, Oid, Value, message, mib, object_identifier};

/// An agent and the values it holds.
#[derive(Debug, Clone, Default)]
pub struct Agent {
    values: BTreeMap<Oid, Value>,
}

/// What an agent answers as, by what it says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// It bridges frames (`sysServices` 2), over Ethernet.
    Switch,
    /// It bridges frames, and one of its interfaces is a Wi-Fi radio (`ifType` 71).
    AccessPoint,
    /// It doesn't bridge (`sysServices` 72: layers 4 and 7), as a printer or a NAS.
    Printer,
}

impl Kind {
    /// How it is written: `switch`, `access_point` or `printer`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Switch => "switch",
            Kind::AccessPoint => "access_point",
            Kind::Printer => "printer",
        }
    }

    /// The kind written `name`.
    pub fn named(name: &str) -> Option<Kind> {
        [Kind::Switch, Kind::AccessPoint, Kind::Printer].into_iter().find(|k| k.name() == name)
    }
}

impl Agent {
    pub fn new(values: impl IntoIterator<Item = (Oid, Value)>) -> Agent {
        Agent { values: values.into_iter().collect() }
    }

    /// An agent that answers as a `kind` of `model` named `name`, with the hardware address
    /// `hardware_address`, does: the system group (`sysDescr`, `sysName`, `sysServices`) and the
    /// interface table (`ifType`, `ifPhysAddress`).
    pub fn answering_as(kind: Kind, hardware_address: [u8; 6], name: &str, model: &str) -> Agent {
        let row = |column: &[u32], row: u32| Oid::new(column).child(&[row]);
        let services = if kind == Kind::Printer { mib::END_TO_END } else { mib::BRIDGES };
        let mut values = vec![
            (Oid::new(mib::SYS_DESCR), Value::text(model)),
            (Oid::new(mib::SYS_NAME), Value::text(name)),
            (Oid::new(mib::SYS_SERVICES), Value::Integer(services)),
            (row(mib::IF_TYPE, 1), Value::Integer(mib::ETHERNET)),
            (row(mib::IF_PHYS_ADDRESS, 1), Value::Bytes(hardware_address.to_vec())),
        ];
        if kind == Kind::AccessPoint {
            values.push((row(mib::IF_TYPE, 2), Value::Integer(mib::WIFI)));
            values.push((row(mib::IF_PHYS_ADDRESS, 2), Value::Bytes(hardware_address.to_vec())));
        }
        Agent::new(values)
    }

    /// Answers every request that arrives on `socket`, for as long as the socket is open.
    pub async fn serve(self, socket: UdpSocket) {
        let mut buffer = vec![0; 65_535];
        loop {
            let Ok((n, from)) = socket.recv_from(&mut buffer).await else { continue };
            if let Some(answer) = self.answer(&buffer[..n]) {
                let _ = socket.send_to(&answer, from).await;
            }
        }
    }

    /// The answer to one request, as it goes on the wire; `None` for anything it doesn't answer, as
    /// an agent drops a request with another community without a word.
    pub fn answer(&self, request: &[u8]) -> Option<Vec<u8>> {
        let request = rasn::ber::decode::<rasn_snmp::v2c::Message<Pdus>>(request).ok()?;
        if request.version != Integer::from(1) || request.community != COMMUNITY.as_bytes() {
            return None;
        }
        let (pdu, next) = match request.data {
            Pdus::GetRequest(get) => (get.0, false),
            Pdus::GetNextRequest(get_next) => (get_next.0, true),
            _ => return None,
        };
        let variable_bindings = pdu
            .variable_bindings
            .into_iter()
            .map(|bind| {
                let asked = Oid(bind.name.to_vec());
                match (next, self.find(&asked, next)) {
                    (_, Some((name, value))) => VarBind { name: object_identifier(name), value: syntax(value) },
                    (false, None) => VarBind { name: bind.name, value: VarBindValue::NoSuchObject },
                    (true, None) => VarBind { name: bind.name, value: VarBindValue::EndOfMibView },
                }
            })
            .collect();
        let pdu = Pdu {
            request_id: pdu.request_id,
            error_status: Pdu::ERROR_STATUS_NO_ERROR,
            error_index: 0,
            variable_bindings,
        };
        rasn::ber::encode(&message(Pdus::Response(Response(pdu)))).ok()
    }

    /// The value at `oid`, or with `next` the first one after it.
    fn find(&self, oid: &Oid, next: bool) -> Option<(&Oid, &Value)> {
        match next {
            false => self.values.get_key_value(oid),
            true => self.values.range((Bound::Excluded(oid), Bound::Unbounded)).next(),
        }
    }
}

fn syntax(value: &Value) -> VarBindValue {
    let simple = match value {
        Value::Bytes(bytes) => SimpleSyntax::String(OctetString::from(bytes.clone())),
        Value::Integer(n) => SimpleSyntax::Integer(Integer::from(*n)),
        Value::Oid(oid) => SimpleSyntax::ObjectId(object_identifier(oid)),
    };
    VarBindValue::Value(ObjectSyntax::Simple(simple))
}
