use serde::{Deserialize, Serialize};

use super::Usage;
use crate::state::EndMobileAfter;

/// A WAN's id. There is one WAN, `1`, for now.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct WanId(pub String);

impl WanId {
    /// The one WAN.
    pub fn first() -> Self {
        WanId("1".into())
    }
}

/// A way the appliance reaches the internet: a port with an upstream. There is one for now; `wans`
/// is a collection so that a second isn't ruled out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Wan {
    pub id: WanId,
    pub spec: WanSpec,
    pub status: WanStatus,
}

/// Which port the WAN is on, or mobile internet over USB: the one the owner set by hand, on any port of the box. Until the owner
/// does, the appliance picks it by itself: the first port whose lease reaches the internet, or, with
/// no internet anywhere, the first port that got a lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WanSpec {
    /// The port, by the number printed on the box, from 1. Null with mobile internet and with none, and
    /// while there is no WAN: nobody set one by hand, and no port had a lease until Activate. An
    /// activated appliance then serves only the ports its owner's devices are on.
    #[schema(example = 2)]
    pub port: Option<u32>,
    /// Whether mobile internet over USB is the home's only internet (`port` is then null): every port
    /// belongs to the home. Before Activate the appliance picks it by itself while a phone shares its
    /// internet and no port has any.
    pub mobile: bool,
    /// Whether the home goes without internet on purpose (`port` is then null and `mobile` false): every
    /// port belongs to the home, and nothing is reported as down. A phone that shares its internet is
    /// used all the same.
    pub offline: bool,
    /// How long the internet cable must have worked again before what is still open on mobile internet
    /// is ended, so that it opens again on the cable.
    pub end_mobile_after: EndMobileAfter,
}

/// What the appliance observes on its WAN. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WanStatus {
    /// True while the appliance can't tell yet what its ports see, such as while its HAL starts;
    /// `lease` and `internet` then say nothing.
    pub checking: bool,
    /// The lease an upstream DHCP server (a modem, or another router) gave the appliance on the WAN
    /// port. Null while there is none.
    pub lease: Option<WanLease>,
    /// Whether the internet check passes over the WAN port: DNS resolves and HTTPS opens.
    pub internet: bool,
    /// Every port of the box, by the number printed on it: any of them can be made the WAN by hand.
    /// Empty while checking.
    #[schema(example = json!([1, 2, 3, 4]))]
    pub ports: Vec<u32>,
    /// The ports, other than the WAN's, where another router hands out addresses, such as an old
    /// router left on the LAN side, or an access point at its factory settings. Until Activate the
    /// appliance's own DHCP server serves nobody on the LAN untagged while one is there, and
    /// Activate waits until it stops (#318); from Activate on it is blocked (#312).
    #[schema(example = json!([3]))]
    pub other_routers: Vec<u32>,
    /// The appliance's own addresses on the LAN side in another DHCP server's range (#318): before
    /// Activate, while that server hands out addresses on a port that isn't the WAN, from private
    /// space only, so that a device on its network reaches setup there; and once it is silenced,
    /// until the appliance's lease there ends.
    pub held_addresses: Vec<HeldAddress>,
    /// Each DHCP server heard on a VLAN the appliance uses, tagged, on a port that isn't the WAN,
    /// before Activate (#319): the box is likely plugged into someone else's network. Meanwhile the
    /// appliance's own DHCP server serves nobody at all, and Activate waits until none has been heard
    /// for a while. Empty from Activate on.
    pub vlan_servers: Vec<VlanServer>,
    /// The phones plugged into the box's USB, whose mobile internet the home uses while the WAN port
    /// has none.
    pub mobile: Vec<MobileInternet>,
}

/// A phone plugged into the box's USB, which may share its mobile internet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct MobileInternet {
    /// The same each time the phone is plugged in.
    #[schema(example = "EXAMPLE0001")]
    pub id: String,
    /// Its model, as it names itself.
    #[schema(example = "Pixel 7a")]
    pub name: String,
    /// Whether it shares its internet now (USB tethering is on).
    pub sharing: bool,
    /// Whether the home's internet goes over it now.
    pub in_use: bool,
    /// Whether the internet check passes over it. False for one that waits too: it isn't checked, since a
    /// check uses its data.
    pub internet: bool,
    /// The lease it gave the appliance. Null while it doesn't share its internet.
    pub lease: Option<WanLease>,
}

/// How much went over each way the home reaches the internet in a day, a month or a year, everything the
/// appliance itself sent and received too.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct WanUsage {
    /// The internet cable first, then each phone that was ever used, by name.
    pub lines: Vec<LineUsage>,
}

/// How much went over the internet cable, or one phone.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct LineUsage {
    /// `cable`, or the phone's id ([`MobileInternet::id`]).
    #[schema(example = "cable")]
    pub id: String,
    /// The phone's model. Null for the cable.
    pub name: Option<String>,
    pub usage: Usage,
}

/// A DHCP server heard on one VLAN behind one port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct VlanServer {
    /// The port it is behind.
    #[schema(example = 3)]
    pub port: u32,
    /// The VLAN ID it answers on.
    #[schema(example = 20)]
    pub vlan: u16,
}

/// An address the appliance holds in another DHCP server's range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct HeldAddress {
    /// The port that DHCP server is on.
    #[schema(example = 3)]
    pub port: u32,
    /// The address.
    #[schema(example = "192.168.1.152")]
    pub address: String,
    /// When the appliance drops it: when its lease there ends, unless it renews it first.
    pub until: jiff::Timestamp,
}

/// A DHCPv4 lease from the upstream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WanLease {
    /// The address leased to the appliance.
    #[schema(example = "198.51.100.102")]
    pub address: String,
    /// The upstream gateway, when the lease names one.
    #[schema(example = "198.51.100.1")]
    pub gateway: Option<String>,
}
