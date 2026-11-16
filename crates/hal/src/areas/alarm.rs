use serde::{Deserialize, Serialize};

use crate::Time;

/// Area: the alarm, part of the clock. When the HAL wakes the core.
///
/// Once the HAL's clock reaches `wake_at`, the HAL sends a clock reading on the observation stream
/// (at once, when that time has passed already), and holds no alarm until it is handed one again:
/// it wakes the core once for each alarm. It also sends a reading whenever its clock jumps, such as
/// when NTP sets it, or the box's time zone changes, whatever the alarm.
///
/// The time is the HAL's clock's, so the alarm follows the clock: a clock that jumps past it wakes
/// the core at once.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Alarm {
    // When to wake the core, by the HAL's clock. Null: no alarm.
    pub wake_at: Option<Time>,
}
