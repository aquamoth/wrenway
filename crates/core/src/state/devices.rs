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
    /// The access group it is in.
    pub group: GroupId,
}

/// A change to a device's spec, as a client writes it. A field left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSpecPatch {
    /// A new name: 1 to 64 characters, without leading or trailing spaces.
    #[serde(default)]
    pub name: Option<String>,
}

/// The longest name a device can have, in characters.
pub const MAX_NAME: usize = 64;

impl DeviceSpecPatch {
    /// `spec` with this change made, or why it can't be.
    pub fn apply_to(&self, spec: &DeviceSpec) -> Result<DeviceSpec, Refusal> {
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
        Ok(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> DeviceSpec {
        DeviceSpec { name: "tablet".into(), group: GroupId::untrusted() }
    }

    #[test]
    fn a_new_name_is_trimmed() {
        let patch = DeviceSpecPatch { name: Some("  Kitchen tablet ".into()) };

        assert_eq!(patch.apply_to(&spec()).unwrap().name, "Kitchen tablet");
    }

    #[test]
    fn an_empty_or_too_long_name_is_refused() {
        for name in ["", "   ", &"x".repeat(MAX_NAME + 1)] {
            let refusal = DeviceSpecPatch { name: Some(name.into()) }.apply_to(&spec()).unwrap_err();
            assert_eq!(refusal.code(), "invalid_name", "for {name:?}");
        }
        let longest = "x".repeat(MAX_NAME);
        assert!(DeviceSpecPatch { name: Some(longest) }.apply_to(&spec()).is_ok());
    }

    #[test]
    fn a_patch_without_a_name_leaves_the_name() {
        assert_eq!(DeviceSpecPatch::default().apply_to(&spec()).unwrap(), spec());
    }
}
