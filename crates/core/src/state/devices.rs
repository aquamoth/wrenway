use serde::{Deserialize, Serialize};

use super::GroupId;
use crate::refusal::Refusal;

/// A device's id: the appliance's own, never a hardware address. It never changes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct DeviceId(pub String);

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What people set for a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct DeviceSpec {
    /// The name people know it by.
    #[schema(example = "Kitchen tablet")]
    pub name: String,
    /// The access group it is in, by its id: `untrusted` until someone moves it.
    pub group: GroupId,
}

/// A change to a device's spec, as a client writes it. A field left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSpecPatch {
    /// A new name: 1 to 64 characters, without leading or trailing spaces.
    #[serde(default)]
    pub name: Option<String>,
    /// The access group to move it to, by its id. The built-in groups are `home`, `visitors`,
    /// `untrusted` and `black_hole`. Nothing is routed until Activate, so before it a move changes
    /// only where the device will be once the appliance is activated.
    #[serde(default)]
    #[schema(example = "home")]
    pub group: Option<GroupId>,
}

/// The longest name a device can have, in characters.
pub const MAX_NAME: usize = 64;

impl DeviceSpecPatch {
    /// `spec` with this change made, or why it can't be. `groups` are the access groups there are.
    pub fn apply_to(&self, spec: &DeviceSpec, groups: &[GroupId]) -> Result<DeviceSpec, Refusal> {
        let mut spec = spec.clone();
        if let Some(name) = &self.name {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > MAX_NAME {
                return Err(Refusal::invalid(
                    "invalid_name",
                    format!("A device's name needs 1 to {MAX_NAME} characters."),
                ));
            }
            spec.name = name.to_string();
        }
        if let Some(group) = &self.group {
            if !groups.contains(group) {
                return Err(Refusal::invalid("no_such_group", format!("There is no access group {group}.")));
            }
            spec.group = group.clone();
        }
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> DeviceSpec {
        DeviceSpec { name: "tablet".into(), group: GroupId::untrusted() }
    }

    fn rename(name: &str) -> DeviceSpecPatch {
        DeviceSpecPatch { name: Some(name.into()), ..Default::default() }
    }

    #[test]
    fn a_new_name_is_trimmed() {
        assert_eq!(rename("  Kitchen tablet ").apply_to(&spec(), &GroupId::built_in()).unwrap().name, "Kitchen tablet");
    }

    #[test]
    fn an_empty_or_too_long_name_is_refused() {
        for name in ["", "   ", &"x".repeat(MAX_NAME + 1)] {
            let refusal = rename(name).apply_to(&spec(), &GroupId::built_in()).unwrap_err();
            assert_eq!(refusal.code(), "invalid_name", "for {name:?}");
        }
        let longest = "x".repeat(MAX_NAME);
        assert!(rename(&longest).apply_to(&spec(), &GroupId::built_in()).is_ok());
    }

    #[test]
    fn a_patch_without_a_name_or_a_group_leaves_the_spec() {
        assert_eq!(DeviceSpecPatch::default().apply_to(&spec(), &GroupId::built_in()).unwrap(), spec());
    }

    fn move_to(group: GroupId) -> DeviceSpecPatch {
        DeviceSpecPatch { group: Some(group), ..Default::default() }
    }

    #[test]
    fn a_device_can_be_moved_to_any_built_in_access_group_and_keeps_its_name() {
        for group in [GroupId::home(), GroupId::visitors(), GroupId::untrusted(), GroupId::black_hole()] {
            let moved = move_to(group.clone()).apply_to(&spec(), &GroupId::built_in()).unwrap();
            assert_eq!(moved, DeviceSpec { name: "tablet".into(), group });
        }
    }

    #[test]
    fn the_built_in_access_groups_are_home_visitors_untrusted_and_the_black_hole() {
        let ids = GroupId::built_in().map(|g| g.0);

        assert_eq!(ids, ["home", "visitors", "untrusted", "black_hole"]);
    }

    #[test]
    fn a_group_that_does_not_exist_is_refused() {
        let refusal = move_to(GroupId("garage".into())).apply_to(&spec(), &GroupId::built_in()).unwrap_err();

        assert_eq!(refusal.code(), "no_such_group");
        assert_eq!(refusal.message(), "There is no access group garage.");
    }

    #[test]
    fn a_name_and_a_group_change_together() {
        let patch = DeviceSpecPatch { name: Some("Kitchen tablet".into()), group: Some(GroupId::home()) };

        let changed = patch.apply_to(&spec(), &GroupId::built_in()).unwrap();

        assert_eq!(changed, DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home() });
    }
}
