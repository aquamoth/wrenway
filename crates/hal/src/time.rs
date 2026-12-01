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

/// A reading of the HAL's clock: the time now, a moment and nothing more. The box runs on UTC and
/// has no time zone of its own: the core keeps the appliance's time zone, and works out everything
/// that depends on the time of day, such as a schedule's blocks, in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct ClockReading {
    // The time now, by the HAL's clock.
    pub now: Time,
}
