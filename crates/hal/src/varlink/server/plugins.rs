use std::sync::Arc;

use crate::{Hal, HalError, PluginRun, Plugins};

pub(super) struct PluginsInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Plugins", types = [Plugins, PluginRun])]
impl PluginsInterface {
    /// Converge the plugins to this whole desired state. It answers at once; what comes of it is a
    /// `plugins` observation.
    async fn apply(&self, desired: Plugins) -> Result<(), PluginsError> {
        self.0.apply_plugins(desired).await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Plugins")]
pub(super) enum PluginsError {
    Failed { message: String },
}

impl From<HalError> for PluginsError {
    fn from(e: HalError) -> Self {
        PluginsError::Failed { message: e.to_string() }
    }
}
