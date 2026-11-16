use wrenway_hal::Networks;

use crate::{observations::PortLeases, wan_pick};

/// The networks area: so far only the WAN port, as the WAN pick chose it.
pub fn networks(leases: &PortLeases) -> Networks {
    Networks { wan: wan_pick::pick(leases) }
}
