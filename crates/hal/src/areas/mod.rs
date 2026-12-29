//! The areas the HAL converges, one file each. Each type is the *whole* desired state of its area.

mod alarm;
mod dhcp;
mod internet_off;
mod name_filters;
mod networks;
mod plugins;
mod radius;
mod rate_limits;
mod reachability;

pub use alarm::Alarm;
pub use dhcp::{Dhcp, DhcpGroup, DhcpReservation};
pub use internet_off::{InternetOff, InternetOffGroup};
pub use name_filters::{NameAnswer, NameFilter, NameFilters, NameInstead, and_above, is_a_name};
pub use networks::{GroupNetwork, Networks};
pub use plugins::{PluginRun, Plugins};
pub use radius::{Radius, RadiusDevice};
pub use rate_limits::{GroupRateLimit, RateLimits};
pub use reachability::{AccessGroup, Reachability};
