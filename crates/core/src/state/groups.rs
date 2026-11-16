use serde::{Deserialize, Serialize};

/// An access group's id: a short, stable string of the appliance's own, such as `untrusted`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "untrusted")]
pub struct GroupId(pub String);

impl GroupId {
    /// Untrusted: where a device lands when the appliance doesn't recognise it.
    pub fn untrusted() -> Self {
        GroupId("untrusted".into())
    }

    /// Home: the first access group, the household's own, with management access. (Its name is a
    /// placeholder; its id stays.)
    pub fn home() -> Self {
        GroupId("home".into())
    }

    /// Visitors: guests' devices.
    pub fn visitors() -> Self {
        GroupId("visitors".into())
    }

    /// The Black hole: devices that must stay off the network for good.
    pub fn black_hole() -> Self {
        GroupId("black_hole".into())
    }

    /// What this group's devices may reach once the appliance is activated. `None` for the Black
    /// hole, whose devices reach nothing (all they send is logged and dropped), and for an id that
    /// names no group, so that a device the appliance can't place is never routed.
    ///
    /// These are the rules of the built-in groups, from what each one is (`CONTEXT.md`):
    ///
    /// - **Home** reaches its own devices, the appliance's management and the internet.
    /// - **Visitors** reach the internet only: isolated from each other and from the home's own
    ///   networks, and no management.
    /// - **Untrusted** reaches the internet only: isolated from every other device, itself
    ///   included, and from the management. (Its throttle and the logging of its DNS lookups are the
    ///   rate limits and DNS areas, which come later.)
    ///
    /// Visitors, Untrusted and the Black hole can never be given other rules. Home's are its
    /// defaults, which the owner's configuration may change once it exists.
    pub fn reach(&self) -> Option<Reach> {
        let reach = |groups: Vec<GroupId>, management| Reach { groups, internet: true, management };
        match self.0.as_str() {
            "home" => Some(reach(vec![GroupId::home()], true)),
            "visitors" | "untrusted" => Some(reach(vec![], false)),
            _ => None,
        }
    }
}

/// The built-in access groups whose devices are routed, in the order the web UI lists them. The
/// Black hole is built in too, but routes nothing.
pub fn routed_groups() -> [GroupId; 3] {
    [GroupId::home(), GroupId::visitors(), GroupId::untrusted()]
}

/// What the devices of an access group may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    /// The groups whose devices they may open connections to; the group itself when its devices may
    /// reach each other.
    pub groups: Vec<GroupId>,
    /// Whether they may reach the internet.
    pub internet: bool,
    /// Management access: whether they may reach the appliance's management (the web UI, the API).
    pub management: bool,
}
