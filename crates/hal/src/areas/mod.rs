//! The areas the HAL converges, one file each. Each type is the *whole* desired state of its area.

mod alarm;
mod dhcp;
mod internet_off;
mod networks;
mod rate_limits;
mod reachability;

pub use alarm::Alarm;
pub use dhcp::Dhcp;
pub use internet_off::{InternetOff, InternetOffGroup};
pub use networks::Networks;
pub use rate_limits::{GroupRateLimit, RateLimits};
pub use reachability::{AccessGroup, Reachability};
