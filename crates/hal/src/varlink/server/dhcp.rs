use std::sync::Arc;

use crate::{Dhcp, DhcpGroup, DhcpReservation, Hal, HalError};

pub(super) struct DhcpInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Dhcp", types = [Dhcp, DhcpGroup, DhcpReservation])]
impl DhcpInterface {
    /// Converge the DHCP server to this whole desired state.
    async fn apply(&self, desired: Dhcp) -> Result<(), DhcpError> {
        self.0.apply_dhcp(desired).await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Dhcp")]
pub(super) enum DhcpError {
    Failed { message: String },
}

impl From<HalError> for DhcpError {
    fn from(e: HalError) -> Self {
        DhcpError::Failed { message: e.to_string() }
    }
}
