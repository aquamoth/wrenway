//! `org.wrenway.simulator.Ports`: what is on the far end of each of the appliance's ports.

use std::{net::Ipv4Addr, sync::Arc};

use serde::{Deserialize, Serialize};
use wrenway_hal::{PortSpeed, Upstream, UpstreamLease};

use crate::world::{PORTS, World};

pub struct PortsInterface(pub Arc<World>);

/// What the port sees upstream now, as the simulator reported it to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Reported {
    pub upstream: Upstream,
}

/// What a port runs at now, as the simulator reported it to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Running {
    pub port_speed: PortSpeed,
}

#[zlink::interface("org.wrenway.simulator.Ports", types = [Upstream, UpstreamLease, PortSpeed])]
impl PortsInterface {
    /// A cable to an upstream (a modem, or another router) is in this port, and its DHCP server
    /// gives the appliance a lease. `internet` (false when left out): whether the internet comes
    /// through it. `address` (the port's own documentation address when left out): the leased
    /// IPv4 address, with the first address of its /24 as the gateway, such as one in the LAN
    /// subnet, to see the core pick another before Activate.
    async fn upstream(
        &self,
        port: u32,
        internet: Option<bool>,
        address: Option<String>,
    ) -> Result<Reported, PortsError> {
        check_port(port)?;
        let address = match address {
            Some(address) => Some(address.parse::<Ipv4Addr>().map_err(|_| PortsError::InvalidAddress { address })?),
            None => None,
        };
        Ok(self.reported(self.0.upstream(port, internet.unwrap_or(false), address)))
    }

    /// The cable on this port is pulled.
    async fn unplug(&self, port: u32) -> Result<Reported, PortsError> {
        check_port(port)?;
        Ok(self.reported(self.0.unplug(port)))
    }

    /// The internet beyond this port's upstream comes up or goes down.
    async fn internet(&self, port: u32, up: bool) -> Result<Reported, PortsError> {
        check_port(port)?;
        let upstream = self.0.internet(port, up).ok_or(PortsError::NoUpstream { port })?;
        Ok(self.reported(upstream))
    }

    /// This port runs at `speed_mbps` (left out: it has no link), and it and the far end both
    /// advertise every speed up to `can_mbps`, as a NIC tells (left out: the NIC tells none, as a
    /// virtual one). With `on`, it is that port of the switch with that hardware address the
    /// simulator runs (`org.wrenway.simulator.Snmp`) instead, whose agent tells its speed from then
    /// on; a switch tells no speeds it and the far end advertise, so `can_mbps` is left out.
    async fn speed(
        &self,
        port: u32,
        speed_mbps: Option<u32>,
        can_mbps: Option<u32>,
        on: Option<String>,
    ) -> Result<Running, PortsError> {
        if let Some(on) = on {
            let port_speed = self
                .0
                .set_item_speed(&on.to_ascii_lowercase(), port, speed_mbps)
                .ok_or(PortsError::NoSuchSwitchPort { on, port })?;
            println!("switch port speed: {}", serde_json::to_string(&port_speed).unwrap_or_default());
            return Ok(Running { port_speed });
        }
        check_port(port)?;
        let port_speed = self.0.set_speed(port, speed_mbps, can_mbps);
        println!("reported port speed: {}", serde_json::to_string(&port_speed).unwrap_or_default());
        Ok(Running { port_speed })
    }
}

impl PortsInterface {
    fn reported(&self, upstream: Upstream) -> Reported {
        println!("reported upstream: {}", serde_json::to_string(&upstream).unwrap_or_default());
        Reported { upstream }
    }
}

#[zlink::proxy("org.wrenway.simulator.Ports")]
pub trait PortsProxy {
    async fn upstream(
        &mut self,
        port: u32,
        internet: Option<bool>,
        address: Option<String>,
    ) -> zlink::Result<Result<Reported, PortsError>>;
    async fn unplug(&mut self, port: u32) -> zlink::Result<Result<Reported, PortsError>>;
    async fn internet(&mut self, port: u32, up: bool) -> zlink::Result<Result<Reported, PortsError>>;
    async fn speed(
        &mut self,
        port: u32,
        speed_mbps: Option<u32>,
        can_mbps: Option<u32>,
        on: Option<&str>,
    ) -> zlink::Result<Result<Running, PortsError>>;
}

fn check_port(port: u32) -> Result<(), PortsError> {
    if PORTS.contains(&port) { Ok(()) } else { Err(PortsError::InvalidPort { port }) }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Ports")]
pub enum PortsError {
    /// The simulated box has no such port: its ports are 1 to 4.
    InvalidPort { port: u32 },
    /// The port has no upstream, so there is no internet beyond it to come up or go down.
    NoUpstream { port: u32 },
    /// The address to lease isn't an IPv4 address.
    InvalidAddress { address: String },
    /// The simulator runs no switch with the hardware address `on`, or it has no such port.
    NoSuchSwitchPort { on: String, port: u32 },
}
