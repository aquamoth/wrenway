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
///
/// **A device with a reserved address** (`reserved`, contract version 60, #496) gets that address, from
/// its very first request, wherever in its group's subnet it is, and nobody else is handed it. A
/// device that holds another address is told no when it asks to keep it, and one that holds an address
/// reserved for another is too, so both have theirs within a lease or two. One kept for nobody, whose
/// device is served from another subnet for now, is handed to nobody at all.
///
/// **No other DHCP server gets through** (contract version 44, #312): with `block_other_servers`,
/// from Activate on, the appliance's DHCP server is the only one on the ports it serves. Every
/// DHCPv4 server's answer (UDP from port 67 to port 68) and every IPv6 router advertisement that
/// comes in on one of them, or on the box's own radio, is dropped where it comes in, tagged with a
/// VLAN or not: it reaches neither the appliance nor any device behind another port. The appliance's
/// own answers go out as before. What the HAL hears upstream on the port goes on being reported
/// ([`crate::Upstream`]): it only takes nothing from it.
///
/// **Before Activate, another DHCP server on the LAN untagged** (contract version 46, #318): a port
/// where another server hands out addresses is served all the same, in the LAN, but with
/// `quiet_untagged` the appliance's DHCP server answers nobody on the LAN untagged, on any port or
/// on the box's own radio, so that no network ever has two DHCP servers. It goes on serving each
/// group VLAN. With `block_other_servers` too, the other server's answers coming in on its port
/// reach none of the box's other ports. Nor does the HAL refuse, in another server's name, a
/// renewal on the LAN untagged ([`crate::Upstream`]'s offers say who is there). And on each port in
/// `hold_addresses` the HAL takes the lease that server offers the port, holds its address on the
/// LAN side, where the management and mDNS answer at it as at the LAN address, and renews it while
/// the port is listed and the server answers; once the port isn't listed it keeps the address until
/// that lease would end, and then drops it, unless the port left the LAN, which drops it at once.
/// It reports each address it holds ([`crate::HeldAddresses`]).
///
/// **Before Activate, another DHCP server on a VLAN the appliance uses** (contract version 47, #319):
/// on each port it serves, the HAL listens for a DHCP server on each VLAN of `listen_vlans`, tagged,
/// as it listens untagged, and reports each it hears there ([`crate::VlanServers`]). One there means
/// the box is likely cabled into someone else's network, which runs that VLAN already: with
/// `quiet_everywhere` the appliance's DHCP server answers nobody at all, on any port or VLAN,
/// untagged or tagged, or on the box's own radio, and the HAL refuses no renewal in another server's
/// name. What the HAL hears goes on being reported.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Dhcp {
    // The ports the DHCP server hands out addresses on, by the numbers printed on the box: the LAN
    // bridge's. It answers nobody on any other port: not on the WAN, and, before Activate, not on
    // one the HAL hasn't listened on yet.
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
    // Whether every other DHCP server's answers and every router advertisement in on the ports it
    // serves, or on the box's own radio, are dropped: from Activate on.
    #[serde(default)]
    pub block_other_servers: bool,
    // Whether the DHCP server answers nobody on the LAN untagged (contract version 46): before
    // Activate, while another DHCP server hands out addresses on one of the ports. Each group VLAN
    // is served still.
    #[serde(default)]
    pub quiet_untagged: bool,
    // The ports where the appliance holds an address in the range of the DHCP server there, on the
    // LAN side (contract version 46): the lease that server offers the port, renewed while the port
    // is listed.
    #[serde(default)]
    pub hold_addresses: Vec<u32>,
    // The VLANs the HAL listens for another DHCP server on, tagged, on each port it serves (contract
    // version 47): before Activate, the appliance's group VLANs and the Infrastructure network's.
    // Empty from Activate on.
    #[serde(default)]
    pub listen_vlans: Vec<u16>,
    // Whether the DHCP server answers nobody at all, on any port or VLAN, untagged or tagged
    // (contract version 47): before Activate, while another DHCP server hands out addresses on one of
    // `listen_vlans`.
    #[serde(default)]
    pub quiet_everywhere: bool,
    // The addresses kept for one device each, or for nobody (contract version 60): one for a device is
    // for one listed in one of `groups`, in the subnet that device is served from, and never the
    // appliance's own.
    #[serde(default)]
    pub reserved: Vec<DhcpReservation>,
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

/// An address the DHCP server hands to one device only, or to nobody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct DhcpReservation {
    // The device's hardware address; none while the address is only held back, so nobody gets it.
    pub hardware_address: Option<String>,
    // The IPv4 address.
    pub ip_address: String,
}
