use std::sync::Arc;

use crate::{Hal, HalError, Radius, RadiusDevice};

pub(super) struct RadiusInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Radius", types = [Radius, RadiusDevice])]
impl RadiusInterface {
    /// Converge the RADIUS server to this whole desired state.
    async fn apply(&self, desired: Radius) -> Result<(), RadiusError> {
        self.0.apply_radius(desired).await.map_err(Into::into)
    }

    /// Send a RADIUS Disconnect-Request (RFC 5176) for `hardware_address` to `client`, one of the
    /// area's clients, signed with the area's secret. It answers once the request is sent.
    async fn disconnect(&self, client: String, hardware_address: String) -> Result<(), RadiusError> {
        self.0.radius_disconnect(client, hardware_address).await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Radius")]
pub(super) enum RadiusError {
    Failed { message: String },
}

impl From<HalError> for RadiusError {
    fn from(e: HalError) -> Self {
        RadiusError::Failed { message: e.to_string() }
    }
}
