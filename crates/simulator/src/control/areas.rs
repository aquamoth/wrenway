//! `org.wrenway.simulator.Areas`: what the core handed the simulator.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{
    AccessGroup, Alarm, Dhcp, GroupRateLimit, InternetOff, InternetOffGroup, Networks, RateLimits, Reachability,
};

use super::snmp::Answering;
use crate::world::{Areas, World};

pub struct AreasInterface(pub Arc<World>);

/// The desired state the core last handed each area (an area it hasn't handed over is null), and
/// what answers SNMP on the simulated network.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Shown {
    pub areas: Areas,
    pub snmp: Vec<Answering>,
}

#[zlink::interface(
    "org.wrenway.simulator.Areas",
    types = [Networks, Reachability, AccessGroup, RateLimits, GroupRateLimit, Dhcp, InternetOff, InternetOffGroup, Alarm, Answering]
)]
impl AreasInterface {
    /// The desired state the core last handed each area, and what answers SNMP.
    async fn show(&self) -> Shown {
        Shown { areas: self.0.areas(), snmp: self.0.answering_snmp() }
    }
}

#[zlink::proxy("org.wrenway.simulator.Areas")]
pub trait AreasProxy {
    async fn show(&mut self) -> zlink::Result<Result<Shown, ()>>;
}
