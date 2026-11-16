use std::sync::Arc;

use crate::{Hal, HalError, Networks};

pub(super) struct NetworksInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Networks", types = [Networks])]
impl NetworksInterface {
    /// Converge the networks to this whole desired state.
    async fn apply(&self, desired: Networks) -> Result<(), NetworksError> {
        self.0.apply_networks(desired).await.map_err(Into::into)
    }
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
