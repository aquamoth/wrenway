//! The control socket: how a person (through `wrenway-sim`'s subcommands) or an agent (through
//! `varlinkctl` or any Varlink client) drives the simulator while it runs.
//!
//! One interface per group of commands, each in a file of its own with its server side and the
//! client side its subcommand uses. **Adding a command:** a method in the right file (or a new
//! file and a field below), and a subcommand in `main.rs`.

pub mod areas;
pub mod clock;
pub mod devices;
pub mod ports;
pub mod snmp;

use std::{path::Path, sync::Arc};

use crate::world::World;

#[derive(zlink::Service)]
#[zlink(vendor = "Wrenway", product = "wrenway-simulator control", version = env!("CARGO_PKG_VERSION"))]
pub struct Control {
    devices: devices::DevicesInterface,
    ports: ports::PortsInterface,
    areas: areas::AreasInterface,
    clock: clock::ClockInterface,
    snmp: snmp::SnmpInterface,
}

impl Control {
    pub fn new(world: Arc<World>) -> Self {
        Control {
            devices: devices::DevicesInterface(world.clone()),
            ports: ports::PortsInterface(world.clone()),
            areas: areas::AreasInterface(world.clone()),
            clock: clock::ClockInterface(world.clone()),
            snmp: snmp::SnmpInterface(world),
        }
    }
}

/// A connection to a running simulator's control socket.
pub async fn connect(path: &Path) -> Result<zlink::tokio::unix::Connection, String> {
    zlink::tokio::unix::connect(path)
        .await
        .map_err(|e| format!("no simulator answers on {}: {e}. Start one with `wrenway-sim`.", path.display()))
}
