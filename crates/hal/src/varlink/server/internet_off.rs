use std::sync::Arc;

use crate::{Hal, HalError, InternetOff, InternetOffGroup};

pub(super) struct InternetOffInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.InternetOff", types = [InternetOff, InternetOffGroup])]
impl InternetOffInterface {
    /// Converge internet off to this whole desired state.
    async fn apply(&self, desired: InternetOff) -> Result<(), InternetOffError> {
        self.0.apply_internet_off(desired).await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.InternetOff")]
pub(super) enum InternetOffError {
    Failed { message: String },
}

impl From<HalError> for InternetOffError {
    fn from(e: HalError) -> Self {
        InternetOffError::Failed { message: e.to_string() }
    }
}
