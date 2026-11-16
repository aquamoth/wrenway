//! Derivation: pure functions from the state and the observations to every resource as clients
//! see it, and to the desired state of each HAL area. No I/O, and time is an input when a rule
//! needs it, so everything here is a plain unit test.

mod accounts;
mod devices;
mod dhcp;
mod groups;
mod networks;
mod rate_limits;
mod reachability;
mod setup;
mod wans;

pub use accounts::account;
pub use devices::{device, devices};
pub use dhcp::dhcp;
pub use groups::{group, groups};
pub use networks::networks;
pub use rate_limits::rate_limits;
pub use reachability::reachability;
pub use setup::setup;
pub use wans::wans;

use wrenway_hal::{Dhcp, Networks, RateLimits, Reachability};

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
    pub rate_limits: RateLimits,
    pub dhcp: Dhcp,
}

pub fn desired(state: &State, seen: &[SeenDevice], ports: &Ports) -> Desired {
    Desired {
        networks: networks(state, &ports.leases),
        reachability: reachability(state, seen),
        rate_limits: rate_limits(state, seen),
        dhcp: dhcp(state, ports),
    }
}

/// The WAN port: the one the owner set by hand, whatever the ports see; until then, the one the WAN
/// pick chose from the leases (`None` while nobody can tell what the ports see). `None`: no WAN.
///
/// Once the appliance is activated the WAN never moves by itself: it is the port fixed at Activate
/// (or set by hand since), and with none, there is no WAN until someone sets one.
pub fn wan_port(state: &State, leases: Option<&PortLeases>) -> Option<u32> {
    if state.activated {
        return state.wan_port;
    }
    state.wan_port.or_else(|| leases.and_then(wan_pick::pick))
}

/// The ports, other than the WAN's, where another router hands out addresses: every port with a
/// lease that isn't the WAN. The appliance can't tell an old router on the LAN side from a modem
/// that isn't the WAN, and needn't: either hands out addresses there. Empty while nobody can tell
/// what the ports see.
pub fn other_routers(state: &State, leases: Option<&PortLeases>) -> Vec<u32> {
    let wan = wan_port(state, leases);
    leases.map(|l| l.keys().copied().filter(|p| Some(*p) != wan).collect()).unwrap_or_default()
}
