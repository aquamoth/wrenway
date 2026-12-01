//! `org.wrenway.simulator.Areas`: what the core handed the simulator, and drift in it.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{
    AccessGroup, Alarm, Dhcp, Drift, GroupRateLimit, InternetOff, InternetOffGroup, Networks, RateLimits, Reachability,
};

use super::snmp::Answering;
use crate::world::{Areas, World};

/// What a drift can be in: each area by its hook's name, and the standing rules.
const DRIFT_AREAS: [&str; 6] = ["networks", "reachability", "internet_off", "rate_limits", "dhcp", "standing"];

pub struct AreasInterface(pub Arc<World>);

/// The desired state the core last handed each area (an area it hasn't handed over is null), what
/// answers SNMP on the simulated network, and how many times the box restarted.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Shown {
    pub areas: Areas,
    pub snmp: Vec<Answering>,
    // How many times the box restarted since the simulator started.
    pub reboots: u32,
}

/// The drift the simulator reported to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Reported {
    pub drift: Drift,
}

#[zlink::interface(
    "org.wrenway.simulator.Areas",
    types = [Networks, Reachability, AccessGroup, RateLimits, GroupRateLimit, Dhcp, InternetOff, InternetOffGroup, Alarm, Answering, Drift]
)]
impl AreasInterface {
    /// The desired state the core last handed each area, and what answers SNMP.
    async fn show(&self) -> Shown {
        Shown { areas: self.0.areas(), snmp: self.0.answering_snmp(), reboots: self.0.reboots() }
    }

    /// The HAL found `area` changed behind its back, as `detail` says, and put it back, or
    /// couldn't (`repaired`, true when left out). The core hears it at once; nothing else changes.
    async fn drift(&self, area: String, detail: String, repaired: Option<bool>) -> Result<Reported, AreasError> {
        if !DRIFT_AREAS.contains(&area.as_str()) {
            return Err(AreasError::InvalidArea { area });
        }
        let drift = self.0.drift(area, detail, repaired.unwrap_or(true));
        println!("reported drift: {}", serde_json::to_string(&drift).unwrap_or_default());
        Ok(Reported { drift })
    }
}

#[zlink::proxy("org.wrenway.simulator.Areas")]
pub trait AreasProxy {
    async fn show(&mut self) -> zlink::Result<Result<Shown, ()>>;
    async fn drift(
        &mut self,
        area: &str,
        detail: &str,
        repaired: Option<bool>,
    ) -> zlink::Result<Result<Reported, AreasError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Areas")]
pub enum AreasError {
    /// Drift is in an area, by its hook's name (`networks`, `reachability`, `internet_off`,
    /// `rate_limits`, `dhcp`), or in the standing rules (`standing`).
    InvalidArea { area: String },
}
