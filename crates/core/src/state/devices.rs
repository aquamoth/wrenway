use serde::{Deserialize, Serialize};

use super::{
    Done, GroupId, checked_name,
    icons::{changed_icon, icon_done},
};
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
    /// Whether it is paused: all its network access is stopped, the appliance's management
    /// included, until someone resumes it. Only this device: its access group is untouched, and it
    /// stays in it. A device is also stopped while its group is paused (the group's
    /// `status.access`), whatever this says.
    // Saved documents from before pauses existed have no such field: they read as not paused.
    #[serde(default)]
    #[schema(required)]
    pub paused: bool,
    /// The icon it shows, by name: `tabler:` and the name of one of Tabler Icons' outline icons, such
    /// as `tabler:device-laptop`, or `upload:` and the hash of an image uploaded to `POST /icons`.
    /// Left out, the web UI shows the default for a device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = "tabler:device-laptop")]
    pub icon: Option<String>,
}

/// A change to a device's spec, as a client writes it. A field left out stays as it is.
// Serialized too, since a changeset's preview hands its operations back: a field left out is left
// out there as well, so the operation reads back as it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSpecPatch {
    /// A new name: 1 to 64 characters, without leading or trailing spaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The access group to move it to, by its id. The built-in groups are `home`, `visitors`,
    /// `untrusted` and `black_hole`. Nothing is routed until Activate, so before it a move changes
    /// only where the device will be once the appliance is activated.
    // Shown as a plain string, so the description above stays with it in the generated client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "home")]
    pub group: Option<GroupId>,
    /// `true` pauses the device, `false` resumes it. Its access group is untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    /// A new icon, by name: `tabler:` and the name of one of Tabler Icons' outline icons (lowercase
    /// letters and digits, with single dashes between them), such as `tabler:device-laptop`, 64
    /// characters at most; or `upload:` and the hash `POST /icons` answered for an image uploaded
    /// (refused with `no_such_icon` while the router doesn't keep it). A name of another form is
    /// refused (`invalid_icon`); which icons there are is the web UI's to know, and it draws one it
    /// doesn't know as a plain device. `null` takes the icon away, so the device shows the default
    /// again.
    #[serde(default, deserialize_with = "super::icons::clearable", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "tabler:device-laptop", pattern = "^(tabler:[a-z0-9]+(-[a-z0-9]+)*|upload:[0-9a-f]{64})$", max_length = 71)]
    pub icon: Option<Option<String>>,
}

impl DeviceSpec {
    /// What changed from `before` to this spec, as a revision's summary says it. `group` is the
    /// name of the access group it is in now.
    pub fn summary_since(&self, before: &DeviceSpec, group: &str) -> String {
        let item = format!("device \"{}\"", before.name);
        let mut done = Vec::new();
        if self.name != before.name {
            done.push(Done::renamed(&item, &self.name));
        }
        if self.group != before.group {
            done.push(Done { first: format!("Moved {item} to {group}"), then: format!("moved it to {group}") });
        }
        if self.paused != before.paused {
            done.push(Done::paused(&item, self.paused));
        }
        done.extend(icon_done(&item, &before.icon, &self.icon));
        // With nothing else: the name it showed, given to it for good, so it stays when its
        // hostname changes.
        Done::summary(&done).unwrap_or_else(|| format!("Named device \"{}\"", self.name))
    }
}

impl DeviceSpecPatch {
    /// `spec` with this change made, or why it can't be. `groups` are the access groups there are.
    pub fn apply_to(&self, spec: &DeviceSpec, groups: &[GroupId]) -> Result<DeviceSpec, Refusal> {
        let mut spec = spec.clone();
        if let Some(name) = &self.name {
            spec.name = checked_name(name, "A device's")?;
        }
        if let Some(group) = &self.group {
            if !groups.contains(group) {
                return Err(Refusal::invalid("no_such_group", format!("There is no access group {group}.")));
            }
            spec.group = group.clone();
        }
        if let Some(paused) = self.paused {
            spec.paused = paused;
        }
        spec.icon = changed_icon(&spec.icon, &self.icon)?;
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::MAX_NAME;

    fn spec() -> DeviceSpec {
        DeviceSpec { name: "tablet".into(), group: GroupId::untrusted(), paused: false, icon: None }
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
            assert_eq!(moved, DeviceSpec { name: "tablet".into(), group, paused: false, icon: None });
        }
    }

    #[test]
    fn a_group_that_does_not_exist_is_refused() {
        let refusal = move_to(GroupId("garage".into())).apply_to(&spec(), &GroupId::built_in()).unwrap_err();

        assert_eq!(refusal.code(), "no_such_group");
        assert_eq!(refusal.message(), "There is no access group garage.");
    }

    #[test]
    fn a_name_and_a_group_change_together() {
        let patch =
            DeviceSpecPatch { name: Some("Kitchen tablet".into()), group: Some(GroupId::home()), ..Default::default() };

        let changed = patch.apply_to(&spec(), &GroupId::built_in()).unwrap();

        assert_eq!(
            changed,
            DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false, icon: None }
        );
    }

    fn pause(paused: bool) -> DeviceSpecPatch {
        DeviceSpecPatch { paused: Some(paused), ..Default::default() }
    }

    #[test]
    fn a_device_is_paused_and_resumed_by_a_patch_and_stays_in_its_group() {
        assert!(!spec().paused, "a device starts unpaused");

        let paused = pause(true).apply_to(&spec(), &GroupId::built_in()).unwrap();

        assert_eq!(paused, DeviceSpec { paused: true, ..spec() });
        assert_eq!(pause(false).apply_to(&paused, &GroupId::built_in()), Ok(spec()));
    }

    #[test]
    fn a_revision_says_which_device_was_paused_or_resumed_and_what_else_changed_with_it() {
        let paused = DeviceSpec { paused: true, ..spec() };
        let everything = DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: true, icon: None };

        assert_eq!(paused.summary_since(&spec(), "Untrusted"), "Paused device \"tablet\"");
        assert_eq!(spec().summary_since(&paused, "Untrusted"), "Resumed device \"tablet\"");
        assert_eq!(
            DeviceSpec { group: GroupId::home(), ..paused.clone() }.summary_since(&spec(), "Home"),
            "Moved device \"tablet\" to Home and paused it"
        );
        assert_eq!(
            everything.summary_since(&spec(), "Home"),
            "Renamed device \"tablet\" to \"Kitchen tablet\", moved it to Home and paused it"
        );
    }
}
