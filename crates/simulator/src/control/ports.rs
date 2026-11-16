//! `org.wrenway.simulator.Ports`: what is on the far end of each of the appliance's ports.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{Upstream, UpstreamLease};

use crate::world::World;

pub struct PortsInterface(pub Arc<World>);

/// What the port sees upstream now, as the simulator reported it to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Reported {
    pub upstream: Upstream,
}

#[zlink::interface("org.wrenway.simulator.Ports", types = [Upstream, UpstreamLease])]
impl PortsInterface {
    /// A cable to an upstream (a modem, or another router) is in this port, and its DHCP server
    /// gives the appliance a lease. `internet` (false when left out): whether the internet comes
    /// through it.
    async fn upstream(&self, port: u32, internet: Option<bool>) -> Result<Reported, PortsError> {
        check_port(port)?;
        Ok(self.reported(self.0.upstream(port, internet.unwrap_or(false))))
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
}

impl PortsInterface {
    fn reported(&self, upstream: Upstream) -> Reported {
        println!("reported upstream: {}", serde_json::to_string(&upstream).unwrap_or_default());
        Reported { upstream }
    }
}

#[zlink::proxy("org.wrenway.simulator.Ports")]
pub trait PortsProxy {
    async fn upstream(&mut self, port: u32, internet: Option<bool>) -> zlink::Result<Result<Reported, PortsError>>;
    async fn unplug(&mut self, port: u32) -> zlink::Result<Result<Reported, PortsError>>;
    async fn internet(&mut self, port: u32, up: bool) -> zlink::Result<Result<Reported, PortsError>>;
}

/// The ports the simulator knows: numbered as printed on a box, from 1, and few enough that each
/// gets a documentation address of its own (198.51.100.101 to .254).
const PORTS: std::ops::RangeInclusive<u32> = 1..=154;

fn check_port(port: u32) -> Result<(), PortsError> {
    if PORTS.contains(&port) { Ok(()) } else { Err(PortsError::InvalidPort { port }) }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Ports")]
pub enum PortsError {
    /// The simulator numbers ports from 1 to 154.
    InvalidPort { port: u32 },
    /// The port has no upstream, so there is no internet beyond it to come up or go down.
    NoUpstream { port: u32 },
}
