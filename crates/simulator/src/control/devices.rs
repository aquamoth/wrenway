//! `org.wrenway.simulator.Devices`: devices on the simulated network.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::Lease;

use crate::world::World;

pub struct DevicesInterface(pub Arc<World>);

/// The lease a device got.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Leased {
    pub lease: Lease,
}

#[zlink::interface("org.wrenway.simulator.Devices", types = [Lease])]
impl DevicesInterface {
    /// A device asks the appliance for an address (DHCPv4) and gets a lease, which the simulator
    /// reports to the core. Without an IP address, it gets the next free one.
    async fn lease(
        &self,
        hardware_address: String,
        hostname: Option<String>,
        ip_address: Option<String>,
    ) -> Result<Leased, DevicesError> {
        let hardware_address =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        let lease = self.0.lease(hardware_address, hostname, ip_address);
        println!("reported lease: {}", serde_json::to_string(&lease).unwrap_or_default());
        Ok(Leased { lease })
    }
}

#[zlink::proxy("org.wrenway.simulator.Devices")]
pub trait DevicesProxy {
    async fn lease(
        &mut self,
        hardware_address: &str,
        hostname: Option<&str>,
        ip_address: Option<&str>,
    ) -> zlink::Result<Result<Leased, DevicesError>>;
}

/// `02-00-00-00-00-0A` or `02:00:00:00:00:0a` becomes `02:00:00:00:00:0a`.
fn normalise(address: &str) -> Option<String> {
    let parts: Vec<&str> = address.split([':', '-']).collect();
    let valid = parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
    valid.then(|| parts.join(":").to_ascii_lowercase())
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Devices")]
pub enum DevicesError {
    /// The hardware address isn't six pairs of hex digits.
    InvalidHardwareAddress { hardware_address: String },
}
