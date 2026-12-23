use std::sync::Arc;

use serde::Serialize;

use crate::{DeviceCounters, Hal, HalError};

pub(super) struct CountersInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Counters", types = [DeviceCounters])]
impl CountersInterface {
    /// Each device's bytes to and from the internet since the box started, by hardware address and
    /// then by the access group its traffic passed as.
    async fn devices(&self) -> Result<DevicesReply, CountersError> {
        Ok(DevicesReply { devices: self.0.device_counters().await? })
    }
}

/// Each device's byte counts, as [`Hal::device_counters`] tells them.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct DevicesReply {
    // Each device that used the internet, once for each group its traffic passed as.
    devices: Vec<DeviceCounters>,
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
