use serde::{Deserialize, Serialize};

/// An access group's id: a short, stable string of the appliance's own. The built-in groups are
/// `home`, `visitors`, `untrusted` and `black_hole`.
//
// (A `//` comment, so it stays out of the OpenAPI document.) It is a string, not a fixed list,
// because owners will create access groups of their own, with ids of their own. A device points at
// its access group by this id (`DeviceSpec::group`), so renaming a group never touches its devices.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "untrusted")]
pub struct GroupId(pub String);

impl std::fmt::Display for GroupId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl GroupId {
    /// Home: the first access group, with management access. The name is a placeholder that the
    /// owner may change; the id stays.
    pub fn home() -> Self {
        GroupId("home".into())
    }

    /// Visitors: guests' devices, with good internet, kept apart from the home's own.
    pub fn visitors() -> Self {
        GroupId("visitors".into())
    }

    /// Untrusted: where a device lands when the appliance doesn't recognise it.
    pub fn untrusted() -> Self {
        GroupId("untrusted".into())
    }

    /// The Black hole: devices that must stay off the network for good.
    pub fn black_hole() -> Self {
        GroupId("black_hole".into())
    }

    /// The access groups every appliance has from the start, in the order they are offered. So
    /// far they are the only ones; groups that owners create join them later.
    pub fn built_in() -> [GroupId; 4] {
        [GroupId::home(), GroupId::visitors(), GroupId::untrusted(), GroupId::black_hole()]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_access_groups_are_home_visitors_untrusted_and_the_black_hole() {
        let ids = GroupId::built_in().map(|g| g.0);

        assert_eq!(ids, ["home", "visitors", "untrusted", "black_hole"]);
    }

    #[test]
    fn only_home_reaches_other_devices_and_the_management_and_the_black_hole_reaches_nothing() {
        let home = Reach { groups: vec![GroupId::home()], internet: true, management: true };
        let internet_only = Reach { groups: vec![], internet: true, management: false };

        assert_eq!(GroupId::home().reach(), Some(home));
        assert_eq!(GroupId::visitors().reach(), Some(internet_only.clone()));
        assert_eq!(GroupId::untrusted().reach(), Some(internet_only));
        assert_eq!(GroupId::black_hole().reach(), None);
        assert_eq!(GroupId("garage".into()).reach(), None, "a group that doesn't exist routes nothing");
    }
}
