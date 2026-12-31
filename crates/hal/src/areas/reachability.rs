use serde::{Deserialize, Serialize};

/// Area: reachability. Who may reach what: which access groups reach which other groups, the
/// appliance's management and the internet; which groups are captive; who is paused; and the black
/// hole.
///
/// Every device the core knows is either in one of `groups` or in `black_hole`. A hardware address
/// in neither, such as a device whose lease the core hasn't heard yet, is treated as in
/// `default_group`. The groups are listed even while they have no devices, so that a device moving
/// between groups changes only who is in which, never the rules themselves. A paused device stays in
/// its group, and is in `paused` too, so a resume changes nothing but `paused`.
///
/// Before Activate the core lists the setup group, `setup`: captive, with management access, no
/// internet, reaching no other group. Every device is in it but the one driving setup and the trusted
/// switches and access points, and it is the default group. Nothing is black-holed then. From
/// Activate on there is no setup group, and the default group is Untrusted.
///
/// The core lists the Infrastructure network, `infrastructure`, before Activate too: the switches
/// and access points the owner trusted, reaching no group, with the internet, before Activate too
/// (#214), and no management access. Every group with management access reaches it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Reachability {
    // The access groups whose devices are routed, each with its devices and what they may reach.
    pub groups: Vec<AccessGroup>,
    // The id of the group, one of `groups`, whose rules apply to a hardware address in no list
    // here: a device the core hasn't heard of yet, so that its first DHCP request and its first
    // captive-portal probe never fall into a gap before the core hands a new state. The setup group
    // before Activate, Untrusted after.
    pub default_group: String,
    // The hardware addresses of the devices that are black-holed: everything they send is logged
    // and silently dropped, with no answer of any kind. Only from Activate on: the devices, switches
    // and access points the owner put in the Black hole, and every hardware address it cuts off behind
    // a switch or an access point in it (#180), each in no group.
    pub black_hole: Vec<String>,
    // The box's ports that carry nothing: every frame in on one is logged and silently dropped, as a
    // black-holed device's are, whoever sent it, and nothing goes out on it. Only from Activate on:
    // the ports a switch or an access point in the Black hole is on, alone, so that nothing behind it
    // gets through either (#180). By the numbers the handshake names.
    pub black_hole_ports: Vec<u32>,
    // The hardware addresses of the devices that are paused, each one also in its group above: they
    // reach nothing (no other device, not the management, not the internet, not the appliance's
    // DNS) until they are resumed, whatever their group's rules say. Only the appliance's DHCP
    // still answers them, so they keep their addresses and are back at once when resumed. The
    // core lists each device of a paused group here, as well as a device paused on its own; never
    // a black-holed one.
    pub paused: Vec<String>,
    // The hardware addresses, on the home's own network, of the phones whose mobile internet the
    // appliance uses (contract version 63, #507): what they send to the internet through the
    // appliance is silently dropped, so that they use their mobile internet and not the home's
    // Wi-Fi, which gets its internet from them. They reach everything else as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sharing: Vec<String>,
}

/// One access group: its devices, and what they may reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct AccessGroup {
    // The group's id, as the core names it, such as "home".
    pub id: String,
    // The hardware addresses of its devices.
    pub devices: Vec<String>,
    // The groups whose devices its devices may open connections to, by id; its own id when its
    // devices may reach each other. Answers to a connection always come back. Its devices find the
    // devices of these groups too, by mDNS and SSDP, and no others'.
    pub reaches: Vec<String>,
    // Whether its devices may reach the internet.
    pub internet: bool,
    // Whether its devices may reach the appliance's management: its web UI and its REST API.
    // Every device that isn't black-holed or paused reaches the appliance's DHCP and DNS whatever
    // this says.
    pub management: bool,
    // Whether its devices are captive: the appliance's DNS answers every name they look up with the
    // appliance itself, at a TTL of 0, and their plain HTTP to any address lands on the doorway.
    // Only the setup group is.
    pub captive: bool,
    // Whether the sites its devices use are counted: the HAL reads the name in the opening of each
    // connection they open to the internet, and their DNS answers, and tells what each device carried
    // to and from each server ([`crate::Hal::server_counters`]). Off, it reads nothing of them.
    #[serde(default)]
    pub sites: bool,
}
