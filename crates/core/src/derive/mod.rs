//! Derivation: pure functions from the state and the observations to every resource as clients
//! see it, and to the desired state of each HAL area. No I/O, and time is an input when a rule
//! needs it, so everything here is a plain unit test.

mod devices;
mod networks;
mod reachability;
mod wans;

pub use devices::{device, devices};
pub use networks::networks;
pub use reachability::reachability;
pub use wans::wans;

use wrenway_hal::{Networks, Reachability};

use crate::{
    observations::{SeenDevice, SeenUpstream},
    state::State,
};

/// The desired state of every HAL area: what the core hands the HAL. One field per area.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Desired {
    pub networks: Networks,
    pub reachability: Reachability,
}

pub fn desired(_state: &State, seen: &[SeenDevice], upstreams: &[SeenUpstream]) -> Desired {
    Desired { networks: networks(upstreams), reachability: reachability(seen) }
}
