//! `org.wrenway.simulator.Areas`: what the core handed the simulator.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{
    AccessGroup, Alarm, Dhcp, GroupRateLimit, InternetOff, InternetOffGroup, Networks, RateLimits, Reachability,
};

use crate::world::{Areas, World};

pub struct AreasInterface(pub Arc<World>);

/// The desired state the core last handed each area; an area it hasn't handed over is null.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Shown {
    pub areas: Areas,
}

#[zlink::interface(
    "org.wrenway.simulator.Areas",
    types = [Networks, Reachability, AccessGroup, RateLimits, GroupRateLimit, Dhcp, InternetOff, InternetOffGroup, Alarm]
)]
impl AreasInterface {
    /// The desired state the core last handed each area.
    async fn show(&self) -> Shown {
        Shown { areas: self.0.areas() }
    }
}

#[zlink::proxy("org.wrenway.simulator.Areas")]
pub trait AreasProxy {
    async fn show(&mut self) -> zlink::Result<Result<Shown, ()>>;
}
