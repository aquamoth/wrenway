//! Derivation: pure functions from the state and the observations to every resource as clients
//! see it, and to the desired state of each HAL area. No I/O, and time is an input when a rule
//! needs it, so everything here is a plain unit test.

mod devices;
mod dhcp;
mod networks;
mod reachability;
mod wans;

pub use devices::{device, devices};
pub use dhcp::dhcp;
pub use networks::networks;
pub use reachability::reachability;
pub use wans::wans;

use wrenway_hal::{Dhcp, Networks, Reachability};

use crate::{
    observations::{PortLeases, Ports, SeenDevice},
    state::State,
    wan_pick,
};

/// The desired state of every HAL area: what the core hands the HAL. One field per area.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Desired {
    pub networks: Networks,
    pub reachability: Reachability,
    pub dhcp: Dhcp,
}

pub fn desired(state: &State, seen: &[SeenDevice], ports: &Ports) -> Desired {
    Desired { networks: networks(state, &ports.leases), reachability: reachability(seen), dhcp: dhcp(state, ports) }
}

/// The WAN port: the one the owner set by hand, whatever the ports see; until then, the one the WAN
/// pick chose from the leases (`None` while nobody can tell what the ports see). `None`: no WAN.
pub fn wan_port(state: &State, leases: Option<&PortLeases>) -> Option<u32> {
    state.wan_port.or_else(|| leases.and_then(wan_pick::pick))
}
