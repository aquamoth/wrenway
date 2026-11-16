use serde::{Deserialize, Serialize};

use super::GroupId;
use crate::{observations::SeenDevice, refusal::Refusal};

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

impl DeviceSpec {
    /// The spec of a device nobody has set anything for: in Untrusted, named after the name it
    /// gave for itself, or after the end of its hardware address when it gave none.
    pub fn default_for(seen: &SeenDevice) -> Self {
        let name = match &seen.hostname {
            Some(hostname) if !hostname.trim().is_empty() => hostname.trim().to_string(),
            _ => {
                let address = seen.hardware_addresses.first().map(String::as_str).unwrap_or("");
                let tail = address.get(address.len().saturating_sub(5)..).unwrap_or(address);
                format!("Device {tail}")
            }
        };
        DeviceSpec { name, group: GroupId::untrusted() }
    }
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

    fn seen(hostname: Option<&str>) -> SeenDevice {
        SeenDevice {
            id: DeviceId("1".into()),
            hardware_addresses: vec!["02:00:00:00:4f:2a".into()],
            ip_address: Some("192.0.2.10".into()),
            hostname: hostname.map(Into::into),
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn a_device_nobody_set_anything_for_is_in_untrusted_and_named_after_its_hostname() {
        let spec = DeviceSpec::default_for(&seen(Some("tablet")));

        assert_eq!(spec, DeviceSpec { name: "tablet".into(), group: GroupId::untrusted() });
    }

    #[test]
    fn a_device_that_gave_no_hostname_is_named_after_the_end_of_its_hardware_address() {
        assert_eq!(DeviceSpec::default_for(&seen(None)).name, "Device 4f:2a");
        assert_eq!(DeviceSpec::default_for(&seen(Some("  "))).name, "Device 4f:2a");
    }

    #[test]
    fn a_new_name_is_trimmed() {
        let spec = DeviceSpec::default_for(&seen(Some("tablet")));
        let patch = DeviceSpecPatch { name: Some("  Kitchen tablet ".into()) };

        assert_eq!(patch.apply_to(&spec).unwrap().name, "Kitchen tablet");
    }

    #[test]
    fn an_empty_or_too_long_name_is_refused() {
        let spec = DeviceSpec::default_for(&seen(Some("tablet")));

        for name in ["", "   ", &"x".repeat(MAX_NAME + 1)] {
            let refusal = DeviceSpecPatch { name: Some(name.into()) }.apply_to(&spec).unwrap_err();
            assert_eq!(refusal.code(), "invalid_name", "for {name:?}");
        }
        let longest = "x".repeat(MAX_NAME);
        assert!(DeviceSpecPatch { name: Some(longest) }.apply_to(&spec).is_ok());
    }

    #[test]
    fn a_patch_without_a_name_leaves_the_name() {
        let spec = DeviceSpec::default_for(&seen(Some("tablet")));

        assert_eq!(DeviceSpecPatch::default().apply_to(&spec).unwrap(), spec);
    }
}
