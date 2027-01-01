use std::sync::Arc;

use futures_util::{Stream, StreamExt, stream};
use serde::Serialize;
use zlink::Reply;

use crate::{Hal, HalError, PluginRun, Plugins};

pub(super) struct PluginsInterface(pub(super) Arc<dyn Hal>);

/// The end of a call that takes its time.
#[derive(Debug, Serialize, zlink::introspect::CustomType)]
pub(super) struct PluginDataDone {
    done: bool,
}

#[zlink::interface("org.wrenway.hal.Plugins", types = [Plugins, PluginRun, PluginDataDone])]
impl PluginsInterface {
    /// Converge the plugins to this whole desired state. It answers at once; what comes of it is a
    /// `plugins` observation.
    async fn apply(&self, desired: Plugins) -> Result<(), PluginsError> {
        self.0.apply_plugins(desired).await.map_err(Into::into)
    }

    /// Write all that the plugin `id` keeps into the empty file `file`, as a tar. Call it with `more`: it
    /// answers once that is done, however long it takes, and holds up no other call.
    #[zlink(more)]
    async fn save_data(
        &self,
        more: bool,
        id: String,
        file: String,
    ) -> impl Stream<Item = Result<Reply<PluginDataDone>, PluginsError>> + Unpin + use<> {
        let _ = more;
        let hal = self.0.clone();
        once(async move { hal.save_plugin_data(&id, &file).await })
    }

    /// Put what `save_data` wrote into `file` in place of all that the plugin `id` keeps. Call it with
    /// `more`, as `save_data`.
    #[zlink(more)]
    async fn restore_data(
        &self,
        more: bool,
        id: String,
        file: String,
    ) -> impl Stream<Item = Result<Reply<PluginDataDone>, PluginsError>> + Unpin + use<> {
        let _ = more;
        let hal = self.0.clone();
        once(async move { hal.restore_plugin_data(&id, &file).await })
    }
}

/// The one answer of `work`, which is done as the stream is read.
fn once(
    work: impl Future<Output = Result<(), HalError>> + Send + 'static,
) -> stream::BoxStream<'static, Result<Reply<PluginDataDone>, PluginsError>> {
    let answer = async move {
        work.await?;
        Ok(Reply::new(Some(PluginDataDone { done: true })).set_continues(Some(false)))
    };
    stream::once(answer).boxed()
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
