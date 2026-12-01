//! `org.wrenway.simulator.Clock`: the simulated box's clock. The box runs on UTC: the time zone is
//! the core's, saved with the admin password.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::ClockReading;

use crate::world::World;

pub struct ClockInterface(pub Arc<World>);

/// The simulated clock, as the core reads it.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Read {
    pub clock: ClockReading,
}

#[zlink::interface("org.wrenway.simulator.Clock", types = [ClockReading])]
impl ClockInterface {
    /// Sets the clock, and tells the core at once, as a box whose clock NTP set: `now` is where the
    /// clock jumps to and runs on from, as RFC 3339 (`2030-01-07T20:59:30-05:00`), or as a time
    /// without an offset, which is UTC, as the box runs on (`2030-01-07T20:59:30`). Left out, it
    /// only reads the clock.
    async fn set(&self, now: Option<String>) -> Result<Read, ClockError> {
        let Some(text) = now else {
            return Ok(Read { clock: self.0.clock() });
        };
        let at = parse(&text).ok_or(ClockError::InvalidTime { now: text })?;
        let clock = self.0.set_clock(at);
        println!("the clock was set: {}", serde_json::to_string(&clock).unwrap_or_default());
        Ok(Read { clock })
    }
}

/// `text` as a moment: RFC 3339 with its offset, or a time without one, in UTC.
fn parse(text: &str) -> Option<jiff::Timestamp> {
    if let Ok(at) = text.parse::<jiff::Timestamp>() {
        return Some(at);
    }
    let utc: jiff::civil::DateTime = text.parse().ok()?;
    Some(utc.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp())
}

#[zlink::proxy("org.wrenway.simulator.Clock")]
pub trait ClockProxy {
    async fn set(&mut self, now: Option<&str>) -> zlink::Result<Result<Read, ClockError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Clock")]
pub enum ClockError {
    /// Not a time: write it as RFC 3339 (`2030-01-07T20:59:30Z`), or without an offset, in UTC
    /// (`2030-01-07T20:59:30`).
    InvalidTime { now: String },
}
