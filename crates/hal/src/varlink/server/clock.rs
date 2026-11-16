use std::sync::Arc;

use serde::Serialize;

use crate::{Hal, HalError};

pub(super) struct ClockInterface(pub(super) Arc<dyn Hal>);

/// A reading of the clock.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct Reading {
    // The time now, in RFC 3339 (`2030-01-01T00:00:00Z`).
    now: String,
}

#[zlink::interface("org.wrenway.hal.Clock")]
impl ClockInterface {
    /// The time now. The core reads the time only from here, never from its own OS.
    async fn now(&self) -> Result<Reading, ClockError> {
        let now = self.0.now().await?;
        Ok(Reading { now: now.to_string() })
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Clock")]
pub(super) enum ClockError {
    Failed { message: String },
}

impl From<HalError> for ClockError {
    fn from(e: HalError) -> Self {
        ClockError::Failed { message: e.to_string() }
    }
}
