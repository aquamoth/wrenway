use serde::{Deserialize, Serialize};

/// Something the HAL saw happen, unasked, on the observation stream.
///
/// Exactly one field is set, and its name says what kind of thing happened. (Varlink's interface
/// language has no enums that carry data, so each kind is an optional field. On the wire an
/// observation reads `{"lease": {...}}`.) New kinds are new optional fields.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Observation {
    // A device asked the appliance's DHCP server for an address and got this lease.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<Lease>,
}

impl Observation {
    pub fn lease(lease: Lease) -> Self {
        Observation { lease: Some(lease) }
    }
}

/// A lease the appliance's DHCP server handed a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Lease {
    // The device's hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // The IPv4 address leased to it.
    pub ip_address: String,
    // The name the device gave for itself, if it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
}
