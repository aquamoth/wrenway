use serde::{Deserialize, Serialize};

/// Area: reachability. Who may reach what: access groups, the appliance's management, pauses and
/// the black hole. So far it carries only the black hole.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Reachability {
    // The hardware addresses of the devices that are black-holed: everything they send is logged
    // and silently dropped, with no answer of any kind. The core decides who is on it, such as
    // every device until Activate.
    pub black_hole: Vec<String>,
}
