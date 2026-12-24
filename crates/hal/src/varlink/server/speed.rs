use std::sync::Arc;

use futures_util::{Stream, StreamExt, stream::BoxStream};
use zlink::Reply;

use crate::{Hal, HalError, SpeedPhase, SpeedProgress};

pub(super) struct SpeedInterface(pub(super) Arc<dyn Hal>);

/// What a test streams, as replies.
type Replies = BoxStream<'static, Result<Reply<SpeedProgress>, SpeedError>>;

#[zlink::interface("org.wrenway.hal.Speed", types = [SpeedProgress, SpeedPhase])]
impl SpeedInterface {
    /// Measures the internet over the WAN: the delay, then the download, then the upload. Call it
    /// with `more`: it streams how fast it runs. It fills the line, and stops as the caller hangs up.
    #[zlink(more)]
    async fn internet(
        &self,
        more: bool,
    ) -> impl Stream<Item = Result<Reply<SpeedProgress>, SpeedError>> + Unpin + use<> {
        // Streamed either way: see `observe`.
        let _ = more;
        replies(self.0.internet_speed().await)
    }

    /// Measures one direction to the iperf3 server at `address`:`port` on the box's own side: from it
    /// with `upload`, toward it without. Call it with `more`, as `Internet`.
    #[zlink(more)]
    async fn node(
        &self,
        more: bool,
        address: String,
        port: u16,
        upload: bool,
    ) -> impl Stream<Item = Result<Reply<SpeedProgress>, SpeedError>> + Unpin + use<> {
        let _ = more;
        replies(self.0.node_speed(&address, port, upload).await)
    }
}

/// What a test `started` streams, as replies that end the call: the box runs on after a test, unlike
/// after an install, so a last reply with nothing in it says it is over. After an error none follows.
fn replies(started: Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError>) -> Replies {
    let stream = started.unwrap_or_else(|e| futures_util::stream::iter([Err(e)]).boxed());
    let ended = futures_util::stream::iter([None]);
    let replies = stream.map(Some).chain(ended).scan(false, |failed, item| {
        if *failed {
            return std::future::ready(None);
        }
        *failed = matches!(item, Some(Err(_)));
        std::future::ready(Some(match item {
            Some(Ok(progress)) => Ok(Reply::new(Some(progress)).set_continues(Some(true))),
            Some(Err(e)) => Err(e.into()),
            None => Ok(Reply::new(None)),
        }))
    });
    replies.boxed()
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Speed")]
pub(super) enum SpeedError {
    Failed { message: String },
}

impl From<HalError> for SpeedError {
    fn from(e: HalError) -> Self {
        SpeedError::Failed { message: e.to_string() }
    }
}
