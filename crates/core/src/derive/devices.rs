use crate::{
    observations::SeenDevice,
    resources::{Device, DeviceStatus},
    state::{DeviceSpec, GroupId, State},
};

/// A device as clients see it: the spec someone set, or the default one, and what was observed.
///
/// The default spec, for a device nobody has set anything for: in Untrusted, named after the name
/// it gave for itself, or after the end of its hardware address when it gave none.
pub fn device(state: &State, seen: &SeenDevice) -> Device {
    let spec = state.devices.get(&seen.id).cloned().unwrap_or_else(|| default_spec(seen));
    Device {
        id: seen.id.clone(),
        spec,
        status: DeviceStatus {
            hardware_addresses: seen.hardware_addresses.clone(),
            ip_address: seen.ip_address.clone(),
            hostname: seen.hostname.clone(),
            first_seen: seen.first_seen,
            last_seen: seen.last_seen,
        },
    }
}

fn default_spec(seen: &SeenDevice) -> DeviceSpec {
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

/// Every device, in the order they were first seen.
pub fn devices(state: &State, seen: &[SeenDevice]) -> Vec<Device> {
    seen.iter().map(|s| device(state, s)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DeviceId;

    fn seen(id: &str, hostname: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![format!("02:00:00:00:4f:2{id}")],
            ip_address: Some(format!("192.0.2.1{id}")),
            hostname: (!hostname.is_empty()).then(|| hostname.into()),
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-02T00:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn a_device_nobody_touched_has_the_default_spec_and_what_was_observed() {
        let d = device(&State::default(), &seen("1", "tablet"));

        assert_eq!(d.id, DeviceId("1".into()));
        assert_eq!(d.spec, DeviceSpec { name: "tablet".into(), group: GroupId::untrusted() });
        assert_eq!(d.status.hardware_addresses, vec!["02:00:00:00:4f:21".to_string()]);
        assert_eq!(d.status.ip_address.as_deref(), Some("192.0.2.11"));
        assert_eq!(d.status.first_seen, "2030-01-01T00:00:00Z".parse().unwrap());
        assert_eq!(d.status.last_seen, "2030-01-02T00:00:00Z".parse().unwrap());
    }

    #[test]
    fn a_device_that_gave_no_hostname_is_named_after_the_end_of_its_hardware_address() {
        assert_eq!(device(&State::default(), &seen("1", "")).spec.name, "Device 4f:21");
        assert_eq!(device(&State::default(), &seen("1", "  ")).spec.name, "Device 4f:21");
    }

    #[test]
    fn a_device_someone_set_something_for_has_that_spec() {
        let mut state = State::default();
        let named = DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted() };
        state.devices.insert(DeviceId("1".into()), named.clone());

        assert_eq!(device(&state, &seen("1", "tablet")).spec, named);
    }
}
