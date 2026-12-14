use std::sync::Arc;

use serde::Serialize;

use crate::{FactoryAnswer, Hal, HalError, Relay};

pub(super) struct FactoryInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Factory", types = [FactoryAnswer, Relay])]
impl FactoryInterface {
    /// The devices that answered an ARP request for `address` on the LAN untagged within about a
    /// second, each by its hardware address, with the port it was heard on.
    async fn probe(&self, address: String) -> Result<Answers, FactoryError> {
        Ok(Answers { answers: self.0.probe_factory(address).await? })
    }

    /// Where to connect for a TCP stream to `address:port` at `hardware_address` alone. Refused
    /// unless `hardware_address` answered for `address` in the latest probe of it.
    async fn open_relay(
        &self,
        hardware_address: String,
        address: String,
        port: u16,
    ) -> Result<RelayReply, FactoryError> {
        Ok(RelayReply { relay: self.0.relay(hardware_address, address, port).await? })
    }
}

/// The devices that answered a probe.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct Answers {
    // Each device that answered, by its hardware address, in the order it answered.
    answers: Vec<FactoryAnswer>,
}

/// Where the core connects.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct RelayReply {
    // The relay: a socket beside the HAL's own, or an address on the loopback.
    relay: Relay,
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Factory")]
pub(super) enum FactoryError {
    Failed { message: String },
}

impl From<HalError> for FactoryError {
    fn from(e: HalError) -> Self {
        FactoryError::Failed { message: e.to_string() }
    }
}
