//! Derivation: pure functions from the state and the observations to every resource as clients
//! see it, and to the desired state of each HAL area. No I/O, and time is an input when a rule
//! needs it, so everything here is a plain unit test.

mod accounts;
mod devices;
mod reachability;
mod setup;

pub use accounts::account;
pub use devices::{device, devices};
pub use reachability::reachability;
pub use setup::setup;

use wrenway_hal::Reachability;

use crate::{observations::SeenDevice, state::State};

/// The desired state of every HAL area: what the core hands the HAL. One field per area.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Desired {
    pub reachability: Reachability,
}

pub fn desired(_state: &State, seen: &[SeenDevice]) -> Desired {
    Desired { reachability: reachability(seen) }
}
