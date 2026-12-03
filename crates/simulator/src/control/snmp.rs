//! `org.wrenway.simulator.Snmp`: switches, access points and printers on the simulated network,
//! which a scan finds because they answer SNMP.

use std::{net::Ipv4Addr, sync::Arc};

use serde::{Deserialize, Serialize};

use super::devices::normalise;
use crate::world::{PORTS, World};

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
    /// for an address, so only a scan finds it; it is on the network, so the simulator reports it
    /// online. It answers until it leaves (`org.wrenway.simulator.Devices.Leave`) or the simulator
    /// stops. With `box_port` it is plugged into that port of the box (1 to 4), and heard there;
    /// otherwise where it was heard before, or on port 1.
    async fn answer(
        &self,
        kind: String,
        ip_address: String,
        hardware_address: String,
        name: String,
        model: String,
        box_port: Option<u32>,
    ) -> Result<Answered, SnmpError> {
        if let Some(port) = box_port.filter(|p| !PORTS.contains(p)) {
            return Err(SnmpError::InvalidPort { port });
        }
        let as_kind = wrenway_snmp::Kind::named(&kind).ok_or(SnmpError::UnknownKind { kind })?;
        let address = ip_address
            .parse::<Ipv4Addr>()
            .ok()
            .filter(Ipv4Addr::is_loopback)
            .ok_or(SnmpError::NotOnTheLoopback { ip_address: ip_address.clone() })?;
        let hardware_address =
            normalise(&hardware_address).ok_or(SnmpError::InvalidHardwareAddress { hardware_address })?;
        let answering = self
            .0
            .answer_snmp(as_kind, address, hardware_address, name, model, box_port)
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
        box_port: Option<u32>,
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
    /// The simulated box has no such port: its ports are 1 to 4.
    InvalidPort { port: u32 },
}
