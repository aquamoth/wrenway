use std::sync::Arc;

use crate::{Hal, HalError};

pub(super) struct SystemInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.System")]
impl SystemInterface {
    /// The OS's part of a factory reset: erase what the OS keeps of the household (the DHCP
    /// server's leases, the logs). The core erases its own store and certificate.
    async fn factory_reset(&self) -> Result<(), SystemError> {
        self.0.factory_reset().await.map_err(Into::into)
    }

    /// Turn the box off. It answers once the box has started going down.
    async fn power_off(&self) -> Result<(), SystemError> {
        self.0.power_off().await.map_err(Into::into)
    }

    /// Restart the box. It answers once the box has started going down.
    async fn reboot(&self) -> Result<(), SystemError> {
        self.0.reboot().await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.System")]
pub(super) enum SystemError {
    Failed { message: String },
}

impl From<HalError> for SystemError {
    fn from(e: HalError) -> Self {
        SystemError::Failed { message: e.to_string() }
    }
}
