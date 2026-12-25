use std::sync::Arc;

use serde::Serialize;

use crate::{DeviceCounters, Hal, HalError, ServerCounters};

pub(super) struct CountersInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Counters", types = [DeviceCounters, ServerCounters])]
impl CountersInterface {
    /// Each device's bytes to and from the internet since the box started, by hardware address and
    /// then by the access group its traffic passed as.
    async fn devices(&self) -> Result<DevicesReply, CountersError> {
        Ok(DevicesReply { devices: self.0.device_counters().await? })
    }

    /// What each device carried to and from each server on the internet since this was last asked, in
    /// the access groups whose sites are counted.
    async fn servers(&self) -> Result<ServersReply, CountersError> {
        Ok(ServersReply { servers: self.0.server_counters().await? })
    }
}

/// Each device's byte counts, as [`Hal::device_counters`] tells them.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct DevicesReply {
    // Each device that used the internet, once for each group its traffic passed as.
    devices: Vec<DeviceCounters>,
}

/// What [`Hal::server_counters`] tells.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct ServersReply {
    // Each device, group and server that carried anything.
    servers: Vec<ServerCounters>,
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Counters")]
pub(super) enum CountersError {
    Failed { message: String },
}

impl From<HalError> for CountersError {
    fn from(e: HalError) -> Self {
        CountersError::Failed { message: e.to_string() }
    }
}
