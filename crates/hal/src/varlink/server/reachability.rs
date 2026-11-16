use std::sync::Arc;

use crate::{AccessGroup, Hal, HalError, Reachability};

pub(super) struct ReachabilityInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Reachability", types = [Reachability, AccessGroup])]
impl ReachabilityInterface {
    /// Converge reachability to this whole desired state.
    async fn apply(&self, desired: Reachability) -> Result<(), ReachabilityError> {
        self.0.apply_reachability(desired).await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Reachability")]
pub(super) enum ReachabilityError {
    Failed { message: String },
}

impl From<HalError> for ReachabilityError {
    fn from(e: HalError) -> Self {
        ReachabilityError::Failed { message: e.to_string() }
    }
}
