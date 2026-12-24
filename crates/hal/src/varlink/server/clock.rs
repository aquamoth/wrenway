use std::sync::Arc;

use serde::Serialize;

use crate::{Alarm, Hal, HalError};

pub(super) struct ClockInterface(pub(super) Arc<dyn Hal>);

/// A reading of the clock.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct Reading {
    // The time now, in RFC 3339 (`2030-01-01T00:00:00Z`).
    now: String,
    // How long ago the box booted, in milliseconds, by a clock no jump moves.
    since_boot_ms: u64,
    // Which boot this is: another at each start of the box.
    boot: String,
}

#[zlink::interface("org.wrenway.hal.Clock", types = [Alarm])]
impl ClockInterface {
    /// The time now, and how long ago the box booted. The box runs on UTC; the core keeps the time
    /// zone. The core reads the time only from here, never from its own OS.
    async fn now(&self) -> Result<Reading, ClockError> {
        let reading = self.0.now().await?;
        Ok(Reading { now: reading.now.0.to_string(), since_boot_ms: reading.since_boot_ms, boot: reading.boot })
    }

    /// When to wake the core next: once the clock reaches it, a clock reading on the observation
    /// stream. It replaces the alarm before it.
    async fn apply_alarm(&self, desired: Alarm) -> Result<(), ClockError> {
        self.0.apply_alarm(desired).await.map_err(Into::into)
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
