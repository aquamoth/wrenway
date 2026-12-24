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

/// A reading of the HAL's clock: the time now, and how long ago the box booted. The box runs on UTC
/// and has no time zone of its own: the core keeps the appliance's time zone, and works out
/// everything that depends on the time of day, such as a schedule's blocks, in it.
///
/// The time now may jump (NTP sets a clock that was far off, someone sets it by hand); the time
/// since boot never does, so it is what tells how long the box has been up whatever the clock did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct ClockReading {
    // The time now, by the HAL's clock.
    pub now: Time,
    // How long ago the box booted, in milliseconds, by a clock that no jump moves and that runs on
    // while the box sleeps (on Linux, CLOCK_BOOTTIME).
    #[serde(default)]
    pub since_boot_ms: u64,
    // Which boot this is: another at each start of the box, the same until the next (on Linux, the kernel's
    // boot id). Empty from a HAL that can't tell.
    #[serde(default)]
    pub boot: String,
}

impl ClockReading {
    /// A reading at `now`, `since_boot` after the box booted, by a HAL that can't tell which boot it is.
    pub fn new(now: jiff::Timestamp, since_boot: jiff::SignedDuration) -> Self {
        let since_boot_ms = u64::try_from(since_boot.as_millis()).unwrap_or(0);
        ClockReading { now: Time(now), since_boot_ms, boot: String::new() }
    }

    /// The reading, in the boot `boot`.
    pub fn in_boot(self, boot: impl Into<String>) -> Self {
        ClockReading { boot: boot.into(), ..self }
    }

    /// How long ago the box booted.
    pub fn since_boot(&self) -> jiff::SignedDuration {
        jiff::SignedDuration::from_millis(i64::try_from(self.since_boot_ms).unwrap_or(i64::MAX))
    }
}
