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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_access_groups_are_home_visitors_untrusted_and_the_black_hole() {
        let ids = GroupId::built_in().map(|g| g.0);

        assert_eq!(ids, ["home", "visitors", "untrusted", "black_hole"]);
    }
}
