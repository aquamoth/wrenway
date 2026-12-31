use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use serde::Serialize;
use zlink::Reply;

use crate::{
    Announced, AnnouncedKind, ClockReading, DhcpClient, Drift, DroppedVlan, DroppedVlans, Hal, HalError, Heard,
    HeardAddress, HeldAddress, HeldAddresses, Lease, LldpCapability, LldpNeighbour, LldpNeighbours, MobileConnection,
    MobileConnections, Observation, PluginActivity, PluginOnDisk, PluginRefusal, PluginState, PluginStates, PortSpeed,
    Presence, RadiusRequest, Upstream, UpstreamLease, VlanServer, VlanServers,
};

pub(super) struct ObservationsInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Observations", types = [Observation, Announced, AnnouncedKind, Lease, DhcpClient, Upstream, UpstreamLease, Presence, ClockReading, Drift, Heard, HeardAddress, PortSpeed, RadiusRequest, DroppedVlans, DroppedVlan, LldpNeighbours, LldpNeighbour, LldpCapability, HeldAddresses, HeldAddress, VlanServers, VlanServer, PluginStates, PluginState, PluginOnDisk, PluginActivity, PluginRefusal, MobileConnections, MobileConnection])]
impl ObservationsInterface {
    /// The observation stream: first what the HAL knows now, then each new thing as it happens.
    /// Call it with `more`. It ends when the HAL goes away, or with an error when the HAL ends it
    /// (an observer that fell behind): observe again.
    #[zlink(more)]
    async fn observe(
        &self,
        more: bool,
    ) -> impl Stream<Item = Result<Reply<Observation>, ObservationsError>> + Unpin + use<> {
        // zlink hands every streaming method the call's `more` flag; this stream is the same either
        // way. `use<>` above says the stream borrows nothing from `self`, so it can go on after this
        // method returns, for as long as the core keeps listening.
        let _ = more;
        match self.0.observe().await {
            // Every reply says more is coming, so when the HAL ends the stream the core is told so with
            // an error: a stream that just stopped would leave it waiting for ever.
            Ok(stream) => stream
                .map(|o| Ok(Reply::new(Some(o)).set_continues(Some(true))))
                .chain(futures_util::stream::once(async {
                    Err(ObservationsError::Failed {
                        message: "the HAL ended the observation stream; observe again".into(),
                    })
                }))
                .boxed(),
            Err(e) => futures_util::stream::iter([Err(e.into())]).boxed(),
        }
    }

    /// What the HAL has heard on the box's ports so far, as its latest `heard` observation says:
    /// nobody while it doesn't listen yet. The core asks it as it connects, before it hands any area.
    async fn heard_now(&self) -> Result<HeardReply, ObservationsError> {
        let Heard { addresses, box_address, phones, upstream } = self.0.heard_now().await?;
        Ok(HeardReply { addresses, box_address, phones, upstream })
    }
}

/// Every hardware address the HAL has heard, as [`Heard`] carries them.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct HeardReply {
    // Each hardware address heard, in the order the HAL first heard them, with the port a frame
    // from it last came in on, none on the box's own Wi-Fi.
    addresses: Vec<HeardAddress>,
    // The box's own hardware address on the LAN, once it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    box_address: Option<String>,
    // The phones plugged in, and what each port and each phone sees upstream; none with no phone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    phones: Vec<MobileConnection>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    upstream: Vec<Upstream>,
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Observations")]
pub(super) enum ObservationsError {
    Failed { message: String },
}

impl From<HalError> for ObservationsError {
    fn from(e: HalError) -> Self {
        ObservationsError::Failed { message: e.to_string() }
    }
}
