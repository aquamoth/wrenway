use std::sync::Arc;

use crate::{GroupRateLimit, Hal, HalError, RateLimits};

pub(super) struct RateLimitsInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.RateLimits", types = [RateLimits, GroupRateLimit])]
impl RateLimitsInterface {
    /// Converge the rate limits to this whole desired state.
    async fn apply(&self, desired: RateLimits) -> Result<(), RateLimitsError> {
        self.0.apply_rate_limits(desired).await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.RateLimits")]
pub(super) enum RateLimitsError {
    Failed { message: String },
}

impl From<HalError> for RateLimitsError {
    fn from(e: HalError) -> Self {
        RateLimitsError::Failed { message: e.to_string() }
    }
}
