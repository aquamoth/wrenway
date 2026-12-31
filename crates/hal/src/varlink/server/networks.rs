use std::sync::Arc;

use serde::Serialize;

use crate::{GroupNetwork, Hal, HalError, Networks, PortCounters};

pub(super) struct NetworksInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Networks", types = [Networks, GroupNetwork, PortCounters])]
impl NetworksInterface {
    /// Serve setup or the household network on the router's own radio, the household's by the rules of
    /// `country` (ISO 3166-1, two capital letters) once there is one; with `on_screen`, shown on the
    /// box's screen as a QR code that joins it; without `on_router`, for the screen alone.
    async fn apply_wifi(
        &self,
        name: Option<String>,
        password: Option<String>,
        country: Option<String>,
        on_screen: bool,
        on_router: bool,
    ) -> Result<(), NetworksError> {
        self.0.apply_wifi(name, password, country, on_screen, on_router).await.map_err(Into::into)
    }

    /// Converge the networks to this whole desired state.
    async fn apply(&self, desired: Networks) -> Result<(), NetworksError> {
        self.0.apply_networks(desired).await.map_err(Into::into)
    }

    /// Drop the link of `port`, a port the DHCP server serves, for 2 seconds, so that the one device
    /// cabled to it asks for an address again. It answers once the link is down.
    async fn bounce_port(&self, port: u32) -> Result<(), NetworksError> {
        self.0.bounce_port(port).await.map_err(Into::into)
    }

    /// Take `hardware_address` off the box's own Wi-Fi, so that the device joins again and asks for an
    /// address again. It answers once the radio was told.
    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), NetworksError> {
        self.0.drop_from_wifi(hardware_address).await.map_err(Into::into)
    }

    /// Each port's byte counters now, lowest port first: every port whose NIC is there.
    async fn counters(&self) -> Result<CountersReply, NetworksError> {
        Ok(CountersReply { ports: self.0.port_counters().await? })
    }
}

/// Each port's byte counters, as [`Hal::port_counters`] tells them.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct CountersReply {
    // Each port whose NIC is there, lowest first.
    ports: Vec<PortCounters>,
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Networks")]
pub(super) enum NetworksError {
    Failed { message: String },
}

impl From<HalError> for NetworksError {
    fn from(e: HalError) -> Self {
        NetworksError::Failed { message: e.to_string() }
    }
}
