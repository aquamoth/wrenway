//! `org.wrenway.simulator.Areas`: what the core handed the simulator, and drift in it.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{
    AccessGroup, Alarm, Dhcp, DhcpGroup, DhcpReservation, Disk, Drift, GroupNetwork, GroupRateLimit, InternetOff,
    InternetOffGroup, NameInstead, Networks, PluginActivity, PluginOnDisk, PluginRefusal, PluginRun, PluginState,
    PluginStates, Plugins, Radius, RadiusDevice, RadiusRequest, RateLimits, Reachability,
};

use super::snmp::Answering;
use crate::world::{Areas, Disconnected, HandedNameFilter, HandedNameFilters, HandedWifi, World};

/// What a drift can be in: each area by its hook's name, and the standing rules.
const DRIFT_AREAS: [&str; 7] =
    ["networks", "reachability", "internet_off", "rate_limits", "dhcp", "radius", "standing"];

pub struct AreasInterface(pub Arc<World>);

/// The desired state the core last handed each area (an area it hasn't handed over is null), what
/// answers SNMP on the simulated network, and how many times the box restarted.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Shown {
    pub areas: Areas,
    pub snmp: Vec<Answering>,
    // How many times the box restarted since the simulator started.
    pub reboots: u32,
    // Every port the core had the box drop the link of, in order, since the simulator started.
    pub bounced: Vec<u32>,
    // Every RADIUS Disconnect the core had the box send, in order, since the simulator started.
    pub disconnected: Vec<Disconnected>,
    // Every device the core had the box take off its own Wi-Fi, by hardware address, in order, since
    // the simulator started.
    pub dropped_from_wifi: Vec<String>,
    // Whether the box runs live, from the install stick.
    pub live: bool,
    // The disks the HAL lists, while the box runs live: the stick, then each disk put in the box.
    pub disks: Vec<Disk>,
    // The disk the box was installed on, once it restarted from it.
    pub installed_on: Option<String>,
    // The plugins on the box, as its HAL tells them.
    pub plugin_states: Option<PluginStates>,
}

/// The drift the simulator reported to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Reported {
    pub drift: Drift,
}

/// The RADIUS request the simulator reported to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Asked {
    pub request: RadiusRequest,
}

#[zlink::interface(
    "org.wrenway.simulator.Areas",
    types = [Networks, GroupNetwork, HandedNameFilters, HandedNameFilter, NameInstead, Reachability, AccessGroup, RateLimits, GroupRateLimit, Dhcp, DhcpGroup, DhcpReservation, InternetOff, InternetOffGroup, Radius, RadiusDevice, Alarm, Answering, Drift, Disk, Disconnected, HandedWifi, RadiusRequest, Plugins, PluginRun, PluginStates, PluginState, PluginOnDisk, PluginActivity, PluginRefusal]
)]
impl AreasInterface {
    /// The desired state the core last handed each area, and what answers SNMP.
    async fn show(&self) -> Shown {
        Shown {
            areas: self.0.areas(),
            snmp: self.0.answering_snmp(),
            reboots: self.0.reboots(),
            bounced: self.0.bounced(),
            disconnected: self.0.disconnected(),
            dropped_from_wifi: self.0.dropped_from_wifi(),
            live: self.0.live(),
            disks: self.0.disks(),
            installed_on: self.0.installed_on(),
            plugin_states: self.0.plugins().map(|plugins| plugins.host.states()),
        }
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

    /// The switch or access point at `client` asked the box's RADIUS server for `hardware_address`,
    /// heard on its `port`, and was answered: the core hears the request at once. Refused unless
    /// `client` is one of the RADIUS area's clients the core last handed.
    async fn radius(&self, client: String, hardware_address: String, port: Option<u32>) -> Result<Asked, AreasError> {
        let request = self
            .0
            .radius_request(client, hardware_address, port)
            .map_err(|client| AreasError::NotAClient { client })?;
        println!("reported a RADIUS request: {}", serde_json::to_string(&request).unwrap_or_default());
        Ok(Asked { request })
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
    async fn radius(
        &mut self,
        client: &str,
        hardware_address: &str,
        port: Option<u32>,
    ) -> zlink::Result<Result<Asked, AreasError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Areas")]
pub enum AreasError {
    /// Drift is in an area, by its hook's name (`networks`, `reachability`, `internet_off`,
    /// `rate_limits`, `dhcp`, `radius`), or in the standing rules (`standing`).
    InvalidArea { area: String },
    /// Only the RADIUS area's clients are answered, so only their requests are reported.
    NotAClient { client: String },
}
