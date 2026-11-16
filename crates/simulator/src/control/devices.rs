//! `org.wrenway.simulator.Devices`: devices on the simulated network.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{Lease, Presence};

use crate::world::World;

pub struct DevicesInterface(pub Arc<World>);

/// The lease a device got.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Leased {
    pub lease: Lease,
}

/// Whether a device is on the network now, as the simulator reported it.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Present {
    pub presence: Presence,
}

#[zlink::interface("org.wrenway.simulator.Devices", types = [Lease, Presence])]
impl DevicesInterface {
    /// A device asks the appliance for an address (DHCPv4) and gets a lease, which the simulator
    /// reports to the core. The device is on the network from then on, which it reports too.
    async fn lease(&self, hardware_address: String, hostname: Option<String>) -> Result<Leased, DevicesError> {
        let hardware_address =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        let lease = self.0.lease(hardware_address, hostname);
        println!("reported lease: {}", serde_json::to_string(&lease).unwrap_or_default());
        Ok(Leased { lease })
    }

    /// A device leaves the network, which the simulator reports to the core: it is offline. It
    /// comes back by asking for an address again.
    async fn leave(&self, hardware_address: String) -> Result<Present, DevicesError> {
        let normalised = normalise(&hardware_address)
            .ok_or_else(|| DevicesError::InvalidHardwareAddress { hardware_address: hardware_address.clone() })?;
        let presence = self.0.leave(normalised).ok_or(DevicesError::NoSuchDevice { hardware_address })?;
        println!("reported presence: {}", serde_json::to_string(&presence).unwrap_or_default());
        Ok(Present { presence })
    }
}

#[zlink::proxy("org.wrenway.simulator.Devices")]
pub trait DevicesProxy {
    async fn lease(
        &mut self,
        hardware_address: &str,
        hostname: Option<&str>,
    ) -> zlink::Result<Result<Leased, DevicesError>>;
    async fn leave(&mut self, hardware_address: &str) -> zlink::Result<Result<Present, DevicesError>>;
}

/// `02:00:00:00:00:0A` becomes `02:00:00:00:00:0a`, the form the contract uses.
fn normalise(address: &str) -> Option<String> {
    let parts: Vec<&str> = address.split(':').collect();
    let valid = parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
    valid.then(|| parts.join(":").to_ascii_lowercase())
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Devices")]
pub enum DevicesError {
    /// The hardware address isn't six pairs of hex digits.
    InvalidHardwareAddress { hardware_address: String },
    /// No device with this hardware address has asked for an address yet.
    NoSuchDevice { hardware_address: String },
}
