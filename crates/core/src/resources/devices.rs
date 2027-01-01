use serde::Serialize;

use super::{ItemPort, Moment, Separation};
use crate::{
    likely_os::LikelyOs,
    observations::LikelyKind,
    state::{DeviceId, DeviceSpec, GroupId},
};

/// A device: a phone, computer, TV or other thing of the household's that uses the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Device {
    pub id: DeviceId,
    pub spec: DeviceSpec,
    pub status: DeviceStatus,
}

/// What the appliance observes about a device. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct DeviceStatus {
    /// Include in lists and maps. A hidden device remains available by id.
    pub shown: bool,
    /// Changes that would cut off the caller, only on the device making the request.
    pub lockout: Option<Lockout>,
    /// Whether it is on the network now, as the appliance sees it. False while the appliance can't
    /// reach its hardware, since then it sees nothing.
    pub online: bool,
    /// Whether it hands out addresses on the LAN, before Activate (#318): another DHCP server, by the
    /// hardware address its offers come from. Meanwhile the appliance serves nobody on the LAN
    /// untagged, and Activate waits until its DHCP is off.
    pub dhcp_server: bool,
    /// Whether it is still on an old IP (#321): online at an address in another DHCP server's
    /// range, the subnet of an address the appliance holds there (the WAN's `held_addresses`, #318),
    /// while the appliance serves its own range on the LAN untagged: before Activate once that server
    /// is silenced, and from Activate on until the appliance's lease there ends. It got its address
    /// from that server, and gets one of the appliance's once it asks again, as it does when it is
    /// unplugged and plugged in again. False once it has, while it is offline, and while another DHCP
    /// server still hands out addresses on the LAN.
    pub old_ip: bool,
    /// Every hardware (MAC) address it has used, oldest first.
    #[schema(example = json!(["02:00:00:00:00:01"]))]
    pub hardware_addresses: Vec<String>,
    /// Its latest leased IPv4 address.
    #[schema(example = "192.0.2.10")]
    pub ip_address: Option<String>,
    /// The latest name it gave for itself.
    pub hostname: Option<String>,
    /// When the appliance first saw it.
    pub first_seen: jiff::Timestamp,
    /// When the appliance last saw it.
    pub last_seen: jiff::Timestamp,
    /// Whether this is the device the caller is using: the request, or the live subscription, comes
    /// from its address. The appliance tells by the source address alone, which it matches to the
    /// device whose latest lease has it; with no such device (the appliance itself, say), no device
    /// is the caller's.
    pub this_device: bool,
    /// Where it joins the network: one of the appliance's ports (`{"item": "appliance", "port": 3}`),
    /// the appliance's own Wi-Fi (the appliance with no port), or a switch, an access point or an
    /// inferred switch (by its id, with the port where the appliance can tell), as the appliance last
    /// heard it. On the network in several places at once (`attachment_points`), the place of its
    /// newest hardware address. Null until the appliance has heard it on one of its ports (the WAN's
    /// aside) or on its own Wi-Fi, and while no HAL is connected.
    pub attachment_point: Option<ItemPort>,
    /// Every place it is on the network now, `attachment_point`'s first (#256): a laptop with its
    /// cable and its Wi-Fi both up is on a port and on an access point's Wi-Fi. One for each of its
    /// hardware addresses online, by where that was last heard (two at one place are one); with none
    /// online, where its newest was last heard. Empty with no attachment point.
    pub attachment_points: Vec<AttachmentPoint>,
    /// How strongly it is kept apart from other access groups' devices: strong alone on one of the
    /// appliance's ports, weak behind a switch or an inferred switch, and on the appliance's own
    /// Wi-Fi. In several places, the weakest of them, since another group's device can reach it
    /// there. Null with no attachment point.
    pub separation: Option<Separation>,
    /// The speed of the cable it is on, in Mbit/s, where the appliance can tell: alone on one of the
    /// appliance's ports, the speed that port runs at. In several places, at `attachment_point`.
    pub link_speed_mbps: Option<u32>,
    /// Its Wi-Fi signal, in dBm, as the access point it is on last told, while it is online: where the
    /// access point lists its Wi-Fi clients over SNMP (as RouterOS does). It is observed, read every
    /// few minutes; null on a cable, offline, or where the access point doesn't tell. In several
    /// places, at `attachment_point`.
    #[schema(example = -62)]
    pub signal_dbm: Option<i32>,
    /// While it holds an address from one of the appliance's subnets other than the one it is served
    /// from now, and is online: it moved to another access group, Activate took it into its group's
    /// subnet, or its group was given another subnet, and it hasn't asked for an address since (#197).
    /// Its group's rules apply to it already; its address follows when it next asks. Observed, from
    /// its latest lease (`ip_address`) and the subnet the appliance serves it from now; null once its
    /// address is in that subnet, while it is offline, and for an address in none of the appliance's
    /// subnets, which the appliance didn't hand out (one set by hand).
    pub moving: Option<Moving>,
    /// The operating system it likely runs, as the appliance guesses it from what the device sent
    /// (#224): its DHCP client's vendor class and the options it asked for, the name it gave for
    /// itself, and the browser someone last signed in from on it. A guess, never certain, and never
    /// set by anyone; null when nothing it sent tells. The web UI shows it only as the device's
    /// default icon, which an icon of its own (`spec.icon`) replaces.
    pub likely_os: Option<LikelyOs>,
    /// What it likely is, by the services it announces on the network (#506). A guess too, never set by
    /// anyone, and null when nothing it announced tells. The web UI's default icon shows it before the
    /// operating system.
    pub likely_kind: Option<LikelyKind>,
}

