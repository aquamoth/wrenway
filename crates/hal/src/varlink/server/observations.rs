use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use zlink::Reply;

use crate::{Hal, HalError, Lease, Observation};

pub(super) struct ObservationsInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Observations", types = [Observation, Lease])]
impl ObservationsInterface {
    /// The observation stream: first what the HAL knows now, then each new thing as it happens.
    /// Call it with `more`; it ends only when the HAL goes away.
    #[zlink(more)]
    async fn observe(
        &self,
        more: bool,
    ) -> impl Stream<Item = Result<Reply<Observation>, ObservationsError>> + Unpin + use<> {
        let _ = more;
        match self.0.observe().await {
            Ok(stream) => stream.map(|o| Ok(Reply::new(Some(o)).set_continues(Some(true)))).boxed(),
            Err(e) => futures_util::stream::iter([Err(e.into())]).boxed(),
        }
    }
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
