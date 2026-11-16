use serde::{Deserialize, Serialize};

/// A moment by the HAL's clock, such as when a port got its lease. On the socket it is RFC 3339
/// text (`2030-01-01T00:00:00Z`).
///
/// It wraps `jiff::Timestamp` only so that zlink can describe it in the interface: zlink knows
/// how to describe its own types and ours, but not jiff's, and Rust lets us teach it only about a
/// type of our own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Time(pub jiff::Timestamp);

impl zlink::introspect::Type for Time {
    const TYPE: &'static zlink::idl::Type<'static> = &zlink::idl::Type::String;
}

impl From<jiff::Timestamp> for Time {
    fn from(t: jiff::Timestamp) -> Self {
        Time(t)
    }
}

/// A reading of the HAL's clock: the time now, and the time zone the box tells the time of day in.
///
/// The core works out everything that depends on the time of day, such as a schedule's blocks, in
/// the box's wall-clock time: "21:00" is 21:00 in this zone, before and after a DST change. The zone
/// comes from the HAL with the time, so a test that drives the clock drives the zone too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct ClockReading {
    // The time now, by the HAL's clock.
    pub now: Time,
    // The box's time zone, by its name in the IANA time zone database, such as "Europe/Paris", or
    // "UTC".
    pub zone: String,
}

impl ClockReading {
    /// The reading as a time in its zone. Fails when the zone isn't one the time zone database
    /// knows, since then nobody can tell what time of day it is.
    pub fn zoned(&self) -> Result<jiff::Zoned, crate::HalError> {
        let zone = jiff::tz::TimeZone::get(&self.zone).map_err(|e| {
            crate::HalError::Failed(format!("the HAL's clock names the time zone {:?}: {e}", self.zone))
        })?;
        Ok(self.now.0.to_zoned(zone))
    }
}
