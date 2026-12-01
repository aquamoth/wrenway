//! `org.wrenway.simulator.Clock`: the simulated box's clock, and how long ago the box booted. The box
//! runs on UTC: the time zone is the core's, saved with the admin password.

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
    /// only reads the clock. `since_boot` is how long ago the box booted, from now on, which runs on
    /// from there: a duration, such as `90s`, `2m` or `PT2M`; the core hears it at once too. A real
    /// box's time since boot never jumps: this is how a test makes it pass, or makes the box as if it
    /// had just started.
    async fn set(&self, now: Option<String>, since_boot: Option<String>) -> Result<Read, ClockError> {
        let at = now.map(|text| parse(&text).ok_or(ClockError::InvalidTime { now: text })).transpose()?;
        let since_boot = since_boot
            .map(|text| match text.parse::<jiff::SignedDuration>() {
                Ok(d) if !d.is_negative() => Ok(d),
                _ => Err(ClockError::InvalidDuration { since_boot: text }),
            })
            .transpose()?;
        let mut clock = self.0.clock();
        if let Some(at) = at {
            clock = self.0.set_clock(at);
            println!("the clock was set: {}", serde_json::to_string(&clock).unwrap_or_default());
        }
        if let Some(since_boot) = since_boot {
            clock = self.0.set_since_boot(since_boot);
            println!("the time since boot was set: {}", serde_json::to_string(&clock).unwrap_or_default());
        }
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
    async fn set(&mut self, now: Option<&str>, since_boot: Option<&str>) -> zlink::Result<Result<Read, ClockError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Clock")]
pub enum ClockError {
    /// Not a time: write it as RFC 3339 (`2030-01-07T20:59:30Z`), or without an offset, in UTC
    /// (`2030-01-07T20:59:30`).
    InvalidTime { now: String },
    /// Not a duration: write it as `90s`, `2m`, `1h 5m` or `PT2M`, and not below zero.
    InvalidDuration { since_boot: String },
}
