use serde::{Deserialize, Serialize};

/// Area: RADIUS. The appliance's RADIUS server, which answers the MAC authentication (MAB) of the
/// switches and access points it knows (from the LAN untagged or the Infrastructure network's VLAN,
/// whichever their management address is on), so that each device lands on its access group's VLAN
/// wherever it is plugged in: the clients allowed to ask, the secret they share with the appliance,
/// and the VLAN for each hardware address.
///
/// A request from a client in `clients` with the right secret is accepted, with the VLAN its
/// hardware address has (RFC 3580: `Tunnel-Type` VLAN, `Tunnel-Medium-Type` 802 and
/// `Tunnel-Private-Group-ID` the VLAN ID), or with none, which leaves the device on the port's own
/// VLAN, the LAN untagged. A hardware address in no entry gets `default_vlan`. The hardware address
/// is the request's `Calling-Station-Id`, or else its `User-Name`, in any of the usual spellings
/// (`02-00-00-00-00-01`, `0200.0000.0001`, `020000000001`, either case); a request naming none is
/// rejected. Anyone else gets no answer at all.
///
/// The HAL reports each request it accepts on the observation stream ([`crate::RadiusRequest`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Radius {
    // The secret every client shares with the appliance. Empty: no client is answered.
    pub secret: String,
    // The switches and access points allowed to ask, each by its IPv4 address.
    pub clients: Vec<String>,
    // The VLAN for each hardware address the appliance knows.
    pub devices: Vec<RadiusDevice>,
    // The VLAN for any other hardware address; null accepts it with none.
    #[serde(default)]
    pub default_vlan: Option<u16>,
}

/// The VLAN one hardware address is answered with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct RadiusDevice {
    // The hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // Its VLAN ID, 2 to 4094; null accepts it with none, on the LAN untagged.
    #[serde(default)]
    pub vlan: Option<u16>,
}
