use wrenway_hal::Networks;

use crate::{observations::SeenUpstream, wan_pick};

/// The networks area: so far only the WAN port, as the WAN pick chose it.
pub fn networks(upstreams: &[SeenUpstream]) -> Networks {
    Networks { wan: wan_pick::pick(upstreams) }
}
