use serde::{Deserialize, Serialize};

/// Area: DHCP. The appliance's own DHCP server, which hands out addresses to the household's
/// devices: the ports it serves on, which devices it serves from their access group's subnet, which
/// group's subnet serves a device it names nowhere, and how long its leases last.
///
/// A device listed in one of `groups` gets its address from the rest of that group's subnet, as the
/// networks area names it ([`crate::GroupNetwork`]), with the appliance's address there as its
/// router and DNS server: from Activate on, the household's devices; before Activate too, the
/// switches and access points the owner trusted, in the Infrastructure network's group,
/// `infrastructure`. A device listed in a group the networks area doesn't name (the device the
/// recovery admits, in the recovery group) gets its address from the rest of the LAN subnet. So does
/// one listed in the group whose subnet is the LAN subnet (contract version 31, #203): Home's devices,
/// on a box whose first network is Home's, keep the address they were served before Activate.
///
/// **A device listed in no group** (one the core hasn't placed yet: a new device, a switch or an
/// access point nobody trusted yet, every device before Activate) is a newcomer: it gets its address
/// from the rest of the subnet of the group `newcomers` names (contract version 32, #206), from its
/// very first request: Untrusted's from Activate on, so it never shares the subnet of Home's devices
/// unless the core places it in Home. With `newcomers` null, or naming a group the networks area
/// doesn't name or the group whose subnet is the LAN subnet, it gets its address from the rest of the
/// LAN subnet: every device before Activate.
///
/// **A device asking to keep an address it may no longer have is told no** at once (a DHCPNAK),
/// naming as the server the appliance's address in that address's subnet, the server the lease came
/// from, since a client may ignore a refusal from another; so it asks again and gets one where it
/// is served now: one from another group's subnet after it moved, or from the LAN subnet once it is
/// served from a group subnet. That is how a device behind a switch, which never sees the box's
/// port drop, follows a move when it renews or rebinds, and at the latest when its lease ends.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Dhcp {
    // The ports the DHCP server hands out addresses on, by the numbers printed on the box. It
    // answers nobody on any other port: not on the WAN, and not where another router hands out
    // addresses already.
    pub ports: Vec<u32>,
    // The devices served from their access group's subnet, group by group. Empty before Activate.
    #[serde(default)]
    pub groups: Vec<DhcpGroup>,
    // How long a lease from the LAN subnet lasts, in seconds, at least 120; null leaves it to the
    // DHCP server. A device renews it halfway.
    #[serde(default)]
    pub lan_lease_seconds: Option<u32>,
    // How long a lease from a group subnet lasts, in seconds, at least 120; null leaves it to the
    // DHCP server.
    #[serde(default)]
    pub group_lease_seconds: Option<u32>,
    // The id of the group whose subnet serves a device listed in no group, a newcomer, such as
    // "untrusted"; null serves it from the LAN subnet. A newcomer's lease lasts as long as that
    // subnet's.
    #[serde(default)]
    pub newcomers: Option<String>,
}

/// The devices of one access group, which the DHCP server serves from the group's subnet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct DhcpGroup {
    // The group's id, as the core names it, such as "home": its subnet is the networks area's
    // group of that id.
    pub id: String,
    // The hardware addresses of its devices.
    pub devices: Vec<String>,
}
