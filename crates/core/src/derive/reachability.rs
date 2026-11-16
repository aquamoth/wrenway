use wrenway_hal::Reachability;

use crate::observations::SeenDevice;

/// The reachability area.
///
/// Nothing is routed until Activate, and nothing activates the appliance yet (that is a later
/// slice), so every device the appliance has seen is black-holed: its traffic is logged and dropped.
pub fn reachability(seen: &[SeenDevice]) -> Reachability {
    let mut black_hole: Vec<String> = seen.iter().flat_map(|d| d.hardware_addresses.iter().cloned()).collect();
    black_hole.sort();
    black_hole.dedup();
    Reachability { black_hole }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DeviceId;

    fn seen(id: &str, addresses: &[&str]) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    #[test]
    fn with_no_devices_nothing_is_black_holed() {
        assert_eq!(reachability(&[]), Reachability { black_hole: vec![] });
    }

    #[test]
    fn before_activate_every_address_of_every_device_is_black_holed() {
        let devices = [seen("1", &["02:00:00:00:00:02"]), seen("2", &["02:00:00:00:00:01", "02:00:00:00:00:03"])];

        assert_eq!(
            reachability(&devices).black_hole,
            vec!["02:00:00:00:00:01", "02:00:00:00:00:02", "02:00:00:00:00:03"]
        );
    }
}
