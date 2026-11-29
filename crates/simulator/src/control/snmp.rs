//! `org.wrenway.simulator.Snmp`: switches, access points and printers on the simulated network,
//! which a scan finds because they answer SNMP.

use std::{net::Ipv4Addr, sync::Arc};

use serde::{Deserialize, Serialize};

use super::devices::normalise;
use crate::world::World;

pub struct SnmpInterface(pub Arc<World>);

/// Something on the network that answers SNMP from its own address, as the simulator runs it.
#[derive(Debug, Clone, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Answering {
    // `switch`, `access_point` or `printer`: what it says of itself.
    pub kind: String,
    // Its address on the computer's loopback: a fixed one, which it never asked the appliance for.
    pub ip_address: String,
    // The port it answers on, the simulator's `--snmp-port`.
    pub port: u16,
    pub hardware_address: String,
    // The name it gives for itself (`sysName`).
    pub name: String,
    // Its make and model (`sysDescr`).
    pub model: String,
}

/// What `answer` started.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Answered {
    pub answering: Answering,
}

#[zlink::interface("org.wrenway.simulator.Snmp", types = [Answering])]
impl SnmpInterface {
    /// Something with a fixed address on the network, at `ip_address` on the computer's loopback,
    /// starts answering SNMP there, as a `kind` (`switch`, `access_point` or `printer`) of `model`
    /// named `name`, with the hardware address `hardware_address`, does. It never asks the appliance
    /// for an address, so only a scan finds it. It answers until the simulator stops.
    async fn answer(
        &self,
        kind: String,
        ip_address: String,
        hardware_address: String,
        name: String,
        model: String,
    ) -> Result<Answered, SnmpError> {
        let as_kind = match kind.as_str() {
            "switch" => wrenway_snmp::Kind::Switch,
            "access_point" => wrenway_snmp::Kind::AccessPoint,
            "printer" => wrenway_snmp::Kind::Printer,
            _ => return Err(SnmpError::UnknownKind { kind }),
        };
        let address = ip_address
            .parse::<Ipv4Addr>()
            .ok()
            .filter(Ipv4Addr::is_loopback)
            .ok_or(SnmpError::NotOnTheLoopback { ip_address: ip_address.clone() })?;
        let hardware_address =
            normalise(&hardware_address).ok_or(SnmpError::InvalidHardwareAddress { hardware_address })?;
        let answering = self
            .0
            .answer_snmp(as_kind, kind, address, hardware_address, name, model)
            .await
            .map_err(|e| SnmpError::CantAnswer { reason: e.to_string() })?;
        println!("answering SNMP: {}", serde_json::to_string(&answering).unwrap_or_default());
        Ok(Answered { answering })
    }
}

#[zlink::proxy("org.wrenway.simulator.Snmp")]
pub trait SnmpProxy {
    async fn answer(
        &mut self,
        kind: &str,
        ip_address: &str,
        hardware_address: &str,
        name: &str,
        model: &str,
    ) -> zlink::Result<Result<Answered, SnmpError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Snmp")]
pub enum SnmpError {
    /// The kind isn't `switch`, `access_point` or `printer`.
    UnknownKind { kind: String },
    /// The address isn't an IPv4 address on the computer's loopback (127.0.0.0/8).
    NotOnTheLoopback { ip_address: String },
    /// The hardware address isn't six pairs of hex digits.
    InvalidHardwareAddress { hardware_address: String },
    /// Its port couldn't be opened, such as when something answers there already.
    CantAnswer { reason: String },
}