/// One place a device is on the network now (#256), and how it is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct AttachmentPoint {
    /// Where: one of the appliance's ports, its own Wi-Fi (the appliance with no port), or a switch,
    /// an access point or an inferred switch, with the port where the appliance can tell.
    pub at: ItemPort,
    /// How strongly it is kept apart from other access groups' devices there.
    pub separation: Separation,
    /// The speed of the cable it is on there, in Mbit/s, where the appliance can tell.
    pub link_speed_mbps: Option<u32>,
    /// Its Wi-Fi signal there, in dBm, while it is online, where the access point tells.
    #[schema(example = -62)]
    pub signal_dbm: Option<i32>,
    /// Whether the appliance can't tell where it is: `at` is then only the switch or access point its port
    /// of the appliance leads to first, and the device isn't on that one's Wi-Fi as far as anyone knows.
    pub unknown: bool,
}

/// A device on its way to the subnet it is served from: what it waits for, and by when (#197).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Moving {
    /// The group whose subnet contains the address the device still holds, if that subnet
    /// belongs to a group. Its current rules already follow the group in its spec.
    pub from_group: Option<GroupId>,
    /// The subnet it is served from now, which its next address comes from: its access group's, or the
    /// LAN subnet before Activate.
    #[schema(example = "192.168.42.0/24")]
    pub subnet: String,
    /// The appliance's address in that subnet: where a page on the device reaches the router once the
    /// device has its new address.
    #[schema(example = "192.168.42.1")]
    pub router_address: String,
    /// A full lease of the subnet its address is from, with half a minute for asking again, after it
    /// was handed over to the subnet it is served from, or after a renewal of its old address granted
    /// since, whichever is later: the lease it holds ends by then at the latest, however long it has
    /// held it, so it has its new address by then, whatever its DHCP client does with the refusal to
    /// renew the old one.
    pub by: Moment,
    /// Whether `by` has passed and it still holds its old address: it didn't follow, and the appliance
    /// logs a warning. Its group's rules still apply to it, but its old address no longer answers.
    pub overdue: bool,
}

impl Device {
    /// The device as `caller`, the device a request comes from (if the appliance can tell), sees it.
    pub fn seen_by(mut self, caller: Option<&DeviceId>) -> Self {
        self.status.this_device = caller == Some(&self.id);
        if !self.status.this_device {
            self.status.lockout = None;
        }
        self
    }
}

/// Reasons for disabling individual actions. Each is the refusal a write would receive.
/// Missing reasons and missing group ids mean the lockout rules allow that action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Lockout {
    pub pause: Option<String>,
    pub forget: Option<String>,
    /// Refused moves by destination group id.
    pub move_to: std::collections::BTreeMap<GroupId, String>,
    /// Refused group pauses by group id.
    pub pause_group: std::collections::BTreeMap<GroupId, String>,
}
