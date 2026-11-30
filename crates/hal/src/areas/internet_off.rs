use serde::{Deserialize, Serialize};

use crate::Time;

/// Area: internet off. The access groups whose devices may not reach the internet now, such as
/// while a schedule's block runs.
///
/// Only the internet goes: everything else stays as the reachability area says, the appliance's
/// management, its DHCP and DNS, and the other groups a group may reach. So a schedule never locks
/// anyone out of the appliance.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct InternetOff {
    // The access groups whose internet is off, each once.
    pub groups: Vec<InternetOffGroup>,
}

/// One access group whose internet is off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct InternetOffGroup {
    // The group's id, as the core names it, such as "home". Its devices are the ones the
    // reachability area lists in it.
    pub id: String,
    // When the HAL turns this group's internet back on by itself, by its own clock, even if the
    // core hands it nothing new by then. Null: only when the core hands it a state without the
    // group.
    pub until: Option<Time>,
}
