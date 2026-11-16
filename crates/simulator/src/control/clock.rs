//! `org.wrenway.simulator.Clock`: the simulated box's clock and time zone.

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
    /// Sets the clock, and tells the core at once, as a box whose clock NTP set: `now` (left out:
    /// it stays) is where the clock jumps to and runs on from, as RFC 3339
    /// (`2030-01-07T20:59:30-05:00`), or as a time on the wall in the box's time zone
    /// (`2030-01-07T20:59:30`); `zone` (left out: it stays) is the time zone the box tells the time
    /// in from now on, by its IANA name. With neither, it only reads the clock.
    async fn set(&self, now: Option<String>, zone: Option<String>) -> Result<Read, ClockError> {
        if now.is_none() && zone.is_none() {
            return Ok(Read { clock: self.0.clock() });
        }
        let zone_now = zone.clone().unwrap_or_else(|| self.0.clock().zone);
        if jiff::tz::TimeZone::get(&zone_now).is_err() {
            return Err(ClockError::UnknownZone { zone: zone_now });
        }
        let at = match now {
            Some(text) => Some(parse(&text, &zone_now).ok_or(ClockError::InvalidTime { now: text })?),
            None => None,
        };
        let clock = self.0.set_clock(at, zone).map_err(|_| ClockError::UnknownZone { zone: zone_now })?;
        println!("the clock was set: {}", serde_json::to_string(&clock).unwrap_or_default());
        Ok(Read { clock })
    }
}

/// `text` as a moment: RFC 3339 with its offset, or a time on the wall in `zone`.
fn parse(text: &str, zone: &str) -> Option<jiff::Timestamp> {
    if let Ok(at) = text.parse::<jiff::Timestamp>() {
        return Some(at);
    }
    let wall: jiff::civil::DateTime = text.parse().ok()?;
    Some(wall.to_zoned(jiff::tz::TimeZone::get(zone).ok()?).ok()?.timestamp())
}

#[zlink::proxy("org.wrenway.simulator.Clock")]
pub trait ClockProxy {
    async fn set(&mut self, now: Option<&str>, zone: Option<&str>) -> zlink::Result<Result<Read, ClockError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Clock")]
pub enum ClockError {
    /// Not a time: write it as RFC 3339 (`2030-01-07T20:59:30Z`), or as a time on the wall
    /// (`2030-01-07T20:59:30`).
    InvalidTime { now: String },
    /// Not a time zone the time zone database knows, such as `America/New_York` or `UTC`.
    UnknownZone { zone: String },
}
