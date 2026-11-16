use serde::{Deserialize, Serialize};

/// Area: reachability. Who may reach what: which access groups reach which other groups, the
/// appliance's management and the internet; who is paused; and the black hole.
///
/// Every device is either in one of `groups` or in `black_hole`. The groups are listed even while
/// they have no devices, so that a device moving between groups changes only who is in which, never
/// the rules themselves. A paused device stays in its group, and is in `paused` too, so a resume
/// changes nothing but `paused`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Reachability {
    // The access groups whose devices are routed, each with its devices and what they may reach.
    pub groups: Vec<AccessGroup>,
    // The hardware addresses of the devices that are black-holed: everything they send is logged
    // and silently dropped, with no answer of any kind. The core decides who is on it, such as
    // every device until Activate.
    pub black_hole: Vec<String>,
    // The hardware addresses of the devices that are paused, each one also in its group above: they
    // reach nothing (no other device, not the management, not the internet, not the appliance's
    // DNS) until they are resumed, whatever their group's rules say. Only the appliance's DHCP
    // still answers them, so they keep their addresses and are back at once when resumed. The
    // core lists each device of a paused group here, as well as a device paused on its own; never
    // a black-holed one.
    pub paused: Vec<String>,
}

/// One access group: its devices, and what they may reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct AccessGroup {
    // The group's id, as the core names it, such as "home".
    pub id: String,
    // The hardware addresses of its devices.
    pub devices: Vec<String>,
    // The groups whose devices its devices may open connections to, by id; its own id when its
    // devices may reach each other. Answers to a connection always come back.
    pub reaches: Vec<String>,
    // Whether its devices may reach the internet.
    pub internet: bool,
    // Whether its devices may reach the appliance's management: its web UI and its REST API.
    // Every device that isn't black-holed or paused reaches the appliance's DHCP and DNS whatever
    // this says.
    pub management: bool,
}
