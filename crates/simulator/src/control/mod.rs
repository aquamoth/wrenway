//! The control socket: how a person (through `wrenway-sim`'s subcommands) or an agent (through
//! `varlinkctl` or any Varlink client) drives the simulator while it runs.
//!
//! One interface per group of commands, each in a file of its own with its server side and the
//! client side its subcommand uses. **Adding a command:** a method in the right file (or a new
//! file and a field below), and a subcommand in `main.rs`.

pub mod areas;
pub mod clock;
pub mod devices;
pub mod firmware;
pub mod install;
pub mod makers;
pub mod name_filters;
pub mod plugins;
pub mod ports;
pub mod releases;
pub mod snmp;
pub mod speed_tests;

use std::sync::Arc;

use wrenway_hal::varlink::{Connection, Endpoint};

use crate::world::World;

#[derive(zlink::Service)]
#[zlink(vendor = "Wrenway", product = "wrenway-simulator control", version = env!("CARGO_PKG_VERSION"))]
pub struct Control {
    devices: devices::DevicesInterface,
    ports: ports::PortsInterface,
    areas: areas::AreasInterface,
    clock: clock::ClockInterface,
    snmp: snmp::SnmpInterface,
    install: install::InstallInterface,
    firmware: firmware::FirmwareInterface,
    plugins: plugins::PluginsInterface,
    releases: releases::ReleasesInterface,
    makers: makers::MakersInterface,
    name_filters: name_filters::NameFiltersInterface,
    speed_tests: speed_tests::SpeedTestsInterface,
}

impl Control {
    pub fn new(world: Arc<World>) -> Self {
        Control {
            devices: devices::DevicesInterface(world.clone()),
            ports: ports::PortsInterface(world.clone()),
            areas: areas::AreasInterface(world.clone()),
            clock: clock::ClockInterface(world.clone()),
            snmp: snmp::SnmpInterface(world.clone()),
            install: install::InstallInterface(world.clone()),
            firmware: firmware::FirmwareInterface(world.clone()),
            plugins: plugins::PluginsInterface(world.clone()),
            releases: releases::ReleasesInterface(world.clone()),
            makers: makers::MakersInterface(world.clone()),
            name_filters: name_filters::NameFiltersInterface(world.clone()),
            speed_tests: speed_tests::SpeedTestsInterface(world),
        }
    }
}

/// A connection to a running simulator's control socket.
pub async fn connect(endpoint: &Endpoint) -> Result<Connection, String> {
    let socket = endpoint
        .connect()
        .await
        .map_err(|e| format!("no simulator answers on {endpoint}: {e}. Start one with `wrenway-sim`."))?;
    Ok(Connection::new(socket))
}
