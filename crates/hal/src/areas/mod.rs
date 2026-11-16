//! The areas the HAL converges, one file each. Each type is the *whole* desired state of its area.

mod dhcp;
mod networks;
mod reachability;

pub use dhcp::Dhcp;
pub use networks::Networks;
pub use reachability::{AccessGroup, Reachability};
